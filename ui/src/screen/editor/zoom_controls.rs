use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::haptics::Haptics;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::{LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Center, Container, PanController, PanListener, Row,
    StatelessWidget, Widget,
};
use std::cell::Cell;
use std::rc::Rc;

/// What a press of a zoom button multiplies the zoom by.
const STEP: f32 = 1.25;
/// The smallest a picture is zoomed to: a tenth of how it is fitted.
pub const LEAST: f32 = 0.1;
/// The largest a picture is zoomed to: thirty-two times how it is fitted.
pub const MOST: f32 = 32.0;
/// The zooms below two times at which a tick is felt, besides the ones that are whole numbers from there on.
const DETENTS: [f32; 6] = [0.1, 0.25, 0.5, 1.0, 1.25, 1.5];
/// From this zoom on, every whole number is one at which a tick is felt.
const WHOLE_FROM: f32 = 2.0;

/// Whether the zoom, going from `before` to `after`, reaches or passes a level at which a tick is felt: 10%, 25%, 50%, 100%, 125%,
/// 150%, 200%, and every 100% after that. A level that is left is not felt, and one that is reached is.
pub fn detent_crossed(before: f32, after: f32) -> bool {
    if !(before.is_finite() && after.is_finite()) || before == after {
        return false;
    }
    let rising = after > before;
    let (low, high) = if rising {
        (before, after)
    } else {
        (after, before)
    };
    // A level is reached going up if it is above where the zoom was and not above where it is, and going down if it is not below
    // where it is and below where it was: the level the zoom starts on is left, and the one it ends on is reached.
    let reached = |level: f32| {
        if rising {
            level > low && level <= high
        } else {
            level >= low && level < high
        }
    };
    // Of the whole numbers there is only the first one inside to look at: if it is not inside, none is.
    let first_whole = if rising {
        (low.floor() + 1.0).max(WHOLE_FROM)
    } else {
        low.ceil().max(WHOLE_FROM)
    };
    DETENTS.iter().any(|&level| reached(level)) || reached(first_whole)
}

/// A controller for a picture, which may be zoomed from a tenth of how it is fitted to thirty-two times that.
pub fn controller() -> PanController {
    PanController::with_scale_range(LEAST, MOST)
}

/// Says that a zoom is made by a button: a press of one is felt already, and the tick that tells a pinch it has reached a level is
/// not given for it. Shared by the buttons and by what follows the zoom; every clone is the same.
#[derive(Clone, Default)]
pub struct ButtonZoom(Rc<Cell<bool>>);

impl ButtonZoom {
    /// Runs `zoom`, which changes the zoom for a button.
    fn run(&self, zoom: impl FnOnce()) {
        self.0.set(true);
        zoom();
        self.0.set(false);
    }

    fn active(&self) -> bool {
        self.0.get()
    }
}

/// Calls `redraw` whenever `controller` changes, and gives a tick of the trackpad as a pinch, a double click or a smart zoom brings the
/// zoom to one of its levels. A zoom by a button gives none, but is the zoom the next gesture starts from. The tick goes on for as
/// long as the returned listener is kept.
pub fn follow(
    controller: &PanController,
    buttons: &ButtonZoom,
    redraw: impl Fn() + 'static,
) -> PanListener {
    follow_with(controller, buttons, || Haptics::selection(), redraw)
}

/// [`follow`] with what gives the tick chosen by the caller, which is how a test counts it.
fn follow_with(
    controller: &PanController,
    buttons: &ButtonZoom,
    tick: impl Fn() + 'static,
    redraw: impl Fn() + 'static,
) -> PanListener {
    let last = Cell::new(controller.scale());
    let (watched, buttons) = (controller.clone(), buttons.clone());
    controller.listen(Rc::new(move || {
        let now = watched.scale();
        // The zoom is taken whoever changed it, so that a gesture is judged from where the button left it.
        if detent_crossed(last.replace(now), now) && !buttons.active() {
            tick();
        }
        redraw();
    }))
}

