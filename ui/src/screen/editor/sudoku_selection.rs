//! The box that marks the selected cell of the game of Sudoku, and glides to the cell that is selected next.
//!
//! It is moved by the compositor and not by a rebuild: the box is recorded once, and each frame only where it is shown changes. A
//! widget that is rebuilt on every frame of a glide has to say, on every frame, what it has painted over and where it was: the compositor
//! that moves a recorded node knows both, and leaves no part of the old place behind.
//!
//! It hears which cell the game selects itself, so that a move builds the cells that change and nothing else: not the page, and not this.

use aimer::animation::{AnimatedPaint, AnimationController, PaintPresentation, curves};
use aimer::canvas::Mat3;
use aimer::decoration::BoxDecoration;
use aimer::provider::Observation;
use aimer::time::Duration;
use aimer::{
    BuildContext, Color, Container, ProviderContext, ProviderHandle, SizedBox, State, StateView,
    StatefulWidget, Widget,
};
use refractor_workspace::workspace::Workspace;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The box of `side` logical pixels and of `color`, over the cell that is selected. `offsets` are how far from the left, or from the top,
/// of the board each of the nine columns, or rows, begins, in logical pixels. It is meant to be one of the layers of a stack that is as
/// large as the board; it shows nothing while no cell is selected.
#[derive(Clone, StatefulWidget)]
pub struct SudokuSelection {
    offsets: [f32; 9],
    side: u32,
    color: Color,
}

/// Where the box is, going from a place to another: a position that is kept in step with a controller, which a widget draws by.
pub struct Glide {
    from: Cell<(f32, f32)>,
    to: Cell<(f32, f32)>,
    controller: AnimationController,
}

impl Glide {
    /// A box at `place`, going nowhere.
    pub fn new(place: (f32, f32)) -> Self {
        let controller = AnimationController::new(SudokuSelection::GLIDE, curves::EASE_OUT);
        controller.set_value(1.0);
        Self {
            from: Cell::new(place),
            to: Cell::new(place),
            controller,
        }
    }

    /// The controller that is moving, which a widget draws by.
    pub fn controller(&self) -> AnimationController {
        self.controller.clone()
    }

    /// The places the box goes from and to.
    pub fn span(&self) -> ((f32, f32), (f32, f32)) {
        (self.from.get(), self.to.get())
    }

    /// Where the box is when the glide is at `progress`, which is `0.0` at its start and `1.0` at its end, where it is at its target.
    pub fn at(&self, progress: f32) -> (f32, f32) {
        Self::between(self.from.get(), self.to.get(), progress)
    }

    /// Where the box is on the line from `from` to `to`, `progress` of the way.
    pub fn between(from: (f32, f32), to: (f32, f32), progress: f32) -> (f32, f32) {
        (
            from.0 + (to.0 - from.0) * progress,
            from.1 + (to.1 - from.1) * progress,
        )
    }

    /// Where the box is now.
    pub fn position(&self) -> (f32, f32) {
        self.at(self.controller.value())
    }

    /// Puts the box at `place` at once, with no glide: for the first cell that is selected, which there is no cell before to come from.
    /// The controller runs all the same, though the box does not move, because a frame is asked for only while it runs, and a box that is
    /// put, or hidden, is shown so by the frame that is asked for.
    pub fn jump(&self, place: (f32, f32)) {
        if !place.0.is_finite() || !place.1.is_finite() {
            return;
        }
        self.from.set(place);
        self.to.set(place);
        self.controller.reset();
        self.controller.forward_from_first_tick();
    }

    /// Where the box goes now. A glide that is on goes on from where the box is, and does not start from where it began: a key that is held
    /// moves the selection on every few frames, and the box follows without going back. A target that is the one it goes to
    /// is no change, and one that is not a place is not gone to.
    pub fn retarget(&self, target: (f32, f32)) {
        if target == self.to.get() || !target.0.is_finite() || !target.1.is_finite() {
            return;
        }
        self.from.set(self.position());
        self.to.set(target);
        self.controller.reset();
        self.controller.forward_from_first_tick();
    }
}

/// What the box shows: where it is, from the cells that the game selects, and whether it is shown at all. It is shared by the widget and
/// by the observer of the game, which is how a move reaches the box without the widget being built again: a widget that is built again
/// is a new element, and the board that the box is over, which is laid out with it, is laid out again with it.
pub struct Shown {
    offsets: Cell<[f32; 9]>,
    glide: Glide,
    selected: Cell<Option<usize>>,
}

