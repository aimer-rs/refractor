//! A macOS-styled pill progress bar, drawn in the notifications of what is going on: determinate when how far it is is known (the
//! language server reports a percentage), and a smooth ease-in-out sweeping capsule while indeterminate.

use std::f32::consts::PI;

use crate::theme::CodeTheme;
use aimer::animation::{
    AnimatedPaint, AnimationController, ElementBounds, PaintPresentation, curves,
};
use aimer::canvas::Mat3;
use aimer::decoration::BoxDecoration;
use aimer::style::{BorderSlice, BorderStyle, BoxBorder, Theme};
use aimer::time::Duration;
use aimer::{
    BuildContext, Container, Key, ResolvedSize, SizedBox, Stack, State, StateView, StatefulWidget,
    Widget, ZeroSizedBox,
};

/// Default track width in logical pixels, matching macOS compact status-bar progress indicators.
const DEFAULT_WIDTH: f32 = 160.0;
/// Track height in logical pixels (pill radius is half of this).
const DEFAULT_HEIGHT: f32 = 5.0;
/// Base width of the indeterminate capsule as a fraction of the track width (scaled 80%–150%–80%).
const INDETERMINATE_RATIO: f32 = 0.2;
/// Capsule scale at the track edges (80% of base width).
const INDETERMINATE_EDGE_SCALE: f32 = 0.50;
/// Capsule scale at the middle of the sweep (150% of base width).
const INDETERMINATE_PEAK_SCALE: f32 = 2.6;
/// Linear weight of the normal-fast-normal speed curve (blended with cubic ease-in-out).
const NORMAL_SPEED_WEIGHT: f32 = 0.65;
/// Full back-and-forth sweep period for the indeterminate capsule, in seconds.
const PERIOD_SECS: f32 = 2.4;
/// Duration of smooth determinate progress transitions.
const DETERMINATE_DURATION: Duration = Duration::from_millis(280);
/// Stop animating determinate progress once within this distance of the target.
const CONVERGE_EPSILON: f32 = 0.003;