/// The buttons that zoom the picture out and in and fit it, with the zoom between them: `-  150%  +  Fit`. The buttons zoom about the
/// middle of the picture. The zoom is as the picture is fitted: `100%` is the picture as large as the pane has room for.
#[derive(Clone, StatelessWidget)]
pub struct ZoomControls {
    controller: PanController,
    buttons: ButtonZoom,
}

impl ZoomControls {
    pub fn new(controller: PanController, buttons: ButtonZoom) -> Self {
        Self {
            controller,
            buttons,
        }
    }

    /// The zoom as a person reads it: `100%` for fitted.
    fn label(controller: &PanController) -> String {
        format!("{}%", (controller.scale() * 100.0).round() as i32)
    }
}

impl StatelessWidget for ZoomControls {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let small = fonts::ui().font_size(12).color(theme.muted);
        let button =
            |label: &'static str, on_tap: Box<dyn Fn()>| {
                GestureDetector::new()
                    .on_tap(move || on_tap())
                    .child(
                        Container::new().padding(pad(0, 6, 0, 6)).child(
                            Center::new().child(
                                Text::new(label)
                                    .text_style(fonts::ui().font_size(12).color(theme.text)),
                            ),
                        ),
                    )
            };
        let (out, zoom_in, fit) = (
            (self.controller.clone(), self.buttons.clone()),
            (self.controller.clone(), self.buttons.clone()),
            (self.controller.clone(), self.buttons.clone()),
        );
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .gaps(LayoutSpacing::all(4))
            .children([
                button(
                    "\u{2212}",
                    Box::new(move || out.1.run(|| out.0.zoom_by(1.0 / STEP))),
                )
                .boxed(),
                Text::new(Self::label(&self.controller))
                    .text_style(small)
                    .boxed(),
                button(
                    "+",
                    Box::new(move || zoom_in.1.run(|| zoom_in.0.zoom_by(STEP))),
                )
                .boxed(),
                button("Fit", Box::new(move || fit.1.run(|| fit.0.reset()))).boxed(),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_that_is_reached_going_up_is_felt_and_one_that_is_left_is_not() {
        assert!(detent_crossed(0.9, 1.0), "reached 100%");
        assert!(!detent_crossed(1.0, 1.1), "left 100%");
        assert!(detent_crossed(1.0, 1.25), "reached 125%");
        assert!(detent_crossed(1.2, 1.3), "passed 125%");
        assert!(!detent_crossed(1.6, 1.9));
        assert!(detent_crossed(1.9, 2.0), "reached 200%");
        assert!(!detent_crossed(2.0, 2.5), "left 200%");
    }

    #[test]
    fn a_level_that_is_reached_going_down_is_felt_and_one_that_is_left_is_not() {
        assert!(detent_crossed(1.1, 1.0), "reached 100%");
        assert!(!detent_crossed(1.0, 0.9), "left 100%");
        assert!(detent_crossed(2.5, 2.0), "reached 200%");
        assert!(detent_crossed(0.3, 0.2), "passed 25%");
        assert!(!detent_crossed(0.3, 0.26));
        assert!(detent_crossed(0.2, 0.1), "reached 10%");
        assert!(!detent_crossed(0.1, 0.12), "left 10%");
    }

    #[test]
    fn every_whole_number_from_two_on_is_a_level_and_the_numbers_between_are_not() {
        for whole in 2..=32 {
            let whole = whole as f32;
            assert!(detent_crossed(whole - 0.1, whole), "{whole}");
            assert!(detent_crossed(whole + 0.1, whole), "{whole}");
            assert!(detent_crossed(whole - 0.1, whole + 0.1), "{whole}");
        }
        assert!(!detent_crossed(3.1, 3.9));
        assert!(!detent_crossed(7.2, 7.8));
    }

    #[test]
    fn a_large_jump_is_felt_once_and_no_change_or_no_number_is_not() {
        assert!(detent_crossed(0.1, 32.0));
        assert!(detent_crossed(32.0, 0.1));
        assert!(!detent_crossed(1.0, 1.0));
        assert!(!detent_crossed(f32::NAN, 1.0));
        assert!(!detent_crossed(1.0, f32::INFINITY));
    }

    #[test]
    fn the_levels_of_the_buttons_from_fitted_are_felt_where_they_pass_one() {
        // 100% -> 125% -> 156% -> 195% -> 244%: the first, the second, not the third, and the fourth, which passes 200%.
        let steps = [1.0, 1.25, 1.5625, 1.953125, 2.44140625];
        let felt: Vec<bool> = steps
            .windows(2)
            .map(|pair| detent_crossed(pair[0], pair[1]))
            .collect();
        assert_eq!(felt, [true, true, false, true]);
    }

    #[test]
    fn a_controller_for_a_picture_goes_from_a_tenth_to_thirty_two_times() {
        let controller = controller();
        controller.set_viewport((0.0, 0.0), (100.0, 100.0));
        controller.zoom_by(0.0001);
        assert_eq!(controller.scale(), LEAST);
        controller.zoom_by(1e9);
        assert_eq!(controller.scale(), MOST);
    }

    /// A tick counter, and what to call in place of the trackpad's tick.
    fn ticks() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
        let count = Rc::new(Cell::new(0));
        let counted = Rc::clone(&count);
        (count, move || counted.set(counted.get() + 1))
    }

    fn picture() -> PanController {
        let controller = controller();
        controller.set_viewport((0.0, 0.0), (100.0, 100.0));
        controller
    }

    #[test]
    fn a_gesture_that_reaches_a_level_ticks_and_a_button_that_reaches_one_does_not() {
        let controller = picture();
        let buttons = ButtonZoom::default();
        let (count, tick) = ticks();
        let _listener = follow_with(&controller, &buttons, tick, || {});
        controller.zoom_by(1.25);
        assert_eq!(count.get(), 1, "a pinch to 125%");
        buttons.run(|| controller.zoom_by(1.25));
        assert_eq!(count.get(), 1, "a button past 150%");
        controller.zoom_by(1.25);
        assert_eq!(count.get(), 1, "from 156% to 195%, where there is no level");
        controller.zoom_by(1.1);
        assert_eq!(count.get(), 2, "a pinch past 200%");
    }

    #[test]
    fn a_zoom_by_a_button_is_the_zoom_a_gesture_starts_from() {
        let controller = picture();
        let buttons = ButtonZoom::default();
        let (count, tick) = ticks();
        let _listener = follow_with(&controller, &buttons, tick, || {});
        buttons.run(|| controller.zoom_by(2.0));
        // 200% down to 180% leaves a level and reaches none. Had the button's zoom not been taken, the gesture would have come from
        // 100% and passed 125% and 150%.
        controller.zoom_by(0.9);
        assert_eq!(count.get(), 0);
    }

    #[test]
    fn what_draws_the_zoom_is_told_of_a_button_as_it_is_of_a_gesture() {
        let controller = picture();
        let buttons = ButtonZoom::default();
        let redrawn = Rc::new(Cell::new(0));
        let counted = Rc::clone(&redrawn);
        let _listener = follow_with(
            &controller,
            &buttons,
            || {},
            move || counted.set(counted.get() + 1),
        );
        buttons.run(|| controller.zoom_by(1.25));
        controller.zoom_by(1.25);
        assert_eq!(redrawn.get(), 2);
    }

    #[test]
    fn a_button_that_has_zoomed_is_no_longer_in_charge_of_the_ticks() {
        let controller = picture();
        let buttons = ButtonZoom::default();
        let (count, tick) = ticks();
        let _listener = follow_with(&controller, &buttons, tick, || {});
        buttons.run(|| controller.zoom_by(1.25));
        controller.zoom_by(1.25);
        controller.zoom_by(1.25);
        assert_eq!(
            count.get(),
            1,
            "the pinch from 125% to 156% passes 150%, and the next one, to 195%, passes no level"
        );
    }
}
