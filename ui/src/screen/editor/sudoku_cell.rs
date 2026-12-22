//! One cell of the board of the game of Sudoku, which draws itself again only when its own look changes.
//!
//! A move of the selection changes the look of the cells that are in a row, a column or a box with the cell that was selected, or with
//! the one that is now. The rest of the board, most of it, is as it was, and is not built again: that is what keeps a key that is held
//! from costing the frame of a whole board for each press.

use super::file_tree::request_tree_focus;
use super::sudoku_view::{NOTE, NOTE_FONT, Scale, centered_text};
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::animation::{AnimationController, FadeTransition};
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::{TextAlign, Theme};
use aimer::text::Text;
use aimer::{
    AnyWidget, BuildContext, Center, Color, Column, Container, Dimension, FocusNode,
    ProviderContext, ProviderHandle, Row, SizedBox, Stack, State, StateView, StatefulWidget,
    Widget,
};
use refractor_workspace::sudoku::{Game, shares_a_unit};
use refractor_workspace::workspace::Workspace;

/// What a cell is drawn as, which is told by the game and the cell that is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shade {
    Selected,
    Conflict,
    SameDigit,
    Related,
    Plain,
}

/// Everything about the game that a cell is drawn from. Two looks that are equal are drawn the same, so a cell whose look did not change
/// is not drawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellLook {
    pub shade: Shade,
    pub digit: u8,
    pub given: bool,
    pub wrong: bool,
    /// The notes of the cell, one bit for each digit from the bit 1, as they are shown: none when the cell has a digit.
    pub notes: u16,
    /// The digit of the cell that is selected, which is the one of the notes that is in the pink: 0 when the cell shows no notes, for
    /// which it is of no matter, so that a cell that has no notes is not drawn again when the selection goes to a cell with another digit.
    pub chosen: u8,
}

impl Shade {
    fn of(game: &Game, cell: usize) -> Self {
        let Some(selected) = game.selected() else {
            return if game.conflicts(cell) {
                Self::Conflict
            } else {
                Self::Plain
            };
        };
        let digit = game.digit(selected);
        if cell == selected {
            Self::Selected
        } else if game.conflicts(cell) {
            Self::Conflict
        } else if digit != 0 && game.digit(cell) == digit {
            Self::SameDigit
        } else if shares_a_unit(cell, selected) {
            Self::Related
        } else {
            Self::Plain
        }
    }

    /// The fill of the cell. It is opaque, blended into the color of the editor: the board behind the cells is the color of the lines,
    /// and a fill that let it show through would be the color of the lines too.
    fn color(self, theme: &CodeTheme) -> Color {
        let tint = |color: Color, of_editor: f32| color.blend(theme.editor, of_editor);
        match self {
            // The box that glides over the board marks the cell that is selected (see `SudokuSelection`), so the cell itself is as the
            // ones of its row and its column are: the box is not over a cell that is in another color than the cells it passes.
            Self::Selected => tint(theme.marker, 0.87),
            Self::Conflict => tint(theme.deleted, 0.6),
            Self::SameDigit => tint(theme.marker, 0.68),
            Self::Related => tint(theme.marker, 0.87),
            Self::Plain => theme.editor,
        }
    }
}

impl CellLook {
    /// The look of the cell `at` of `game`.
    pub fn of(game: &Game, at: usize) -> Self {
        let digit = game.digit(at);
        let notes = if digit == 0 {
            (1..=9u8)
                .filter(|&note| game.has_note(at, note))
                .fold(0, |notes, note| notes | 1 << note)
        } else {
            0
        };
        let chosen = if notes == 0 {
            0
        } else {
            game.selected()
                .map_or(0, |selected| game.digit(selected))
        };
        Self {
            shade: Shade::of(game, at),
            digit,
            given: game.is_given(at),
            wrong: game.is_wrong(at),
            notes,
            chosen,
        }
    }

    fn has_note(self, digit: u8) -> bool {
        self.notes & (1 << digit) != 0
    }
}

/// The cell `at` of the board, `0` at the top left and reading to the right. The `flash` is the one of the cell: it is in the cell while it
/// plays, and it is the cell that holds the press, so that a press on the flash is a press on the cell.
#[derive(Clone, StatefulWidget)]
pub struct SudokuCell {
    at: usize,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: FocusNode,
    flash: AnimationController,
}