impl Shown {
    pub fn new(offsets: [f32; 9]) -> Self {
        Self {
            offsets: Cell::new(offsets),
            glide: Glide::new((0.0, 0.0)),
            selected: Cell::new(None),
        }
    }

    pub fn glide(&self) -> &Glide {
        &self.glide
    }

    /// Whether a cell is selected, and the box is over it.
    pub fn visible(&self) -> bool {
        self.selected.get().is_some()
    }

    /// Where the cell `selected` is.
    fn place(&self, selected: usize) -> (f32, f32) {
        let offsets = self.offsets.get();
        (offsets[selected % 9], offsets[selected / 9])
    }

    /// The cell that is selected now: the box glides to it from the one it was over, or is put on it when it was over none. A cell that is
    /// the one it is over is no change.
    pub fn show(&self, selected: Option<usize>) {
        let before = self.selected.replace(selected);
        match (before, selected) {
            (_, Some(now)) if before == Some(now) => {}
            (Some(_), Some(now)) => self.glide.retarget(self.place(now)),
            (_, Some(now)) => self.glide.jump(self.place(now)),
            // Hidden where it is: the box is not drawn, and the next cell that is selected has it put there.
            (Some(_), None) => self.glide.jump(self.glide.span().1),
            (None, None) => {}
        }
    }

    /// The columns and the rows are at other places, as the game is drawn larger or smaller: the box is put over the cell it is over.
    pub fn set_offsets(&self, offsets: [f32; 9]) {
        self.offsets.set(offsets);
        if let Some(selected) = self.selected.get() {
            self.glide.jump(self.place(selected));
        }
    }
}

impl SudokuSelection {
    /// How long the box takes to glide to the next cell. It is short, so that a key that is held, or the keys of a few moves one after
    /// the other, are followed and not waited for.
    pub const GLIDE: Duration = Duration::from_millis(120);

    pub fn new(offsets: [f32; 9], side: u32, color: Color) -> Self {
        Self {
            offsets,
            side,
            color,
        }
    }
}

struct SudokuSelectionState {
    side: u32,
    color: Color,
    shown: Rc<Shown>,
    /// Hears every change of the game for as long as the box is, and ends with it.
    observation: RefCell<Option<Observation>>,
}

