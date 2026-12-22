//! What the popups over the editor have in common: the menu that completes a word and the card of documentation for a name.
//!
//! Both hang from a place in the text, are kept inside the field, look as one family, and are drawn again when what they show
//! changes. That is said here once; what each shows, and when, is its own.

use aimer::time::{Duration, Instant};
use std::rc::Rc;

use aimer::animation::curves;
use aimer::modal::ModalAnimation;
use aimer::style::{BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing};
use aimer::{BuildContext, StateUpdater};

use crate::theme::CodeTheme;

/// Where a popup hangs from, in the coordinates of its field: the box of a caret or of a name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

/// The rules the popups share.
pub struct Popup;

impl Popup {
    /// The gap between what a popup hangs from and the popup.
    pub const GAP: f32 = 4.0;
    /// How thick the line around a popup is. It is inside the box: what the box holds has this much less room on each side.
    pub const BORDER: f32 = 1.0;
    /// How opaque the pink is that marks the row that is chosen in a list: the same in each, so that they read as one family.
    pub const ROW_HIGHLIGHT: f32 = 0.16;
    /// Shared enter/leave transition timings for floating overlays and modal prompts.
    pub const ENTER_DURATION: Duration = Duration::from_millis(160);
    pub const EXIT_DURATION: Duration = Duration::from_millis(160);
    pub const MODAL_SCALE_FROM: f32 = 0.98;
    /// Fraction of remaining vertical space placed above a floating launcher popup (`SearchPopup`,
    /// `RunAnythingPopup`) in windowed mode: a quarter, slightly higher than the middle.
    pub const ABOVE_WINDOWED: f32 = 0.25;
    /// Fraction of remaining vertical space placed above a floating launcher popup in fullscreen
    /// mode: half, placing the popup vertically centered.
    pub const ABOVE_FULLSCREEN: f32 = 0.5;

    /// Returns the vertical spacer flex fraction above a floating launcher popup: centered in
    /// fullscreen mode and slightly toward the top when windowed.
    pub const fn vertical_above(fullscreen: bool) -> f32 {
        if fullscreen {
            Self::ABOVE_FULLSCREEN
        } else {
            Self::ABOVE_WINDOWED
        }
    }

    /// Reads whether the host window is currently in fullscreen mode and rebuilds the widget only
    /// when that fullscreen state changes.
    pub fn watch_fullscreen(ctx: &BuildContext) -> bool {
        let window = ctx.window().clone();
        ctx.select_window_metrics(move |_| window.is_fullscreen())
    }

    /// Computes the padding that shifts a flex-anchored floating popup by `offset` from its resting
    /// position (horizontally centered, vertically resting with `above` of the remaining room above
    /// it). Padding on one side takes space from both spacers around the card, so each axis scales
    /// `offset` by the inverse of the opposite spacer's share.
    pub fn centering_padding(offset: (f32, f32), above: f32) -> LayoutSpacing {
        let side = |distance: f32| distance.round() as u32;
        let across = (offset.0.abs() * 2.0).round() as u32;
        let mut padding = LayoutSpacing::new();
        padding = if offset.0 >= 0.0 {
            padding.left(across)
        } else {
            padding.right(across)
        };
        if offset.1 >= 0.0 {
            padding.top(side(offset.1 / (1.0 - above)))
        } else {
            padding.bottom(side(-offset.1 / above))
        }
    }

    /// Paint-only fade-and-scale enter/leave transition shared by Refractor's modal dialogs.
    pub fn modal_animation() -> ModalAnimation {
        ModalAnimation::new()
            .enter_duration(Self::ENTER_DURATION)
            .exit_duration(Self::EXIT_DURATION)
            .enter_curve(curves::EASE_OUT)
            .exit_curve(curves::EASE_IN)
            .content_scale_from(Self::MODAL_SCALE_FROM)
    }

    /// Where a popup `width` by `height` goes, as how far from the left and the top of the field, for `anchor` in a field whose text
    /// is shown as far as `extent` (its right and bottom edges), or `None` for a field that is not laid out. It hangs below the
    /// anchor; where it does not fit there and there is more room above, it goes above; and where it would go past the right of the
    /// field it moves left, as far as the anchor is from the left.
    pub fn place(
        anchor: Anchor,
        (width, height): (f32, f32),
        extent: Option<(f32, f32)>,
    ) -> (f32, f32) {
        let below = anchor.y + anchor.height + Self::GAP;
        let Some((right, bottom)) = extent else {
            return (anchor.x, below);
        };
        let (room_below, room_above) = (bottom - below, anchor.y - Self::GAP);
        let top = if height > room_below && room_above > room_below {
            anchor.y - Self::GAP - height
        } else {
            below
        };
        (anchor.x.min(right - width).max(0.0), top)
    }

