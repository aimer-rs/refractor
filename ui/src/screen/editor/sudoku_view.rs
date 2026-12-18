//! The tab of the game of Sudoku that `:Open Sudoku` opens: the board, the digits to put on it, and the games to start. The rules are
//! [`refractor_workspace::sudoku`]'s; this draws the game and takes the pointer and the keys that play it.

use super::context_menu::Dense;
use super::file_tree::request_tree_focus;
use super::sudoku_cell::SudokuCell;
use super::sudoku_clock::SudokuClock;
use super::sudoku_selection::SudokuSelection;
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::animation::{AnimationController, Curve};
use aimer::events::element::{Modifiers, NamedKey};
use aimer::events::pointer::PointerButton;
use aimer::grid::{Grid, GridItem, GridTrack};
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::TextField;
use aimer::style::{
    BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextAlign, Theme,
};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded,
    FocusNode, ProviderContext, ProviderHandle, Row, SizedBox, Stack, State, StateView,
    StatefulWidget, Widget,
};
use refractor_workspace::sudoku::{CELLS, Difficulty, Game, Line, Progress};
use refractor_workspace::workspace::Workspace;
use std::cell::Cell;
use std::time::Duration;

/// How wide and tall a cell of the board is.
const CELL: u32 = 42;
/// The lines between the cells, and the heavier ones between the boxes of three by three and around the board. They are the gaps
/// between the cells, that the color of the board shows through, and not borders: a cell with a border on two sides is drawn with one.
const THIN: u32 = 1;
const THICK: u32 = 2;
/// How much of the color of the lines is the color of the page behind them: the lines inside a box are dim, so that the ones between
/// the boxes, which are bright and wider, are what the eye follows.
const THIN_FADE: f32 = 0.78;
const THICK_FADE: f32 = 0.1;
/// How much larger the game is drawn than the sizes that are written here, which are the ones of a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scale(f32);

impl Scale {
    const WINDOWED: Self = Self(1.0);
    /// A window that takes the whole screen has the room for a larger game, which is then easier to read from where one sits.
    const FULLSCREEN: Self = Self(1.25);

    fn of(fullscreen: bool) -> Self {
        if fullscreen {
            Self::FULLSCREEN
        } else {
            Self::WINDOWED
        }
    }

    /// `base`, in the size of the game. It is for widths, heights and sizes of type: the lines between the cells are as thin on a
    /// large game as on a small one.
    pub(super) fn px(self, base: u32) -> u32 {
        (base as f32 * self.0).round() as u32
    }

    /// How wide and tall a cell is.
    pub(super) fn cell(self) -> u32 {
        self.px(CELL)
    }

    /// How wide and tall the board is: nine cells, the two lines inside each box, the two between the boxes, and its rim.
    fn board(self) -> u32 {
        9 * self.cell() + 6 * THIN + 4 * THICK
    }
}
/// How wide and tall the place of a note is: three of them are in a cell. And how large its digit is.
pub(super) const NOTE: u32 = 13;
pub(super) const NOTE_FONT: u32 = 10;
/// How wide a key of a digit is, and how much room is between the keys.
const KEY: u32 = 30;
/// How wide the list of the shortcuts is, and how far it is from the board.
const SHORTCUTS: u32 = 250;
const BESIDE: u32 = 32;
/// What the keys do, as the list beside the board says it: what it does, then the keys, written as the menus of the app write them.
#[cfg(any(target_os = "macos", target_os = "ios"))]
const KEYS: [(&str, &str); 5] = [
    ("Put a digit", "1 - 9"),
    ("Empty the cell", "\u{232b}  \u{2326}  0"),
    ("Move", "WASD  \u{2190} \u{2191} \u{2193} \u{2192}"),
    ("Notes mode", "N"),
    ("Choose a cell", "Click"),
];
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
const KEYS: [(&str, &str); 5] = [
    ("Put a digit", "1 - 9"),
    ("Empty the cell", "Backspace  Del  0"),
    ("Move", "WASD  \u{2190} \u{2191} \u{2193} \u{2192}"),
    ("Notes mode", "N"),
    ("Choose a cell", "Click"),
];

