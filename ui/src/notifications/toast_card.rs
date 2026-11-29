//! One toast: the card of a notification at the bottom right. It comes in from the right, goes away by itself when what it says is
//! over and was not a warning or an error (not while the pointer is on it), and goes when the user presses its `X` or swipes it
//! left. It goes out to the right, where it came in from. Going is only the toast: the notification is in the center all the same.

use std::cell::Cell;
use std::rc::Rc;

use aimer::animation::{AnimatedPaint, AnimationController, ElementBounds, PaintPresentation, curves};
use aimer::canvas::Mat3;
use aimer::input::button::Button;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::gesture::{DragUpdateData, ScrollData, SwipeDirection};
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{LayoutSpacing, Theme};
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Container, Expanded, Icons, Key, ProviderHandle,
    Row, SizedBox, State, StateUpdater, StateView, StatefulWidget, Text, Venus, Widget,
};
use refractor_workspace::notifications::Notification;
use refractor_workspace::workspace::Workspace;

use super::tone;
use super::{AUTO_HIDE, RIGHT_INSET, TOAST_BAR_WIDTH, TOAST_WIDTH};
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::fonts;
use crate::theme::CodeTheme;

/// The card of one notification, shown as a toast.
#[derive(Clone, StatefulWidget)]
pub struct ToastCard {
    key: Option<Key>,
    notification: Notification,
}

impl ToastCard {
    /// How far a toast is from where it rests as it comes in, in logical pixels.
    const COME_IN: f32 = 32.0;
    /// How far to the right of where it rests it goes as it leaves: off the window, which is where it came in from.
    const LEAVE: f32 = TOAST_WIDTH + RIGHT_INSET as f32;
    /// How far, in logical pixels, a toast has to be dragged to the left for it to go when it is let go.
    const DRAG_TO_HIDE: f32 = 80.0;
    /// How many lines of text a toast shows before it offers to show the rest, and how tall they are (a line of the 13 px text).
    const TEXT_LINES: u32 = 2;
    const LINE_HEIGHT: f32 = 15.75;
    const COLLAPSED_TEXT_HEIGHT: f32 = Self::TEXT_LINES as f32 * Self::LINE_HEIGHT;

    /// Whether text that is `text_height` tall is more lines than a toast shows while it is not expanded. A part of a pixel over is
    /// the rounding of the layout, and not another line.
    fn overflows(text_height: f32) -> bool {
        text_height > Self::COLLAPSED_TEXT_HEIGHT + 0.5
    }

    /// How the paint of the text is cut: to its first lines while it is not `expanded`, and not at all when it is. Only the paint is
    /// cut: the layout knows how tall the whole text is, which is how it is known that there is more of it.
    fn text_presentation(width: f32, expanded: bool) -> PaintPresentation {
        PaintPresentation {
            reveal: (!expanded).then(|| ElementBounds::new(0.0, 0.0, width, Self::COLLAPSED_TEXT_HEIGHT)),
            ..PaintPresentation::IDENTITY_OPAQUE
        }
    }
    /// How long the toast takes to come in and to leave.
    const DURATION: Duration = Duration::from_millis(280);

    pub fn new(notification: Notification) -> Self {
        Self {
            key: Some(Key::from(format!("toast-{}", notification.id.number()))),
            notification,
        }
    }
}

struct ToastCardState {
    notification: Notification,
    /// How shown the toast is: 1 when it rests, 0 before it comes in and after it left.
    shown: AnimationController,
    /// Whether the whole text is shown, and not the first lines of it.
    expanded: bool,
    /// Whether the text is longer than the lines that are shown while it is not expanded.
    overflows: bool,
    /// An animation that does not run, for the paint of the text, which is only clipped.
    still: AnimationController,
    /// How far the user has dragged it to the left, as a distance that is not positive.
    drag: f32,
    /// Whether it is on its way out: it does not come back, and the notification is told to take the toast away when it is out.
    leaving: bool,
    /// Whether the pointer is on it, which the timer of a toast that goes by itself looks at, off the thread of the state.
    hovered: Rc<Cell<bool>>,
    /// Which timer is the one that counts: a timer that finds this is not its number is of a toast that was changed, or went.
    timer: Rc<Cell<u64>>,
    updater: Option<StateUpdater<Self>>,
    store: Option<ProviderHandle<Workspace>>,
}

