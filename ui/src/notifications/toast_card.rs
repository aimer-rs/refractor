//! One toast: the card of a notification at the bottom right. It comes in from the right, goes away by itself when what it says is
//! over and was not a warning or an error (not while the pointer is on it), and goes when the user presses its `X` or swipes it
//! left. It goes out to the right, where it came in from. Going is only the toast: the notification is in the center all the same.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer::animation::{AnimatedPaint, AnimationController, PaintPresentation, curves};
use aimer::canvas::Mat3;
use aimer::input::button::Button;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::gesture::{DragUpdateData, ScrollData, SwipeDirection};
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Container, Expanded, Icons, Key, ProviderHandle,
    Row, State, StateUpdater, StateView, StatefulWidget, Venus, Widget,
};
use refractor_workspace::notifications::Notification;
use refractor_workspace::workspace::Workspace;

use super::tone;
use super::{AUTO_HIDE, RIGHT_INSET, TOAST_BAR_WIDTH, TOAST_WIDTH};
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::fonts;
use crate::theme::CodeTheme;

/// What is shown of the text of a toast.
#[derive(Clone, Debug, PartialEq)]
struct Fitted {
    /// The text, cut with an ellipsis where it was.
    text: String,
    /// Whether there is more of it than shows while it is not expanded.
    overflows: bool,
}

/// What a [`Fitted`] was made from.
struct Memo {
    message: String,
    suffix: &'static str,
    expanded: bool,
    scale: f32,
    fitted: Fitted,
}

impl Memo {
    fn is_for(
        &self,
        (message, suffix, expanded, scale): (&String, &'static str, bool, f32),
    ) -> bool {
        self.message == *message
            && self.suffix == suffix
            && self.expanded == expanded
            && self.scale == scale
    }
}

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
    /// What stands where text could be, beside it in the row of the card: the mark and the gaps (as wide as the mark, and the two gaps
    /// of the row), and a button (the icon of it and its padding: see `tone::button_face`), and the gap of two buttons.
    const MARK_AND_GAPS: f32 = 16.0 + 10.0 + 10.0;
    /// What the row has at its two ends: the spacing of its gaps (`LayoutSpacing::all(10)`) is at the edges of the row as well as between
    /// what it holds, which was found by measuring the text where it is (243 px, with the one button).
    const ROW_EDGES: f32 = 10.0 + 10.0;
    const BUTTON: f32 = 17.0;
    const BUTTON_GAP: f32 = 2.0;
    /// What is left out of the width the text is measured in, so that the text is never longer in the layout than it was measured:
    /// a part of a pixel of difference must not make a line more.
    const MEASURE_MARGIN: f32 = 2.0;
    /// What marks the end of text that is cut.
    const ELLIPSIS: char = '\u{2026}';

    /// How wide the text is, while the button that shows the rest of it is there (`chevron`) or is not: what the row has, less the
    /// mark and the buttons.
    fn text_width(chevron: bool) -> f32 {
        let buttons = if chevron {
            2.0 * Self::BUTTON + Self::BUTTON_GAP
        } else {
            Self::BUTTON
        };
        TOAST_BAR_WIDTH - Self::ROW_EDGES - Self::MARK_AND_GAPS - buttons - Self::MEASURE_MARGIN
    }

    /// Whether text that is `text_height` tall is more lines than a toast shows while it is not expanded. A part of a pixel over is
    /// the rounding of the layout, and not another line.
    fn overflows(text_height: f32) -> bool {
        text_height > Self::COLLAPSED_TEXT_HEIGHT + 0.5
    }

    /// `text` with each run of spaces and tabs as one space. A run of them is wide where the line breaks at it, and what a line is
    /// measured to hold is not what it holds: a message that has one (a server's own, `metadata:     Blocking`) is cut where it fits.
    fn collapse_spaces(text: &str) -> String {
        let mut collapsed = String::with_capacity(text.len());
        let mut after_space = false;
        for letter in text.chars() {
            let space = letter == ' ' || letter == '\t';
            if !(space && after_space) {
                collapsed.push(if space { ' ' } else { letter });
            }
            after_space = space;
        }
        collapsed
    }

    /// What is shown of `message` followed by `suffix` (what is said after it, which is not cut): all of it where it is no more than two
    /// lines, as wide as the text is with no chevron; otherwise, where it is not `expanded`, as much of it as is two lines of the width
    /// it has with the chevron (which is there, as there is more), and an ellipsis. `height_of` is how tall some text is in a width.
    /// Whether there is more than shows is `overflows`, which is what the chevron is for.
    fn fit_text(
        message: &str,
        suffix: &str,
        expanded: bool,
        height_of: impl Fn(&str, f32) -> f32,
    ) -> Fitted {
        let tall =
            |text: &str, width: f32| Self::overflows(height_of(&format!("{text}{suffix}"), width));
        if !tall(message, Self::text_width(false)) {
            return Fitted {
                text: message.to_owned(),
                overflows: false,
            };
        }
        if expanded {
            return Fitted {
                text: message.to_owned(),
                overflows: true,
            };
        }
        let narrow = Self::text_width(true);
        Fitted {
            text: Self::cut_to_fit(message, |text| !tall(text, narrow)),
            overflows: true,
        }
    }