/// Computes `(left, fill_width)` in logical pixels for the active pill inside a track of
/// `width × height`.
///
/// For determinate progress (`Some(fraction)`), `left` is `0.0` and `fill_width` grows from
/// `0.0` (at `0.0`) to `width` (at `1.0`), keeping a minimum width of `height` whenever
/// `fraction > 0.0` so the pill stays cleanly rounded.
///
/// For indeterminate progress (`None`), a capsule glides smoothly back and forth between the
/// two ends of the track using a cosine ease-in-out curve for `phase` in `[0.0, 1.0)`.
pub(crate) fn bar_geometry(
    width: f32,
    height: f32,
    fraction: Option<f32>,
    phase: f32,
) -> (f32, f32) {
    let width = width.max(0.0);
    let height = height.max(0.0).min(width);
    match fraction {
        Some(value) => {
            let clamped = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if clamped <= 0.0 {
                (0.0, 0.0)
            } else {
                (0.0, (width * clamped).max(height).min(width))
            }
        }
        None => {
            let phase = phase.rem_euclid(1.0);
            let (u, forward) = if phase < 0.5 {
                (phase * 2.0, true)
            } else {
                ((phase - 0.5) * 2.0, false)
            };
            // Normal-fast-normal speed curve: steady normal speed at the edges, accelerating
            // smoothly through the middle of the track and returning to normal at the opposite edge.
            let ease = if u < 0.5 {
                4.0 * u * u * u
            } else {
                1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
            };
            let curve = NORMAL_SPEED_WEIGHT * u + (1.0 - NORMAL_SPEED_WEIGHT) * ease;
            // Dynamic capsule size: 80% at edges -> 150% in the middle -> 80% at edges.
            let bell = (PI * u).sin();
            let scale = INDETERMINATE_EDGE_SCALE
                + (INDETERMINATE_PEAK_SCALE - INDETERMINATE_EDGE_SCALE) * bell;
            let capsule = (width * INDETERMINATE_RATIO * scale)
                .max(height)
                .min(width);
            let edge_capsule = (width * INDETERMINATE_RATIO * INDETERMINATE_EDGE_SCALE)
                .max(height)
                .min(width);
            let min_center = edge_capsule * 0.5;
            let max_center = (width - edge_capsule * 0.5).max(min_center);
            let pos = if forward { curve } else { 1.0 - curve };
            let center = min_center + (max_center - min_center) * pos;
            let left = (center - capsule * 0.5).clamp(0.0, (width - capsule).max(0.0));
            (left, capsule)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ProgressMode {
    Indeterminate,
    Determinate { from: f32, to: f32 },
}

/// Computes the compositor [`PaintPresentation`] for the active progress pill.
///
/// The bar itself is a single full-width retained child; [`PaintPresentation::reveal`] with
/// `corner_radius = height / 2` clips it to the exact pill bounds on the GPU with zero widget
/// rebuilds per frame.
fn progress_presentation(
    size: ResolvedSize,
    mode: ProgressMode,
    progress: f32,
) -> PaintPresentation {
    let p = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (left, fill_width) = match mode {
        ProgressMode::Indeterminate => bar_geometry(size.width, size.height, None, p),
        ProgressMode::Determinate { from, to } => {
            let fraction = from + (to - from) * p;
            bar_geometry(size.width, size.height, Some(fraction), 0.0)
        }
    };
    if fill_width <= 0.0 || size.height <= 0.0 {
        return PaintPresentation {
            transform: Mat3::identity(),
            opacity: 0.0,
            corner_radius: 0.0,
            reveal: None,
        };
    }
    PaintPresentation {
        transform: Mat3::identity(),
        opacity: 1.0,
        corner_radius: size.height * 0.5,
        reveal: Some(ElementBounds::new(left, 0.0, fill_width, size.height)),
    }
}

/// A macOS-design pill progress bar.
///
/// Pass `Some(0.0..=1.0)` for determinate progress or `None` for an indeterminate sweeping bar.
#[derive(Clone, StatefulWidget)]
pub struct ProgressBar {
    key: Option<Key>,
    fraction: Option<f32>,
    width: f32,
    height: f32,
}

impl ProgressBar {
    /// Creates a progress bar with optional determinate fraction (`0.0..=1.0`).
    pub fn new(fraction: Option<f32>) -> Self {
        Self {
            key: Some(Key::from("progress-bar")),
            fraction: fraction.map(|f| {
                if f.is_finite() {
                    f.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        }
    }

    /// How wide the track is, in logical pixels. A bar is as wide as it says: it does not fill what it is given.
    pub fn with_width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Tells this bar from another that is on screen at the same time, which keep their own state (how far they are, where the
    /// sweep is) by it.
    pub fn with_key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }
}

struct ProgressBarState {
    fraction: Option<f32>,
    from_fraction: f32,
    target_fraction: f32,
    width: f32,
    height: f32,
    indeterminate: AnimationController,
    determinate: AnimationController,
}

impl State<ProgressBar> for ProgressBarState {
    fn create(widget: ProgressBar) -> Self {
        let indeterminate =
            AnimationController::new(Duration::from_secs_f32(PERIOD_SECS), curves::LINEAR);
        indeterminate.set_repeat(true);
        let determinate = AnimationController::new(DETERMINATE_DURATION, curves::EASE_OUT);
        let initial = widget.fraction.unwrap_or(0.0);
        if widget.fraction.is_none() {
            indeterminate.forward_from_first_tick();
        } else {
            determinate.set_value(1.0);
        }
        Self {
            fraction: widget.fraction,
            from_fraction: initial,
            target_fraction: initial,
            width: widget.width,
            height: widget.height,
            indeterminate,
            determinate,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.width = new.width;
        self.height = new.height;
        if self.fraction != new.fraction {
            let was_indeterminate = self.fraction.is_none();
            self.fraction = new.fraction;
            match self.fraction {
                None => {
                    self.determinate.reset();
                    self.indeterminate.reset();
                    self.indeterminate.forward_from_first_tick();
                }
                Some(target) => {
                    self.indeterminate.reset();
                    if was_indeterminate {
                        // Start cleanly from the reported value when leaving indeterminate mode.
                        self.from_fraction = target;
                        self.target_fraction = target;
                        self.determinate.set_value(1.0);
                    } else {
                        let t = self.determinate.value().clamp(0.0, 1.0);
                        let current =
                            self.from_fraction + (self.target_fraction - self.from_fraction) * t;
                        self.from_fraction = current;
                        self.target_fraction = target;
                        if (target - current).abs() > CONVERGE_EPSILON {
                            self.determinate.reset();
                            self.determinate.forward_from_first_tick();
                        } else {
                            self.from_fraction = target;
                            self.determinate.set_value(1.0);
                        }
                    }
                }
            }
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let radius = this.height / 2.0;

        let track_fill = theme.text.with_alpha(0.11);
        let track_border = theme.text.with_alpha(0.10);
        let bar_color = theme.marker;

        let (controller, mode) = match this.fraction {
            None => (this.indeterminate.clone(), ProgressMode::Indeterminate),
            Some(_) => (
                this.determinate.clone(),
                ProgressMode::Determinate {
                    from: this.from_fraction,
                    to: this.target_fraction,
                },
            ),
        };

        let fill_bar = AnimatedPaint::new(
            controller,
            Container::new()
                .width(this.width)
                .height(this.height)
                .decoration(BoxDecoration::new().background_color(bar_color))
                .child(ZeroSizedBox),
        )
        .geometry_effect(move |progress, size, _origin| {
            progress_presentation(size, mode, progress)
        });

        let stack = Stack::new()
            .add_child(
                Container::new()
                    .width(this.width)
                    .height(this.height)
                    .decoration(
                        BoxDecoration::new()
                            .background_color(track_fill)
                            .border_radius(radius)
                            .border(BoxBorder::all(
                                BorderSlice::new()
                                    .color(track_border)
                                    .style(BorderStyle::Solid)
                                    .stroke(0.5),
                            )),
                    )
                    .child(ZeroSizedBox),
            )
            .add_child(fill_bar);

        SizedBox::new()
            .width(this.width)
            .height(this.height)
            .box_child(stack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn determinate_bar_maps_zero_middle_and_full_cleanly_within_track() {
        assert_eq!(bar_geometry(100.0, 6.0, Some(0.0), 0.0), (0.0, 0.0));
        assert_eq!(
            bar_geometry(100.0, 6.0, Some(0.01), 0.0),
            (0.0, 6.0),
            "tiny positive progress keeps a full pill diameter"
        );
        assert_eq!(bar_geometry(100.0, 6.0, Some(0.5), 0.0), (0.0, 50.0));
        assert_eq!(bar_geometry(100.0, 6.0, Some(1.0), 0.0), (0.0, 100.0));
        assert_eq!(
            bar_geometry(100.0, 6.0, Some(1.5), 0.0),
            (0.0, 100.0),
            "values above 1 clamp to the track width"
        );
        assert_eq!(
            bar_geometry(100.0, 6.0, Some(-0.2), 0.0),
            (0.0, 0.0),
            "negative values clamp to zero"
        );
        assert_eq!(
            bar_geometry(100.0, 6.0, Some(f32::NAN), 0.0),
            (0.0, 0.0),
            "non-finite values fall back to zero"
        );
    }

    #[test]
    fn indeterminate_capsule_uses_normal_fast_normal_curve_and_80_150_80_size() {
        let width = 112.0;
        let height = 6.0;
        let base = width * INDETERMINATE_RATIO;

        let (left_start, cap_start) = bar_geometry(width, height, None, 0.0);
        let (left_mid_fwd, cap_mid_fwd) = bar_geometry(width, height, None, 0.25);
        let (left_end, cap_end) = bar_geometry(width, height, None, 0.5);
        let (_left_mid_back, cap_mid_back) = bar_geometry(width, height, None, 0.75);

        assert!((left_start - 0.0).abs() < 1e-4, "starts at left edge");
        assert!(
            ((left_end + cap_end) - width).abs() < 1e-4,
            "reaches right edge at half-cycle"
        );
        // 80% at edges, 150% at middle on both forward and return sweeps.
        assert!((cap_start - base * 0.80).abs() < 1e-3);
        assert!((cap_mid_fwd - base * 1.50).abs() < 1e-3);
        assert!((cap_end - base * 0.80).abs() < 1e-3);
        assert!((cap_mid_back - base * 1.50).abs() < 1e-3);
        assert!(
            (left_mid_fwd - (width - cap_mid_fwd) * 0.5).abs() < 1e-3,
            "centered at midpoint of sweep"
        );

        // Normal-fast-normal speed: center step moves faster than edge steps, and edges are symmetric.
        let center_of = |p: f32| {
            let (l, w) = bar_geometry(width, height, None, p);
            l + w * 0.5
        };
        let speed_start = center_of(0.02) - center_of(0.0);
        let speed_mid = center_of(0.26) - center_of(0.24);
        let speed_end = center_of(0.50) - center_of(0.48);
        assert!(
            speed_mid > speed_start * 2.0,
            "middle ({speed_mid}) is significantly faster than start ({speed_start})"
        );
        assert!(
            (speed_start - speed_end).abs() < 1e-2,
            "start ({speed_start}) and end ({speed_end}) speeds are symmetric"
        );

        for step in 0..100 {
            let phase = step as f32 / 100.0;
            let (left, cap) = bar_geometry(width, height, None, phase);
            assert!(left >= -1e-4, "phase {phase}: left {left} < 0");
            assert!(
                left + cap <= width + 1e-4,
                "phase {phase}: right {} > {width}",
                left + cap
            );
            assert!(cap >= height, "capsule stays at least pill-sized");
        }
    }

    #[test]
    fn progress_presentation_uses_rounded_reveal_and_hides_zero_fill() {
        let size = ResolvedSize {
            width: 100.0,
            height: 6.0,
        };
        let empty = progress_presentation(
            size,
            ProgressMode::Determinate { from: 0.0, to: 0.0 },
            1.0,
        );
        assert_eq!(empty.opacity, 0.0);
        assert_eq!(empty.reveal, None);

        let mid = progress_presentation(
            size,
            ProgressMode::Determinate { from: 0.2, to: 0.8 },
            0.5,
        );
        assert_eq!(mid.opacity, 1.0);
        assert_eq!(mid.corner_radius, 3.0);
        assert_eq!(mid.reveal, Some(ElementBounds::new(0.0, 0.0, 50.0, 6.0)));

        let sweep = progress_presentation(size, ProgressMode::Indeterminate, 0.25);
        let (left, width) = bar_geometry(100.0, 6.0, None, 0.25);
        assert_eq!(sweep.opacity, 1.0);
        assert_eq!(sweep.corner_radius, 3.0);
        assert_eq!(sweep.reveal, Some(ElementBounds::new(left, 0.0, width, 6.0)));
    }

    #[test]
    fn a_bar_is_as_wide_as_it_is_told_and_has_the_key_it_is_given() {
        let bar = ProgressBar::new(Some(0.5));
        assert_eq!(bar.width, DEFAULT_WIDTH);
        let bar = bar.with_width(265.0).with_key("mine");
        assert_eq!(bar.width, 265.0);
        assert_eq!(bar.key, Some(Key::from("mine")));
    }
}