    /// The look of the frame of a popup: a dark fill and a line around it, so that it stands out of the code.
    pub fn frame(theme: CodeTheme) -> BoxDecoration {
        BoxDecoration::new()
            .background_color(theme.bar)
            .border_radius(10)
            .border(BoxBorder::all(
                BorderSlice::new()
                    .color(theme.divider.blend(theme.text, 0.05))
                    .style(BorderStyle::Solid)
                    .stroke(Self::BORDER),
            ))
    }

    /// What a popup's widget is told when what it shows changed: it changes a field of its state, which makes the build differ from
    /// the one before so that the framework builds it again, and a frame is asked for, because a key that a menu takes never reaches
    /// the field, which is what asks for one when it edits.
    pub fn redraw_watcher<S: 'static>(
        updater: StateUpdater<S>,
        change: fn(&mut S),
    ) -> Rc<dyn Fn() -> bool> {
        Rc::new(move || {
            let alive = updater.try_set_state(change).is_some();
            if alive {
                aimer::events::window::request_animation_frame();
            }
            alive
        })
    }
}

/// Smooth cubic ease-out (`1 - (1 - t)^3`) for overlay enter animations.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Smooth cubic ease-in (`t^3`) for overlay exit animations.
#[inline]
pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Tracks a `0.0..=1.0` enter/exit transition for floating overlays (`SearchPopup`, `FindBar`),
/// supporting smooth mid-flight reversal without snapping.
#[derive(Clone, Copy, Debug)]
pub struct OverlayTransition {
    value: f32,
    from: f32,
    target: f32,
    started: Option<Instant>,
}

impl OverlayTransition {
    /// Creates a transition settled at `0.0` (hidden) or `1.0` (visible).
    pub fn settled(visible: bool) -> Self {
        let v = if visible { 1.0 } else { 0.0 };
        Self {
            value: v,
            from: v,
            target: v,
            started: None,
        }
    }

    /// Retargets the transition toward `visible`, reversing smoothly from the current progress.
    /// Returns `true` if a new animation was started.
    pub fn set_target(&mut self, visible: bool, now: Instant) -> bool {
        let next_target = if visible { 1.0 } else { 0.0 };
        if (self.target - next_target).abs() < f32::EPSILON {
            return false;
        }
        self.advance(now);
        self.from = self.value;
        self.target = next_target;
        self.started = Some(now);
        true
    }

    /// Advances the transition to `now`, returning `true` if still animating.
    pub fn advance(&mut self, now: Instant) -> bool {
        let Some(start) = self.started else {
            return false;
        };
        let entering = self.target > self.from;
        let duration = if entering {
            Popup::ENTER_DURATION
        } else {
            Popup::EXIT_DURATION
        };
        let raw = if duration.is_zero() {
            1.0
        } else {
            (now.saturating_duration_since(start)
                .as_secs_f32()
                / duration.as_secs_f32())
            .clamp(0.0, 1.0)
        };
        let eased = if entering {
            ease_out_cubic(raw)
        } else {
            ease_in_cubic(raw)
        };
        self.value = (self.from + (self.target - self.from) * eased).clamp(0.0, 1.0);
        if raw >= 1.0 {
            self.value = self.target;
            self.started = None;
            false
        } else {
            true
        }
    }

    /// Whether the transition is currently in flight.
    pub fn is_animating(&self) -> bool {
        self.started.is_some()
    }

    /// Current progress in `0.0..=1.0` (used directly for `Opacity`).
    pub fn progress(&self) -> f32 {
        self.value
    }

    /// Current scale multiplier in `MODAL_SCALE_FROM..=1.0` (used for `Scalable`).
    pub fn scale(&self) -> f32 {
        self.scale_from(Popup::MODAL_SCALE_FROM)
    }

    /// Current scale multiplier interpolating from `from` (hidden) to `1.0` (visible).
    pub fn scale_from(&self, from: f32) -> f32 {
        from + (1.0 - from) * self.value
    }