/// The flash of a cell: nothing until `from`, then it rises to its brightest half way to `to` and falls to nothing at `to` (the two
/// are parts of the time of the controller, from 0 to 1), and nothing after. The value of the controller is the opacity of the flash.
///
/// Every cell of a line that is completed has a controller of the same length and a window of its own, one after the other: that is
/// how the cells light one by one, with a controller that has no delay.
struct Window {
    from: f32,
    to: f32,
}

impl Curve for Window {
    fn transform(&self, t: f32) -> f32 {
        if t <= self.from || t >= self.to {
            return 0.0;
        }
        ((t - self.from) / (self.to - self.from) * std::f32::consts::PI).sin()
    }
}

/// How the cells of a line that was just completed flash: each for `pulse`, the next one `step` after the one before.
#[derive(Clone, Copy)]
struct Wave {
    step: Duration,
    pulse: Duration,
}

impl Wave {
    /// A box: its nine cells at once.
    const BOX: Wave = Wave {
        step: Duration::ZERO,
        pulse: Duration::from_millis(1000),
    };
    /// A row or a column: from its first cell to its last.
    const LINE: Wave = Wave {
        step: Duration::from_millis(70),
        pulse: Duration::from_millis(600),
    };
    /// The whole board: row by row, the cells that follow each other closer, as there are nine times more.
    const BOARD: Wave = Wave {
        step: Duration::from_millis(18),
        pulse: Duration::from_millis(700),
    };

    fn of(line: Line) -> Self {
        match line {
            Line::Box(_) => Self::BOX,
            Line::Row(_) | Line::Column(_) => Self::LINE,
            Line::Board => Self::BOARD,
        }
    }

    /// Starts the flash of `cells`, in the order they are given, on the controllers `flashes` (one for each cell of the board).
    fn play(self, cells: &[usize], flashes: &[AnimationController]) {
        let Some(last) = u32::try_from(cells.len().saturating_sub(1)).ok() else {
            return;
        };
        // The controllers all run for as long as the last cell does, and each has its pulse in the part that is its own.
        let run = self.step * last + self.pulse;
        let total = run.as_secs_f32();
        for (nth, cell) in cells.iter().enumerate() {
            let from = (self.step * nth as u32).as_secs_f32() / total;
            let to = from + self.pulse.as_secs_f32() / total;
            let flash = &flashes[*cell];
            flash.reset();
            flash.set_duration(run);
            flash.set_curve(Window { from, to });
            flash.forward_from_first_tick();
        }
    }
}

/// The game in a tab. It keeps the focus, so that the keys play it.
#[derive(Clone, StatefulWidget)]
pub struct SudokuView;

struct SudokuViewState {
    focus: FocusNode,
    /// How lit each cell is, as a row, a column, a box or the board that was just completed flashes: one controller for each cell, from
    /// the one at the top left.
    flashes: Vec<AnimationController>,
    /// What was done when the view was last built, so that what is done now is told from what was.
    /// `None` until the first build: what is done when the tab is opened is not celebrated.
    progress: Cell<Option<Progress>>,
}

impl State<SudokuView> for SudokuViewState {
    fn create(_widget: SudokuView) -> Self {
        Self {
            focus: FocusNode::new(),
            flashes: (0..CELLS)
                .map(|_| AnimationController::new(Wave::BOX.pulse, Window { from: 0.0, to: 1.0 }))
                .collect(),
            progress: Cell::new(None),
        }
    }