impl ToastCardState {
    /// Starts the count to the toast going away, if it is one that goes by itself. The count that was going is forgotten.
    fn arm_timer(&mut self) {
        let number = self.timer.get() + 1;
        self.timer.set(number);
        if !self.notification.hides_by_itself() {
            return;
        }
        let (Some(venus), Some(updater)) = (Venus::current(), self.updater.clone()) else {
            return;
        };
        let (timer, hovered) = (Rc::clone(&self.timer), Rc::clone(&self.hovered));
        let sleeper = venus.clone();
        venus.spawn(async move {
            let _ = sleeper.sleep(AUTO_HIDE).await;
            // A toast the pointer is on is not taken from under it.
            while timer.get() == number && hovered.get() {
                let _ = sleeper.sleep(Duration::from_millis(500)).await;
            }
            if timer.get() == number {
                let _ = updater.try_set_state(|state| state.leave());
            }
        });
    }

    /// Shows all of the text, or only its first lines again.
    fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    /// Takes the toast away: it slides out to the right, and the notification is told when it is out. What the center holds stays.
    fn leave(&mut self) {
        if self.leaving {
            return;
        }
        self.leaving = true;
        self.timer.set(self.timer.get() + 1);
        self.shown.reverse();
        aimer::events::window::request_animation_frame();
        let (Some(venus), Some(store)) = (Venus::current(), self.store.clone()) else {
            return;
        };
        let id = self.notification.id;
        let sleeper = venus.clone();
        venus.spawn(async move {
            let _ = sleeper.sleep(Self::exit_time()).await;
            store.update(|space| space.notifications.hide_toast(id));
        });
    }

    fn exit_time() -> Duration {
        ToastCard::DURATION + Duration::from_millis(20)
    }

    /// The pointer was let go after a drag: far enough to the left takes the toast away, and less goes back to rest.
    fn release(&mut self) {
        if self.drag <= -ToastCard::DRAG_TO_HIDE {
            self.leave();
        } else {
            self.drag = 0.0;
        }
    }

    /// Follows a horizontal scroll (a swipe of two fingers on a trackpad) the way a drag is followed.
    fn scrolled(&mut self, delta_x: f32) {
        if self.leaving {
            return;
        }
        self.drag = (self.drag + delta_x).clamp(-TOAST_WIDTH, 0.0);
        if self.drag <= -ToastCard::DRAG_TO_HIDE {
            self.leave();
        }
    }

    /// How the toast is moved and how opaque it is, for how shown it is (`progress`) and how far it was dragged.
    fn presentation(progress: f32, drag: f32, leaving: bool) -> PaintPresentation {
        let progress = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        // Coming in it slides from the right. Leaving, it goes back out to the right, from where it was let go: what it was
        // dragged to the left is given up as it goes, so that it does not jump.
        let (drag, slide) = if leaving {
            (drag * progress, (1.0 - progress) * ToastCard::LEAVE)
        } else {
            (drag, (1.0 - progress) * ToastCard::COME_IN)
        };
        let dragged_away = (drag.abs() / TOAST_WIDTH).min(1.0);
        PaintPresentation {
            transform: Mat3::translate(drag + slide, 0.0),
            opacity: progress * (1.0 - 0.6 * dragged_away),
            ..PaintPresentation::IDENTITY_OPAQUE
        }
    }
}