    /// Whether the overlay should remain mounted (`progress > 0` or actively entering).
    pub fn is_visible(&self) -> bool {
        self.value > 0.001 || self.target > 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 500.0;
    const HEIGHT: f32 = 300.0;

    fn at(x: f32, y: f32) -> Anchor {
        Anchor { x, y, height: 20.0 }
    }

    #[test]
    fn a_popup_hangs_below_what_it_hangs_from_where_there_is_room_and_where_the_field_is_not_known()
    {
        let below = |x: f32, y: f32| (x, y + 20.0 + Popup::GAP);
        assert_eq!(
            Popup::place(at(50.0, 100.0), (WIDTH, HEIGHT), Some((1000.0, 800.0))),
            below(50.0, 100.0)
        );
        assert_eq!(
            Popup::place(at(50.0, 700.0), (WIDTH, HEIGHT), None),
            below(50.0, 700.0),
            "a field that has not said where it ends"
        );
    }

    #[test]
    fn a_popup_goes_above_where_it_does_not_fit_below_and_there_is_more_room_above() {
        let top = |anchor: Anchor, bottom: f32| {
            Popup::place(anchor, (WIDTH, HEIGHT), Some((1000.0, bottom))).1
        };
        assert_eq!(
            top(at(50.0, 700.0), 780.0),
            700.0 - Popup::GAP - HEIGHT,
            "its bottom is a gap above the anchor"
        );
        // Neither fits, and there is more room below than above: it stays below.
        assert_eq!(top(at(50.0, 40.0), 200.0), 40.0 + 20.0 + Popup::GAP);
        // Neither fits, and there is more room above: above.
        assert_eq!(top(at(50.0, 180.0), 200.0), 180.0 - Popup::GAP - HEIGHT);
        // It just fits below: it is where it was.
        let bottom = 100.0 + 20.0 + Popup::GAP + HEIGHT;
        assert_eq!(top(at(50.0, 100.0), bottom), 100.0 + 20.0 + Popup::GAP);
    }

    #[test]
    fn a_popup_moves_left_where_it_would_go_past_the_right_of_the_field_but_not_past_its_left() {
        let left = |x: f32, right: f32| {
            Popup::place(at(x, 100.0), (WIDTH, HEIGHT), Some((right, 800.0))).0
        };
        assert_eq!(left(300.0, 300.0 + WIDTH), 300.0, "it just fits");
        assert_eq!(left(300.0, 300.0 + WIDTH - 50.0), 250.0);
        assert_eq!(
            left(30.0, 100.0),
            0.0,
            "no further than the left of the field"
        );
        assert_eq!(left(0.0, 100.0), 0.0);
        assert_eq!(left(900.0, 1000.0), 1000.0 - WIDTH);
    }

    #[test]
    fn overlay_transition_enters_reverses_mid_flight_and_exits_smoothly() {
        let t0 = Instant::now();
        let mut tr = OverlayTransition::settled(false);
        assert!(!tr.is_visible());
        assert_eq!(tr.progress(), 0.0);
        assert_eq!(tr.scale(), Popup::MODAL_SCALE_FROM);

        assert!(tr.set_target(true, t0));
        assert!(tr.is_animating());
        assert!(tr.is_visible());

        assert!(tr.advance(t0 + Duration::from_millis(80)));
        let mid = tr.progress();
        assert!(mid > 0.0 && mid < 1.0, "expected mid progress, got {mid}");
        assert!(tr.scale() > Popup::MODAL_SCALE_FROM && tr.scale() < 1.0);

        assert!(tr.set_target(false, t0 + Duration::from_millis(80)));
        assert_eq!(tr.progress(), mid);

        assert!(!tr.advance(t0 + Duration::from_millis(300)));
        assert!(!tr.is_animating());
        assert!(!tr.is_visible());
        assert_eq!(tr.progress(), 0.0);
        assert_eq!(tr.scale(), Popup::MODAL_SCALE_FROM);
        assert_eq!(tr.scale_from(1.2), 1.2);
    }

    #[test]
    fn floating_popups_rest_high_when_windowed_and_centered_in_fullscreen() {
        assert_eq!(Popup::vertical_above(false), 0.25);
        assert_eq!(Popup::vertical_above(true), 0.5);

        let windowed = Popup::vertical_above(false);
        assert_eq!(
            Popup::centering_padding((0.0, 0.0), windowed),
            LayoutSpacing::new().left(0).top(0)
        );
        assert_eq!(
            Popup::centering_padding((20.0, 30.0), windowed),
            LayoutSpacing::new().left(40).top(40)
        );
        assert_eq!(
            Popup::centering_padding((-20.0, -30.0), windowed),
            LayoutSpacing::new().right(40).bottom(120)
        );
        assert_eq!(
            Popup::centering_padding((-10.4, 0.0), windowed),
            LayoutSpacing::new().right(21).top(0)
        );

        let fullscreen = Popup::vertical_above(true);
        assert_eq!(
            Popup::centering_padding((0.0, 0.0), fullscreen),
            LayoutSpacing::new().left(0).top(0)
        );
        assert_eq!(
            Popup::centering_padding((20.0, 30.0), fullscreen),
            LayoutSpacing::new().left(40).top(60)
        );
        assert_eq!(
            Popup::centering_padding((-20.0, -30.0), fullscreen),
            LayoutSpacing::new().right(40).bottom(60)
        );
    }
}