    fn init_state(&mut self) {
        // The game is played with the keys as soon as its tab is shown.
        request_tree_focus(&self.focus);
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let focus = this.focus.clone();
        let scale = Scale::of(Popup::watch_fullscreen(ctx));
        let Some(game) =
            ctx.select::<Workspace, Option<Frame>>(|space| space.sudoku().map(Frame::of))
        else {
            return Container::new()
                .color(theme.editor)
                .box_child(SizedBox::new())
                .notype();
        };

        // A key that types a character, such as a digit, is not a key chord: the window hands it to what has the focus as text, and
        // `Shortcuts` only sees the chords. What takes the text without a field to type in is a field that is not seen: it holds the focus
        // of the tab, takes every character that is typed (the digits play, and nothing is ever left in it), and the keys that
        // erase and move.
        // What was not done at the last build and is now flashes; a game that is new, or a tab that was just opened, does not. The
        // rows and the columns are started after the boxes, so that a cell that the move completes in both plays the longer wave.
        let progress = game.progress;
        let before = this
            .progress
            .replace(Some(progress))
            .unwrap_or(progress);
        let done = progress.newly_done(before);
        for line in done.iter().rev() {
            Wave::of(*line).play(&line.cells(), &this.flashes);
        }
        if !done.is_empty() {
            aimer::events::window::request_animation_frame();
        }

        let play = move |change: &dyn Fn(&mut Game)| {
            store.update(|space| {
                if let Some(game) = space.sudoku_mut() {
                    change(game);
                }
            })
        };
        let keys = TextField::new()
            .focus_node(focus.clone())
            .auto_focus(true)
            .decoration(Color::Transparent)
            .cursor_color(aimer::Colors::Transparent)
            .text_style(
                fonts::ui()
                    .font_size(1)
                    .color(Color::Transparent),
            )
            .on_text_input(move |typed: &str| {
                play(&|game| {
                    for typed in typed.chars() {
                        game.type_char(typed);
                    }
                });
                true
            })
            .on_key(move |key: &NamedKey, modifiers: &Modifiers| {
                // A key with Cmd or Ctrl is a shortcut of the app, and is not the game's.
                if modifiers.ctrl || modifiers.meta {
                    return false;
                }
                match key {
                    NamedKey::Backspace | NamedKey::Delete => play(&|game| {
                        game.clear();
                    }),
                    NamedKey::ArrowUp => play(&|game| game.step(-1, 0)),
                    NamedKey::ArrowDown => play(&|game| game.step(1, 0)),
                    NamedKey::ArrowLeft => play(&|game| game.step(0, -1)),
                    NamedKey::ArrowRight => play(&|game| game.step(0, 1)),
                    _ => return false,
                }
                true
            });
        let keys = SizedBox::new()
            .width(Dimension::Px(1.0))
            .height(Dimension::Px(1.0))
            .box_child(keys);

        let content = SizedBox::new()
            .width(Dimension::Px((scale.board() + BESIDE) as f32))
            .box_child(
                Column::new()
                    .gaps(LayoutSpacing::all(16))
                    .children([
                        centered(scale, title(theme, scale)),
                        centered(scale, levels(&game, theme, scale, store, &focus)),
                        wide(scale, SudokuClock::new(scale.px(13)).notype()),
                        Row::new()
                            .children([board(theme, scale, store, &focus, &this.flashes)])
                            .notype(),
                        centered(scale, digits(&game, theme, scale, store, &focus)),
                        centered(scale, status(&game, theme, scale)),
                    ]),
            );
        let page = Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(28, 28, 28, 28))
            .box_child(Center::new().box_child(content));
        Stack::new()
            .add_child(page)
            .add_child(keys)
            .notype()
    }
}

/// What fills a space as wide as the board.
fn wide(scale: Scale, child: AnyWidget) -> AnyWidget {
    SizedBox::new()
        .width(Dimension::Px(scale.board() as f32))
        .box_child(child)
        .notype()
}

/// What is in the middle of a space as wide as the board.
fn centered(scale: Scale, child: AnyWidget) -> AnyWidget {
    SizedBox::new()
        .width(Dimension::Px(scale.board() as f32))
        .box_child(Center::new().box_child(child))
        .notype()
}