impl State<SudokuSelection> for SudokuSelectionState {
    fn create(widget: SudokuSelection) -> Self {
        Self {
            side: widget.side,
            color: widget.color,
            shown: Rc::new(Shown::new(widget.offsets)),
            observation: RefCell::new(None),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.side = new.side;
        self.color = new.color;
        self.shown.set_offsets(new.shown.offsets.get());
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        // The widget is not built again with a move: it asks for no part of the game, and hears the game instead, so that what a move
        // costs is the cells that change and the frames of the glide.
        let store = ProviderHandle::<Workspace>::of(ctx);
        let selected = |space: &Workspace| space.sudoku().and_then(|game| game.selected());
        this.shown.show(selected(&store.read()));
        if this.observation.borrow().is_none() {
            let shown = this.shown.clone();
            let observation = store.observe(move |space| {
                shown.show(selected(space));
                aimer::events::window::request_animation_frame();
            });
            *this.observation.borrow_mut() = Some(observation);
        }
        let side = this.side;
        let wash = Container::new()
            .width(side)
            .height(side)
            .decoration(BoxDecoration::new().background_color(this.color))
            .box_child(SizedBox::new());
        // The box is laid out at the top left of the board, and shown at the place it glides to: the transform is how far from there.
        // It takes no input, so that a press on the cell under it is the cell's.
        let shown = this.shown.clone();
        AnimatedPaint::new(this.shown.glide().controller(), wash)
            .inert()
            .geometry_effect(move |progress, _size, _origin| {
                let (x, y) = shown.glide().at(progress);
                let opacity = if shown.visible() { 1.0 } else { 0.0 };
                PaintPresentation {
                    transform: Mat3::translate(x, y),
                    opacity,
                    corner_radius: 0.0,
                    reveal: None,
                }
            })
            .notype()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glide_that_was_not_told_of_a_target_is_at_the_place_it_was_made_at_and_goes_nowhere() {
        let glide = Glide::new((10.0, 20.0));
        assert_eq!(glide.span(), ((10.0, 20.0), (10.0, 20.0)));
        assert_eq!(glide.position(), (10.0, 20.0));
        assert!(!glide.controller().is_animating());
    }

    #[test]
    fn the_places_between_two_are_on_the_line_from_one_to_the_other() {
        let glide = Glide::new((0.0, 0.0));
        glide.retarget((100.0, 40.0));
        assert_eq!(glide.at(0.0), (0.0, 0.0));
        assert_eq!(glide.at(0.5), (50.0, 20.0));
        assert_eq!(glide.at(1.0), (100.0, 40.0));
        // Going back, left and up, is the same.
        let back = Glide::new((100.0, 40.0));
        back.retarget((0.0, 0.0));
        assert_eq!(back.at(0.25), (75.0, 30.0));
    }

    #[test]
    fn a_new_target_starts_the_glide_from_where_the_box_is_and_a_target_that_is_the_same_does_nothing()
     {
        let glide = Glide::new((0.0, 0.0));
        glide.retarget((100.0, 0.0));
        assert_eq!(glide.span(), ((0.0, 0.0), (100.0, 0.0)));
        assert!(glide.controller().is_animating(), "it goes");
        // The same target again, as a rebuild of the view that has not moved the selection says it: nothing starts over.
        glide.retarget((100.0, 0.0));
        assert_eq!(glide.span(), ((0.0, 0.0), (100.0, 0.0)));
        // A target that comes while it goes on is gone to from the place the box is at, so that it does not jump back to where it began.
        let here = glide.position();
        glide.retarget((100.0, 100.0));
        assert_eq!(glide.span().0, here);
        assert_eq!(glide.span().1, (100.0, 100.0));
    }

    #[test]
    fn a_target_that_cannot_be_a_place_is_not_gone_to() {
        let glide = Glide::new((5.0, 5.0));
        glide.retarget((f32::NAN, 1.0));
        glide.retarget((1.0, f32::INFINITY));
        assert_eq!(glide.span(), ((5.0, 5.0), (5.0, 5.0)));
        assert_eq!(glide.position(), (5.0, 5.0));
    }

    fn shown() -> Shown {
        // Cells 100 pixels apart, so that a place is told from its index.
        Shown::new(std::array::from_fn(|index| index as f32 * 100.0))
    }

    #[test]
    fn nothing_is_shown_until_a_cell_is_selected_and_the_first_one_is_not_glided_to() {
        let shown = shown();
        assert!(!shown.visible());
        shown.show(Some(10)); // row 1, column 1
        assert!(shown.visible());
        assert_eq!(
            shown.glide().span(),
            ((100.0, 100.0), (100.0, 100.0)),
            "it is put there"
        );
        assert_eq!(shown.glide().position(), (100.0, 100.0));
        assert!(
            shown.glide().controller().is_animating(),
            "so that the frame that shows it is asked for"
        );
    }

    #[test]
    fn a_move_glides_from_the_cell_that_was_selected_to_the_one_that_is() {
        let shown = shown();
        shown.show(Some(10));
        shown.show(Some(11)); // the next column
        assert_eq!(shown.glide().span(), ((100.0, 100.0), (200.0, 100.0)));
        shown.show(Some(11));
        assert_eq!(
            shown.glide().span(),
            ((100.0, 100.0), (200.0, 100.0)),
            "the same cell is no move"
        );
    }

    #[test]
    fn no_cell_selected_hides_the_box_and_the_next_one_is_put_and_not_glided_to() {
        let shown = shown();
        shown.show(Some(10));
        shown.show(None);
        assert!(!shown.visible());
        assert!(
            shown.glide().controller().is_animating(),
            "so that the frame that hides it is asked for"
        );
        shown.show(Some(20)); // row 2, column 2
        assert!(shown.visible());
        assert_eq!(shown.glide().span(), ((200.0, 200.0), (200.0, 200.0)));
    }

    #[test]
    fn other_places_for_the_columns_and_the_rows_move_the_box_that_is_shown_and_do_not_glide_it() {
        // The game is drawn larger, or smaller: the cell is the same, and where it is is not.
        let shown = shown();
        shown.show(Some(10));
        shown.set_offsets(std::array::from_fn(|index| index as f32 * 125.0));
        assert_eq!(shown.glide().span(), ((125.0, 125.0), (125.0, 125.0)));
        assert!(shown.visible());
    }
}