impl State<ToastCard> for ToastCardState {
    fn create(widget: ToastCard) -> Self {
        let shown = AnimationController::new(ToastCard::DURATION, curves::EASE_OUT);
        shown.forward_from_first_tick();
        Self {
            notification: widget.notification,
            shown,
            expanded: false,
            overflows: false,
            still: AnimationController::new(Duration::from_millis(1), curves::LINEAR),
            drag: 0.0,
            leaving: false,
            hovered: Rc::new(Cell::new(false)),
            timer: Rc::new(Cell::new(0)),
            updater: None,
            store: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
        self.store = Some(ProviderHandle::<Workspace>::of(
            BuildContext::current().get(),
        ));
        self.arm_timer();
    }

    fn adopt_config_from(&mut self, new: Self) {
        let was_timed = self.notification.hides_by_itself();
        self.notification = new.notification;
        // What was going on is over: it is shown for a while now, and then goes. And what became going on again is not left to go.
        if self.notification.hides_by_itself() != was_timed {
            self.arm_timer();
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let notification = &this.notification;
        let (drag, leaving) = (this.drag, this.leaving);

        let close = Button::new()
            .no_decor()
            .on_press(move || this.set_state(|state| state.leave()))
            .build(move |state| tone::button_face(Icons::X, state.is_hovered, theme));

        // The text: only its first lines show until it is expanded. The paint node that cuts it is as tall as all of the text, whatever
        // is shown, which is how it is found that there is more than the lines that show: it is told to the state, once, when it changes.
        let (expanded, overflows) = (this.expanded, this.overflows);
        let probe = this.updater();
        let message = Text::new(notification.message.clone())
            .text_style(fonts::ui().font_size(13).color(theme.text))
            .wrapped();
        let cut = AnimatedPaint::new(this.still.clone(), message).geometry_effect(move |_progress, size, _origin| {
            let tall = ToastCard::overflows(size.height);
            if tall != overflows {
                let _ = probe.try_set_state(move |state| state.overflows = tall);
            }
            ToastCard::text_presentation(size.width, expanded)
        });
        // Short text is as tall as it is: the box is only held to two lines where there is more than that.
        let text: AnyWidget = if expanded || !overflows {
            cut.boxed()
        } else {
            SizedBox::new()
                .height(ToastCard::COLLAPSED_TEXT_HEIGHT)
                .box_child(cut)
                .boxed()
        };

        // The button that shows the rest of the text, and the first lines again: only when there is a rest.
        let more = (overflows || expanded).then(|| {
            let glyph = if expanded { Icons::CHEVRON_UP } else { Icons::CHEVRON_DOWN };
            Button::new()
                .no_decor()
                .on_press(move || this.set_state(|state| state.toggle_expanded()))
                .build(move |state| tone::button_face(glyph, state.is_hovered, theme))
                .boxed()
        });

        // The mark, the text and the button in a row, and under the row, as wide as the card, the bar that says how far what is going on
        // is.
        // The buttons, close at the end. The text gets what they leave: a longer text that needs the chevron is longer for it, never
        // shorter, so that the chevron does not come and go.
        let mut buttons: Vec<AnyWidget> = more.into_iter().collect();
        buttons.push(close.boxed());
        let row = Row::new()
            .vertical_alignment(BoxAlignment::Start)
            .gaps(LayoutSpacing::all(10))
            .children([
                Container::new()
                    .padding(pad(1, 0, 0, 0))
                    .child(tone::leading(notification, &theme, 16))
                    .boxed(),
                Expanded::new().child(text).boxed(),
                // At the top, as tall as they are: a button does not stretch with the text.
                Row::new()
                    .vertical_alignment(BoxAlignment::Start)
                    .gaps(LayoutSpacing::all(2))
                    .children(buttons)
                    .boxed(),
            ]);
        let mut content = vec![row.boxed()];
        content.extend(tone::progress(notification, TOAST_BAR_WIDTH));

        // The frame and the padding are two boxes, not one: what a rounded box holds is cut to the box's own corners, and the padding
        // box of a frame that has a padding has the corners of the frame, which cut the bar at the bottom of the card. The padding is
        // inside, where the corners of the frame do not reach.
        let card = Container::new()
            .width(TOAST_WIDTH)
            .decoration(Popup::frame(theme))
            .child(
                Container::new()
                    .padding(pad(10, 10, 10, 12))
                    .child(
                        Column::new()
                            .gaps(LayoutSpacing::vertical(10))
                            .children(content),
                    ),
            );

        let enter = Rc::clone(&this.hovered);
        let exit = Rc::clone(&this.hovered);

        AnimatedPaint::new(
            this.shown.clone(),
            MouseRegion::new()
                .on_hover_enter(move || enter.set(true))
                .on_hover_exit(move || exit.set(false))
                .child(
                    GestureDetector::new()
                        .on_drag_update(move |data: DragUpdateData| {
                            this.set_state(move |state| {
                                if !state.leaving {
                                    state.drag =
                                        (state.drag + data.delta_x).clamp(-TOAST_WIDTH, 0.0);
                                }
                            });
                        })
                        .on_drag_end(move || this.set_state(|state| state.release()))
                        .on_swipe(move |direction: SwipeDirection| {
                            if direction == SwipeDirection::Left {
                                this.set_state(|state| state.leave());
                            }
                        })
                        .on_scroll(move |data: ScrollData| {
                            if data.delta_x.abs() > data.delta_y.abs() {
                                this.set_state(move |state| state.scrolled(-data.delta_x));
                            }
                        })
                        .child(card),
                ),
        )
        .geometry_effect(move |progress, _size, _origin| {
            ToastCardState::presentation(progress, drag, leaving)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_in_from_the_right_and_leaves_to_the_right() {
        let at = |progress, drag, leaving| {
            let shown = ToastCardState::presentation(progress, drag, leaving);
            (shown.transform.transform_point(0.0, 0.0).0, shown.opacity)
        };
        assert_eq!(
            at(0.0, 0.0, false),
            (ToastCard::COME_IN, 0.0),
            "before it came in it is to the right, and not seen"
        );
        assert_eq!(at(1.0, 0.0, false), (0.0, 1.0), "at rest");
        assert_eq!(
            at(0.0, 0.0, true),
            (ToastCard::LEAVE, 0.0),
            "when it left it is off to the right, and not seen"
        );
        assert_eq!(
            at(1.0, 0.0, true),
            (0.0, 1.0),
            "as it starts to leave it is where it was"
        );
        let (halfway, _) = at(0.5, 0.0, true);
        assert!(
            halfway > 0.0 && halfway < ToastCard::LEAVE,
            "it goes right, never left: {halfway}"
        );
        assert!(
            ToastCard::LEAVE >= TOAST_WIDTH,
            "it goes all the way out of the window"
        );
    }

    #[test]
    fn a_toast_that_was_dragged_to_the_left_goes_out_to_the_right_without_a_jump() {
        let at = |progress| {
            let shown = ToastCardState::presentation(progress, -100.0, true);
            shown.transform.transform_point(0.0, 0.0).0
        };
        assert_eq!(at(1.0), -100.0, "it starts where the pointer let it go");
        assert_eq!(at(0.0), ToastCard::LEAVE, "and ends off to the right");
        let mut last = at(1.0);
        for step in (0..=20).rev() {
            let x = at(step as f32 / 20.0);
            assert!(x >= last, "it only goes right: {last} then {x}");
            last = x;
        }
    }

    #[test]
    fn a_drag_moves_it_and_fades_it_and_what_is_not_a_number_is_as_at_rest() {
        let (x, opacity) = {
            let shown = ToastCardState::presentation(1.0, -TOAST_WIDTH / 2.0, false);
            (shown.transform.transform_point(0.0, 0.0).0, shown.opacity)
        };
        assert_eq!(x, -TOAST_WIDTH / 2.0);
        assert!(
            (opacity - 0.7).abs() < 1e-6,
            "half way away is 30% less seen: {opacity}"
        );
        let shown = ToastCardState::presentation(f32::NAN, 0.0, false);
        assert_eq!(shown.opacity, 1.0);
        assert_eq!(shown.transform.transform_point(0.0, 0.0).0, 0.0);
    }

    #[test]
    fn text_of_more_than_two_lines_overflows_and_up_to_two_lines_does_not() {
        let lines = |count: f32| count * ToastCard::LINE_HEIGHT;
        assert!(!ToastCard::overflows(0.0));
        assert!(!ToastCard::overflows(lines(1.0)));
        assert!(!ToastCard::overflows(lines(2.0)), "two lines are what a toast shows");
        assert!(ToastCard::overflows(lines(3.0)));
        assert!(ToastCard::overflows(lines(40.0)));
        assert!(!ToastCard::overflows(f32::NAN), "what is not a height is not a reason for a button");
        assert!(!ToastCard::overflows(lines(2.0) + 0.3), "a part of a pixel is not a line");
    }

    #[test]
    fn the_text_is_cut_after_two_lines_until_it_is_expanded() {
        let cut = ToastCard::text_presentation(243.0, false);
        assert_eq!(
            cut.reveal,
            Some(ElementBounds::new(0.0, 0.0, 243.0, 2.0 * ToastCard::LINE_HEIGHT)),
            "only the first two lines show"
        );
        let all = ToastCard::text_presentation(243.0, true);
        assert_eq!(all.reveal, None, "expanded, all of it shows");
        assert_eq!((cut.opacity, all.opacity), (1.0, 1.0), "only the cut is changed");
    }

    #[test]
    fn the_chevron_shows_all_of_the_text_and_then_its_first_lines_again() {
        use refractor_workspace::notifications::{Level, Notifications};
        let mut notifications = Notifications::default();
        let id = notifications.push(Level::Error, "a long message");
        let notification = notifications.get(id).expect("kept").clone();
        let mut state = ToastCardState::create(ToastCard::new(notification));
        assert!(!state.expanded && !state.overflows, "it starts as two lines, with nothing more known");
        state.toggle_expanded();
        assert!(state.expanded);
        state.toggle_expanded();
        assert!(!state.expanded);
    }
}