fn title(theme: CodeTheme, scale: Scale) -> AnyWidget {
    Text::new("Sudoku")
        .text_style(
            fonts::ui()
                .font_size(scale.px(20))
                .color(theme.text)
                .font_weight(aimer::FontWeight::Bold),
        )
        .notype()
}

/// The three levels, and the button for a new game of the level that is played.
fn levels(
    game: &Frame,
    theme: CodeTheme,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: &FocusNode,
) -> AnyWidget {
    let levels = Difficulty::ALL.map(|level| {
        let chosen = level == game.difficulty;
        button(
            level.label(),
            chosen,
            theme,
            scale,
            store,
            focus,
            move |space| space.new_sudoku(level),
        )
    });
    let again = game.difficulty;
    Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(6))
        .children(
            levels
                .into_iter()
                .chain(std::iter::once(button(
                    "New Game",
                    false,
                    theme,
                    scale,
                    store,
                    focus,
                    move |space| space.new_sudoku(again),
                )))
                .collect::<Vec<_>>(),
        )
        .notype()
}

/// A label that starts a game when it is pressed, in the pink of the app when it is the level that is played.
fn button(
    label: &'static str,
    chosen: bool,
    theme: CodeTheme,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: &FocusNode,
    press: impl Fn(&mut Workspace) + 'static,
) -> AnyWidget {
    let focus = focus.clone();
    let (fill, text) = if chosen {
        (theme.marker.with_alpha(0.18), theme.marker)
    } else {
        (Color::Transparent, theme.text)
    };
    let edge = if chosen { theme.marker } else { theme.divider };
    GestureDetector::new()
        .on_gesture(move |event: GestureEvent| {
            if let GestureEvent::Tap { pointer } = event
                && pointer.button != PointerButton::Secondary
            {
                store.update(|space| press(space));
                request_tree_focus(&focus);
            }
        })
        .child(
            Container::new()
                .padding(pad(scale.px(5), scale.px(10), scale.px(5), scale.px(10)))
                .decoration(
                    BoxDecoration::new()
                        .background_color(fill)
                        .border_radius(6)
                        .border(BoxBorder::all(
                            BorderSlice::new()
                                .color(edge)
                                .style(BorderStyle::Solid)
                                .stroke(1.0),
                        )),
                )
                .box_child(
                    Text::new(label).text_style(fonts::ui().font_size(scale.px(13)).color(text)),
                ),
        )
        .notype()
}

/// How wide the separator that follows the cell `index` of a row or a column is: heavier where a box of three ends.
fn separator(index: usize) -> f32 {
    if index % 3 == 2 {
        THICK as f32
    } else {
        THIN as f32
    }
}

/// The tracks of a row or of a column: a cell, then the separator that follows it, and so on; the last cell has none. They are in
/// logical pixels, so the board is as large on a screen that has more pixels to the inch as it is on one that has not.
fn tracks(scale: Scale) -> Vec<GridTrack> {
    (0..9)
        .flat_map(|index| {
            let cell = GridTrack::Px(scale.cell() as f32);
            (index < 8)
                .then(|| [cell, GridTrack::Px(separator(index))])
                .into_iter()
                .flatten()
                .chain((index == 8).then_some(cell))
        })
        .collect()
}

/// How far from the top, or from the left, of the board the cell `index` of a row or of a column begins: the rim, then the cells and the
/// lines that are before it. It is where the box that marks the selected cell is put, and it is in the pixels the tracks are.
fn offset(scale: Scale, index: usize) -> f32 {
    THICK as f32
        + (0..index)
            .map(|before| scale.cell() as f32 + separator(before))
            .sum::<f32>()
}