    /// The most of `message` that `fits`, with an ellipsis in place of the rest, and no space before it. Looked for by halves, as the
    /// message may be long: a letter at a time is a measure of the text for each of them. The ellipsis alone where nothing fits.
    fn cut_to_fit(message: &str, fits: impl Fn(&str) -> bool) -> String {
        // Where each letter ends, so that the cut is at a letter and not in the middle of one.
        let ends: Vec<usize> = message
            .char_indices()
            .map(|(at, _)| at)
            .skip(1)
            .chain((!message.is_empty()).then_some(message.len()))
            .collect();
        let cut = |letters: usize| match letters {
            0 => Self::ELLIPSIS.to_string(),
            _ => format!(
                "{}{}",
                message[..ends[letters - 1]].trim_end(),
                Self::ELLIPSIS
            ),
        };
        let (mut fitting, mut over) = (0, ends.len());
        while fitting < over {
            let middle = (fitting + over).div_ceil(2);
            if fits(&cut(middle)) {
                fitting = middle;
            } else {
                over = middle - 1;
            }
        }
        cut(fitting)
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
    /// What is shown of the text, kept for as long as what it was made from is the same: measuring it is not for each build.
    fitted: RefCell<Option<Memo>>,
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
        let (Some(venus), Some(store)) = (Venus::current(), self.store) else {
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
            fitted: RefCell::new(None),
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

        // The text: two lines of it show until it is expanded, and the end of what is cut is an ellipsis. How much of it that is, is found
        // by measuring it in the width it has: as it is not found by the layout after the card is built, the card is never tall for a
        // frame, and a text that was cut is never a line more than it was.
        let expanded = this.expanded;
        let style = fonts::ui().font_size(13).color(theme.text);
        // What a notification that is going on says after its message is not cut; the widest it is: ` 100%`.
        let suffix = if notification.loading && notification.progress.is_some() {
            " 100%"
        } else {
            ""
        };
        let message = ToastCard::collapse_spaces(&notification.message);
        let fitted = {
            let key = (&message, suffix, expanded, ctx.scale);
            let mut memo = this.fitted.borrow_mut();
            match memo.as_ref().filter(|memo| memo.is_for(key)) {
                Some(memo) => memo.fitted.clone(),
                None => {
                    let scale = ctx.scale;
                    let measure = |text: &str, width: f32| {
                        let metrics = ctx.canvas.measure_text_metrics_styled(
                            text,
                            style.font_size as f32 * scale,
                            width * scale,
                            style.font_family,
                            style.font_style,
                            style.font_weight.numeric(),
                        );
                        metrics.height / scale
                    };
                    let fitted = ToastCard::fit_text(&message, suffix, expanded, measure);
                    *memo = Some(Memo {
                        message: message.clone(),
                        suffix,
                        expanded,
                        scale,
                        fitted: fitted.clone(),
                    });
                    fitted
                }
            }
        };
        let overflows = fitted.overflows;
        let text: AnyWidget = tone::message_text(notification, fitted.text, style);

        // The button that shows the rest of the text, and the first lines again: only when there is a rest.
        let more = (overflows || expanded).then(|| {
            let glyph = if expanded {
                Icons::CHEVRON_UP
            } else {
                Icons::CHEVRON_DOWN
            };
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
        assert!(
            !ToastCard::overflows(lines(2.0)),
            "two lines are what a toast shows"
        );
        assert!(ToastCard::overflows(lines(3.0)));
        assert!(ToastCard::overflows(lines(40.0)));
        assert!(
            !ToastCard::overflows(f32::NAN),
            "what is not a height is not a reason for a button"
        );
        assert!(
            !ToastCard::overflows(lines(2.0) + 0.3),
            "a part of a pixel is not a line"
        );
    }

    /// A stand-in for measuring: a line holds as many letters as `width` has 6.5 px, and each line is a line tall.
    fn height_of(text: &str, width: f32) -> f32 {
        let per_line = (width / 6.5).floor().max(1.0) as usize;
        let letters = text.chars().count().max(1);
        letters.div_ceil(per_line) as f32 * ToastCard::LINE_HEIGHT
    }

    #[test]
    fn text_that_fits_two_lines_is_shown_whole_with_no_chevron() {
        for message in ["", "Indexing", &"a".repeat(70)] {
            let fitted = ToastCard::fit_text(message, "", false, height_of);
            assert_eq!(
                (fitted.text.as_str(), fitted.overflows),
                (message, false),
                "{message:?}"
            );
        }
        // As long as there is room for without the chevron: the chevron is not there to take room from it.
        let wide = ToastCard::text_width(false);
        let per_line = (wide / 6.5).floor() as usize;
        let message = "a".repeat(2 * per_line);
        assert!(!ToastCard::fit_text(&message, "", false, height_of).overflows);
    }

    #[test]
    fn text_of_more_than_two_lines_is_cut_to_two_with_an_ellipsis_and_asks_for_the_chevron() {
        let message = "word ".repeat(60);
        let fitted = ToastCard::fit_text(&message, "", false, height_of);
        assert!(fitted.overflows);
        assert!(fitted.text.ends_with('\u{2026}'), "{:?}", fitted.text);
        assert!(
            !fitted.text.contains(" \u{2026}"),
            "no space is left before it"
        );
        assert!(
            message.starts_with(fitted.text.trim_end_matches('\u{2026}')),
            "it is the start of the message"
        );
        // Two lines at the width the text has with the chevron, and not one letter fewer than that holds.
        let narrow = ToastCard::text_width(true);
        assert!(
            !ToastCard::overflows(height_of(&fitted.text, narrow)),
            "it is two lines"
        );
        // The next letter of the message that is not a space would not fit: it is cut where it has to be.
        let cut = fitted.text.trim_end_matches('\u{2026}');
        let rest = &message[cut.len()..];
        let next = rest
            .find(|letter: char| !letter.is_whitespace())
            .expect("there is more of the message");
        let one_more = format!("{}{}\u{2026}", cut, &rest[..=next]);
        assert!(
            ToastCard::overflows(height_of(&one_more, narrow)),
            "{one_more:?} fits"
        );
    }

    #[test]
    fn expanded_text_is_shown_whole_and_still_asks_for_the_chevron() {
        let message = "word ".repeat(60);
        let fitted = ToastCard::fit_text(&message, "", true, height_of);
        assert_eq!(
            (fitted.text.as_str(), fitted.overflows),
            (message.as_str(), true)
        );
    }

    #[test]
    fn what_is_said_after_the_text_is_counted_in_what_fits() {
        let narrow = ToastCard::text_width(false);
        let per_line = (narrow / 6.5).floor() as usize;
        let message = "a".repeat(2 * per_line - 2);
        assert!(!ToastCard::fit_text(&message, "", false, height_of).overflows);
        assert!(
            ToastCard::fit_text(&message, " 100%", false, height_of).overflows,
            "the percentage takes room after it"
        );
    }

    #[test]
    fn the_cut_is_at_a_letter_and_a_very_long_word_or_a_height_that_is_not_a_number_does_not_hurt()
    {
        let fitted = ToastCard::fit_text(&"日本語".repeat(80), "", false, height_of);
        assert!(
            fitted.text.ends_with('\u{2026}') && fitted.overflows,
            "{:?}",
            fitted.text
        );
        let word = "x".repeat(10_000);
        let fitted = ToastCard::fit_text(&word, "", false, height_of);
        assert!(fitted.overflows && fitted.text.chars().count() < 200);
        let fitted = ToastCard::fit_text("anything", "", false, |_, _| f32::NAN);
        assert_eq!(
            (fitted.text.as_str(), fitted.overflows),
            ("anything", false),
            "what is not a height is not a reason to cut"
        );
        assert_eq!(
            ToastCard::cut_to_fit("abc", |_| false),
            "\u{2026}",
            "when nothing fits there is the ellipsis"
        );
        assert_eq!(ToastCard::cut_to_fit("", |_| true), "\u{2026}");
        assert_eq!(
            ToastCard::cut_to_fit("a  b", |text| text.chars().count() <= 3),
            "a\u{2026}",
            "spaces before the ellipsis are dropped"
        );
    }

    #[test]
    fn the_text_is_as_wide_as_the_row_leaves_it_which_was_measured_in_the_app() {
        // The text box was measured at 243 px in the app with the one button; the width here is that, less the margin that is left out.
        assert_eq!(
            ToastCard::text_width(false),
            243.0 - ToastCard::MEASURE_MARGIN
        );
        assert_eq!(
            ToastCard::text_width(true),
            ToastCard::text_width(false) - ToastCard::BUTTON - ToastCard::BUTTON_GAP
        );
    }

    #[test]
    fn a_run_of_spaces_is_one_space_in_what_is_shown_and_a_line_break_is_kept() {
        assert_eq!(
            ToastCard::collapse_spaces("metadata:     Blocking"),
            "metadata: Blocking"
        );
        assert_eq!(
            ToastCard::collapse_spaces("a \t  b"),
            "a b",
            "a tab is a space"
        );
        assert_eq!(
            ToastCard::collapse_spaces("one\ntwo  three"),
            "one\ntwo three",
            "a line break stays"
        );
        assert_eq!(ToastCard::collapse_spaces("日本  語"), "日本 語");
        assert_eq!(ToastCard::collapse_spaces(""), "");
        assert_eq!(ToastCard::collapse_spaces("   "), " ");
        assert_eq!(ToastCard::collapse_spaces("no change"), "no change");
    }

    #[test]
    fn the_chevron_shows_all_of_the_text_and_then_its_first_lines_again() {
        use refractor_workspace::notifications::{Level, Notifications};
        let mut notifications = Notifications::default();
        let id = notifications.push(Level::Error, "a long message");
        let notification = notifications.get(id).expect("kept").clone();
        let mut state = ToastCardState::create(ToastCard::new(notification));
        assert!(!state.expanded, "it starts as two lines");
        state.toggle_expanded();
        assert!(state.expanded);
        state.toggle_expanded();
        assert!(!state.expanded);
    }
}