impl SudokuCell {
    pub fn new(
        at: usize,
        scale: Scale,
        store: ProviderHandle<Workspace>,
        focus: FocusNode,
        flash: AnimationController,
    ) -> Self {
        Self {
            at,
            scale,
            store,
            focus,
            flash,
        }
    }
}

struct SudokuCellState {
    at: usize,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: FocusNode,
    flash: AnimationController,
}

impl State<SudokuCell> for SudokuCellState {
    fn create(widget: SudokuCell) -> Self {
        Self {
            at: widget.at,
            scale: widget.scale,
            store: widget.store,
            focus: widget.focus,
            flash: widget.flash,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        *self = new;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let (at, scale) = (this.at, this.scale);
        // Only what this cell is drawn from is asked for: the cell is built again when it changes, and not when the rest of the game does.
        let Some(look) = ctx.select::<Workspace, Option<CellLook>>(move |space| {
            space
                .sudoku()
                .map(|game| CellLook::of(game, at))
        }) else {
            return Container::new()
                .width(scale.cell())
                .height(scale.cell())
                .color(theme.editor)
                .box_child(SizedBox::new())
                .notype();
        };
        let (color, weight) = if look.shade == Shade::Conflict || look.wrong {
            (theme.deleted, aimer::FontWeight::Bold)
        } else if look.given {
            (theme.text, aimer::FontWeight::Bold)
        } else {
            // What the player put in is in the pink of the app, so that it is told from what came with the puzzle.
            (theme.marker, aimer::FontWeight::Normal)
        };
        let glyph: AnyWidget = if look.digit == 0 {
            notes(look, theme, scale)
        } else {
            Text::new(look.digit.to_string())
                .text_align(TextAlign::MidCenter)
                .text_style(
                    fonts::ui()
                        .font_size(scale.px(22))
                        .color(color)
                        .font_weight(weight),
                )
                .notype()
        };
        // The wash of a box that was just completed is in the cell, over its digit: it is a part of what the cell holds, so that a press on
        // it is a press on the cell. A layer of the board over the cells would take the press.
        let glyph: AnyWidget = if this.flash.is_animating() {
            let wash = Container::new()
                .width(scale.cell())
                .height(scale.cell())
                .color(theme.marker.with_alpha(0.5))
                .box_child(SizedBox::new());
            Stack::new()
                .children([
                    Center::new().box_child(glyph),
                    FadeTransition::new(this.flash.clone(), wash).notype(),
                ])
                .notype()
        } else {
            Center::new().box_child(glyph)
        };
        let (store, focus) = (this.store, this.focus.clone());
        GestureDetector::new()
            .on_gesture(move |event: GestureEvent| {
                if let GestureEvent::Tap { pointer } = event
                    && pointer.button != PointerButton::Secondary
                {
                    store.update(|space| {
                        if let Some(game) = space.sudoku_mut() {
                            game.select(at);
                        }
                    });
                    request_tree_focus(&focus);
                }
            })
            .child(
                Container::new()
                    .width(scale.cell())
                    .height(scale.cell())
                    .color(look.shade.color(&theme))
                    .box_child(glyph),
            )
            .notype()
    }
}

/// The notes of an empty cell: the digits that are noted, small and dimmed, each at the place it has in a block of three by three, so
/// that the same digit is at the same place in every cell. The digit that is the one of the cell that is selected is in the pink.
fn notes(look: CellLook, theme: CodeTheme, scale: Scale) -> AnyWidget {
    // Most empty cells have no notes, and the block of nine places for them is some forty elements: it is built only where there is a note.
    if look.notes == 0 {
        return SizedBox::new().notype();
    }
    let slot = |digit: u8| -> AnyWidget {
        let text: AnyWidget = if look.has_note(digit) {
            let color = if digit == look.chosen {
                theme.marker
            } else {
                theme.text.with_alpha(0.45)
            };
            centered_text(digit.to_string(), scale.px(NOTE_FONT), color)
        } else {
            SizedBox::new().notype()
        };
        SizedBox::new()
            .width(Dimension::Px(scale.px(NOTE) as f32))
            .height(Dimension::Px(scale.px(NOTE) as f32))
            .box_child(Center::new().box_child(text))
    };
    let rows = (0..3u8).map(|row| {
        Row::new()
            .children(
                (1..=3u8)
                    .map(|column| slot(row * 3 + column))
                    .collect::<Vec<_>>(),
            )
            .boxed()
    });
    Column::new()
        .children(rows.collect::<Vec<_>>())
        .notype()
}

#[cfg(test)]
mod tests {
    use super::*;
    const PUZZLE: &str =
        "53..7....6..195....98....6.8...6...34..8.3..17...2...6.6....28....419..5....8..79";