/// What the page is drawn from besides the cells and the box on the selected cell, which ask the game for themselves: the level, the digits
/// that are still to go, the mode of the notes, whether the game is solved, and what is done. The page is built again when it changes, and
/// not with a move of the selection, which changes none of it.
#[derive(Clone, Debug, PartialEq)]
struct Frame {
    difficulty: Difficulty,
    remaining: [usize; 9],
    notes_mode: bool,
    solved: bool,
    progress: Progress,
}

impl Frame {
    fn of(game: &Game) -> Self {
        Self {
            difficulty: game.difficulty(),
            remaining: std::array::from_fn(|index| game.remaining(index as u8 + 1)),
            notes_mode: game.notes_mode(),
            solved: game.is_solved(),
            progress: game.progress(),
        }
    }
}

/// The nine rows of nine cells as one grid. The separators are tracks of their own, with nothing in them, so that what is behind the
/// grid, the color of the lines, is what shows in them.
fn board(
    theme: CodeTheme,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: &FocusNode,
    flashes: &[AnimationController],
) -> AnyWidget {
    // A cell whose flash is playing has it in it (see `SudokuCell`).
    let cells = (0..CELLS).map(|at| {
        let cell = SudokuCell::new(at, scale, store, focus.clone(), flashes[at].clone()).notype();
        GridItem::new(cell).at(at / 9 * 2, at % 9 * 2)
    });
    // The page shows through the thin separators, which are tracks with nothing in them, so it is the color of the thin lines. The
    // heavy ones are tracks that a strip of their own fills, and the rim is the color of the container that the thin lines are in. A
    // grid does not have two items in one place: the strips that go down are whole, and the ones across are in the three pieces that
    // the ones that go down leave, so that they cross where the lines of the boxes do.
    let thin = theme.text.blend(theme.editor, THIN_FADE);
    let thick = theme.text.blend(theme.editor, THICK_FADE);
    let strip = move |color: Color| {
        Container::new()
            .decoration(BoxDecoration::new().background_color(color))
            .box_child(SizedBox::new())
            .notype()
    };
    let (heavy, box_tracks) = ([5, 11], 5);
    let down = heavy.into_iter().map(|at| {
        GridItem::new(strip(thick))
            .at(0, at)
            .row_span(tracks(scale).len())
    });
    let across = heavy
        .into_iter()
        .flat_map(|at| (0..3).map(move |piece| (at, piece * (box_tracks + 1))));
    let across = across.map(|(at, from)| {
        GridItem::new(strip(thick))
            .at(at, from)
            .column_span(box_tracks)
    });
    let strips = down.chain(across);
    let inside = scale.board() - 2 * THICK;
    let lines = Container::new()
        .width(scale.board())
        .height(scale.board())
        .decoration(BoxDecoration::new().background_color(thick))
        .padding(LayoutSpacing::all(THICK))
        .box_child(
            Container::new()
                .width(inside)
                .height(inside)
                .decoration(BoxDecoration::new().background_color(thin))
                .box_child(
                    Grid::new()
                        .columns(tracks(scale))
                        .rows(tracks(scale))
                        .children(cells.chain(strips).collect::<Vec<_>>()),
                ),
        )
        .notype();
    // The box that marks the selected cell asks the game for the cell itself: there is none while no cell is selected.
    let offsets = std::array::from_fn(|index| offset(scale, index));
    let layers = vec![
        lines,
        SudokuSelection::new(offsets, scale.cell(), theme.marker.with_alpha(0.4)).notype(),
    ];
    // A stack takes all the room it is given, so it is as large as the board.
    SizedBox::new()
        .width(scale.board())
        .height(scale.board())
        .box_child(Stack::new().children(layers))
}

/// The nine digits, each with how many of it are still to go on the board, and the button that empties the cell.
fn digits(
    game: &Frame,
    theme: CodeTheme,
    scale: Scale,
    store: ProviderHandle<Workspace>,
    focus: &FocusNode,
) -> AnyWidget {
    let keys = (1..=9u8).map(|number| {
        let left = game.remaining[usize::from(number) - 1];
        let color = if left == 0 {
            theme.muted.with_alpha(0.45)
        } else {
            theme.text
        };
        let focus = focus.clone();
        GestureDetector::new()
            .on_gesture(move |event: GestureEvent| {
                if let GestureEvent::Tap { pointer } = event
                    && pointer.button != PointerButton::Secondary
                {
                    store.update(|space| {
                        if let Some(game) = space.sudoku_mut() {
                            game.enter(number);
                        }
                    });
                    request_tree_focus(&focus);
                }
            })
            .child(
                Container::new()
                    .width(scale.px(KEY))
                    .padding(pad(scale.px(4), 0, scale.px(4), 0))
                    .decoration(
                        BoxDecoration::new()
                            .border_radius(6)
                            .border(BoxBorder::all(
                                BorderSlice::new()
                                    .color(theme.divider)
                                    .style(BorderStyle::Solid)
                                    .stroke(THIN),
                            )),
                    )
                    .box_child(Center::new().box_child(Column::new().children([
                        centered_text(number.to_string(), scale.px(18), color),
                        centered_text(left.to_string(), scale.px(10), theme.muted),
                    ]))),
            )
            .boxed()
    });
    let erase = button("Erase", false, theme, scale, store, focus, |space| {
        if let Some(game) = space.sudoku_mut() {
            game.clear();
        }
    });
    // Out of the notes mode, a digit is put in the cell; in it, the digit is noted in the cell. The button says which, and so does the key.
    let notes = button(
        "Notes (N)",
        game.notes_mode,
        theme,
        scale,
        store,
        focus,
        |space| {
            if let Some(game) = space.sudoku_mut() {
                game.toggle_notes();
            }
        },
    );
    let digits = Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(3))
        .children(keys.collect::<Vec<_>>())
        .notype();
    let tools = Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(6))
        .children([erase, notes])
        .notype();
    Column::new()
        .gaps(LayoutSpacing::all(10))
        .children([centered(scale, digits), centered(scale, tools)])
        .notype()
}

/// A line of text that is as wide as what is in it, so that what holds it can put it in the middle.
pub(super) fn centered_text(text: String, size: u32, color: Color) -> AnyWidget {
    Center::new()
        .box_child(
            Text::new(text)
                .text_align(TextAlign::MidCenter)
                .text_style(fonts::ui().font_size(size).color(color)),
        )
        .notype()
}

/// What the player is told when the game is solved. That it is locked, for the mistakes, and for how long, is said in the line above the
/// board (see [`SudokuClock`]).
fn status(game: &Frame, theme: CodeTheme, scale: Scale) -> AnyWidget {
    let (text, color) = if game.solved {
        ("Solved. Start another with New Game.", theme.success)
    } else {
        ("", theme.success)
    };
    Text::new(text)
        .text_align(TextAlign::MidCenter)
        .text_style(fonts::ui().font_size(scale.px(13)).color(color))
        .notype()
}