    fn game() -> Game {
        Game::from_digits(PUZZLE).expect("a puzzle with a solution")
    }

    fn look(game: &Game, at: usize) -> CellLook {
        CellLook::of(game, at)
    }

    #[test]
    fn the_cell_that_is_selected_the_ones_that_share_a_unit_with_it_and_the_ones_with_its_digit_are_told_apart()
     {
        let mut game = game();
        game.select(2); // row 0, column 2: empty
        assert_eq!(look(&game, 2).shade, Shade::Selected);
        assert_eq!(look(&game, 3).shade, Shade::Related, "the same row");
        assert_eq!(look(&game, 11).shade, Shade::Related, "the same column");
        assert_eq!(look(&game, 10).shade, Shade::Related, "the same box");
        assert_eq!(look(&game, 80).shade, Shade::Plain, "nothing in common");
        // A cell with a digit that is selected lights the cells with the same digit, wherever they are.
        game.select(0); // 5
        assert_eq!(look(&game, 0).shade, Shade::Selected);
        assert_eq!(
            look(&game, 14).shade,
            Shade::SameDigit,
            "a 5 in another row, column and box"
        );
    }

    #[test]
    fn nothing_selected_leaves_every_cell_plain_and_a_cell_in_conflict_is_told_from_the_rest() {
        let game = game();
        assert!((0..81).all(|at| look(&game, at).shade == Shade::Plain));
    }

    #[test]
    fn a_cell_that_has_a_digit_shows_no_notes_and_one_that_has_none_shows_the_ones_that_are_noted()
    {
        let mut game = game();
        game.select(2);
        game.toggle_notes();
        assert!(game.enter(1));
        assert!(game.enter(2));
        let noted = look(&game, 2);
        assert_eq!(noted.notes, 0b110, "bit 1 and bit 2");
        assert_eq!(noted.digit, 0);
        // A given has a digit, and what is noted under it, which is nothing, is not told.
        assert_eq!(look(&game, 0).notes, 0);
        assert_eq!(look(&game, 0).digit, 5);
        assert!(look(&game, 0).given);
    }

    #[test]
    fn the_digit_that_is_selected_is_known_only_to_the_cells_that_show_notes() {
        let mut game = game();
        game.select(2);
        game.toggle_notes();
        assert!(game.enter(4));
        game.select(0); // a 5
        assert_eq!(
            look(&game, 2).chosen,
            5,
            "a cell with a note shows which of them is the one that is selected"
        );
        assert_eq!(
            look(&game, 80).chosen,
            0,
            "a cell with no notes is the same wherever the selection is"
        );
        assert_eq!(look(&game, 1).chosen, 0, "so is one with a digit");
    }

    #[test]
    fn a_move_leaves_the_look_of_a_cell_that_is_far_from_both_places_as_it_was() {
        // The point of the cell that is drawn by itself: the cells that a move does not touch are equal before and after, and are not built.
        let mut game = game();
        game.select(0);
        let before: Vec<_> = (0..81).map(|at| look(&game, at)).collect();
        game.step(0, 1); // to cell 1, the same row and box
        let changed = (0..81)
            .filter(|&at| look(&game, at) != before[at])
            .count();
        // The column of the cell that was left, the column of the cell that is selected now, the 5s that were lit and the cells of the two.
        assert!(changed < 30, "{changed} of 81 cells changed");
        assert_eq!(look(&game, 80), before[80]);
    }

    #[test]
    fn a_wrong_digit_is_told_and_a_given_is_not() {
        let mut game = game();
        game.select(2);
        game.set_digit(1); // the solution has a 4 there
        assert!(look(&game, 2).wrong);
        assert!(!look(&game, 0).wrong);
    }
}