/// The keys that play the game, in the look of the menus of the app: the panel and the 13 px rows of them, the name of what a key does
/// at the left in the color of the text and the keys at the right in the muted pink.
fn shortcuts(theme: CodeTheme) -> AnyWidget {
    let rows = KEYS.map(|(does, keys)| {
        Container::new()
            .height(Dense::ROW_HEIGHT)
            .padding(pad(
                0,
                Dense::ITEM_PADDING as u32,
                0,
                Dense::ITEM_PADDING as u32,
            ))
            .box_child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(Dense::HINT_GAP as u32))
                    .children([
                        Expanded::new()
                            .child(
                                Text::new(does).text_style(
                                    fonts::ui()
                                        .font_size(Dense::FONT)
                                        .color(theme.text),
                                ),
                            )
                            .boxed(),
                        Text::new(keys)
                            .text_style(
                                fonts::ui()
                                    .font_size(Dense::FONT)
                                    .color(theme.muted),
                            )
                            .boxed(),
                    ]),
            )
            .boxed()
    });
    SizedBox::new()
        .width(Dimension::Px(SHORTCUTS as f32))
        .box_child(
            Container::new()
                .decoration(Popup::frame(theme))
                .padding(LayoutSpacing::all(Dense::PANEL_PADDING))
                .box_child(Column::new().children(rows.into_iter().collect::<Vec<_>>())),
        )
        .notype()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_has_the_sizes_that_are_written_and_the_whole_screen_has_larger_ones() {
        let (window, screen) = (Scale::of(false), Scale::of(true));
        assert_eq!(
            (window.cell(), window.board()),
            (CELL, 9 * CELL + 6 * THIN + 4 * THICK)
        );
        assert!(screen.cell() > window.cell() && screen.board() > window.board());
        assert_eq!(screen.cell(), 53, "42 and a quarter, rounded");
        assert_eq!(screen.px(0), 0);
    }

    #[test]
    fn the_flash_of_a_cell_rises_to_full_in_the_middle_of_its_window_and_is_nothing_outside_it() {
        let window = Window { from: 0.0, to: 1.0 };
        assert_eq!(window.transform(0.0), 0.0);
        assert!((window.transform(0.5) - 1.0).abs() < 1e-6);
        assert!(
            window.transform(1.0).abs() < 1e-6,
            "it ends as nothing, so that a cell that stopped flashing is not lit"
        );
        assert!(window.transform(0.25) > 0.0 && window.transform(0.25) < window.transform(0.5));
        assert!(
            (window.transform(0.25) - window.transform(0.75)).abs() < 1e-6,
            "it falls as it rose"
        );
        assert!((0..=100).all(|step| (0.0..=1.0).contains(&window.transform(step as f32 / 100.0))));
        let inside = Window { from: 0.2, to: 0.6 };
        assert_eq!(
            (
                inside.transform(0.0),
                inside.transform(0.2),
                inside.transform(0.6),
                inside.transform(0.9)
            ),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert!((inside.transform(0.4) - 1.0).abs() < 1e-6);
    }

    fn controllers() -> Vec<AnimationController> {
        (0..CELLS)
            .map(|_| AnimationController::new(Wave::BOX.pulse, Window { from: 0.0, to: 1.0 }))
            .collect()
    }

    /// The time, as a part of the run of the controller of `cell`, at which it is the brightest.
    fn peak(flashes: &[AnimationController], cell: usize) -> f32 {
        let curve = flashes[cell].curve();
        (0..=1000)
            .map(|step| step as f32 / 1000.0)
            .max_by(|a, b| {
                curve
                    .transform(*a)
                    .total_cmp(&curve.transform(*b))
            })
            .expect("steps")
    }

    #[test]
    fn the_cells_of_a_row_light_one_after_the_other_with_the_delay_of_a_wave_and_the_rest_do_not() {
        let flashes = controllers();
        let row = Line::Row(3).cells();
        Wave::LINE.play(&row, &flashes);
        let run = flashes[row[0]].duration();
        assert_eq!(
            run,
            Wave::LINE.step * 8 + Wave::LINE.pulse,
            "as long as the last cell takes"
        );
        assert!(
            row.iter()
                .all(|cell| flashes[*cell].duration() == run),
            "every cell runs as long"
        );
        let peaks: Vec<f32> = row
            .iter()
            .map(|cell| peak(&flashes, *cell))
            .collect();
        assert!(
            peaks.windows(2).all(|pair| pair[1] > pair[0]),
            "from the left to the right: {peaks:?}"
        );
        let step = Wave::LINE.step.as_secs_f32() / run.as_secs_f32();
        assert!(
            peaks
                .windows(2)
                .all(|pair| (pair[1] - pair[0] - step).abs() < 0.002),
            "{step} apart: {peaks:?}"
        );
        let first_peak = peaks[0];
        assert!(
            flashes[row[8]]
                .curve()
                .transform(first_peak)
                .abs()
                < 1e-6,
            "the last is not lit when the first is"
        );
        assert!(
            flashes[row[0]].curve().transform(1.0).abs() < 1e-6,
            "and every one is out at the end"
        );
        assert!(flashes[row[8]].curve().transform(1.0).abs() < 1e-6);
        let idle = (0..CELLS)
            .filter(|cell| !row.contains(cell))
            .all(|cell| flashes[cell].duration() == Wave::BOX.pulse);
        assert!(idle, "the other cells are not touched");
    }

    #[test]
    fn the_cells_of_a_column_light_from_the_top_and_those_of_a_box_all_together() {
        let flashes = controllers();
        let column = Line::Column(7).cells();
        Wave::LINE.play(&column, &flashes);
        let peaks: Vec<f32> = column
            .iter()
            .map(|cell| peak(&flashes, *cell))
            .collect();
        assert!(
            peaks.windows(2).all(|pair| pair[1] > pair[0]),
            "from the top to the bottom: {peaks:?}"
        );
        let flashes = controllers();
        let square = Line::Box(4).cells();
        Wave::BOX.play(&square, &flashes);
        assert!(
            square
                .iter()
                .all(|cell| flashes[*cell].duration() == Wave::BOX.pulse)
        );
        assert!(
            square
                .iter()
                .all(|cell| (peak(&flashes, *cell) - 0.5).abs() < 0.002),
            "at the same time"
        );
    }

    #[test]
    fn the_board_lights_row_by_row_in_the_order_it_is_read_and_ends_together() {
        let flashes = controllers();
        Wave::BOARD.play(&Line::Board.cells(), &flashes);
        let peaks: Vec<f32> = (0..CELLS)
            .map(|cell| peak(&flashes, cell))
            .collect();
        assert!(
            peaks.windows(2).all(|pair| pair[1] > pair[0]),
            "cell by cell"
        );
        assert_eq!(
            flashes[0].duration(),
            Wave::BOARD.step * 80 + Wave::BOARD.pulse
        );
        assert!(flashes[80].curve().transform(1.0).abs() < 1e-6);
    }

    #[test]
    fn a_cell_is_where_the_cells_and_the_lines_before_it_leave_it_in_either_size() {
        for scale in [Scale::WINDOWED, Scale::FULLSCREEN] {
            let cell = scale.cell() as f32;
            assert_eq!(offset(scale, 0), THICK as f32, "after the rim");
            for index in 0..8 {
                let between = offset(scale, index + 1) - offset(scale, index) - cell;
                assert_eq!(between, separator(index), "the line after cell {index}");
            }
            assert_eq!(
                offset(scale, 8) + cell + THICK as f32,
                scale.board() as f32,
                "the last cell ends where the rim begins"
            );
            // The offsets are the ones of the tracks of the grid: the first of them after the rim, then the cell and the line, and so on.
            let tracks = tracks(scale);
            for index in 0..9 {
                let before: f32 = tracks[..index * 2]
                    .iter()
                    .map(|track| {
                        if let GridTrack::Px(px) = track {
                            *px
                        } else {
                            0.0
                        }
                    })
                    .sum();
                assert_eq!(offset(scale, index), THICK as f32 + before, "cell {index}");
            }
        }
    }

    #[test]
    fn the_board_is_as_wide_as_the_tracks_of_its_grid_in_either_size() {
        for scale in [Scale::WINDOWED, Scale::FULLSCREEN] {
            let seams: u32 = (0..8)
                .map(|index| separator(index) as u32)
                .sum();
            assert_eq!(
                scale.board(),
                9 * scale.cell() + seams + 2 * THICK,
                "{scale:?}"
            );
            assert_eq!(tracks(scale).len(), 17);
        }
    }
}
