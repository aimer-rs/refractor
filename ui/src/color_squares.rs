//! The colors that are written in a file, the square of those of a line that is in the margin after its number, and the picker that a
//! press on a square opens.
//!
//! The text is read on another thread, a moment after it stops changing. What was found is kept as the offsets of the text that was
//! read, and a line is asked about by moving them by the edits made since.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};

use aimer::input::input::{FieldSpot, GutterSwatch, TextSnapshot};
use aimer::picker::ColorNotation;
use aimer::time::Duration;
use aimer::{Color, Venus};
use refractor_base::redraw::Redraw;
use refractor_text::colors::WrittenColor;
use refractor_text::completion::Completer;
use refractor_text::document::Document;

use crate::pane_answers::{Kept, PaneAnswers};

/// What a press on the square of a line opens: the picker for its color, or what asks which of its colors is meant. It is given them, in
/// the order of the line, and where the square is.
pub type OpenPicker = Rc<dyn Fn(Vec<LineColor>, FieldSpot)>;

/// A color of the line whose square was pressed.
#[derive(Clone)]
pub struct LineColor {
    squares: Rc<ColorSquares>,
    at: usize,
    pub color: Color,
    /// How it is written.
    pub text: String,
}

impl LineColor {
    /// Begins to pick the color: nothing if the text was changed since and it is not there any more.
    pub fn pick(&self) -> Option<Rc<PickedColor>> {
        self.squares.pick(self.at)
    }
}

/// An edit: the bytes that were replaced, and the bytes of what is there now.
type Edit = (Range<usize>, Range<usize>);

/// What was found, and in which text.
pub(crate) struct Found {
    colors: Vec<WrittenColor>,
    text: TextSnapshot,
}

/// The squares of one pane's file. There is one for each pane, and it lives as long as the pane does.
pub struct ColorSquares {
    document: Rc<Document>,
    completer: Rc<Completer>,
    found: Kept<Found>,
    /// The text that was asked about last, and what was done to it since it was read, so that the lines of a frame find it once.
    edited: RefCell<Option<(TextSnapshot, Option<Edit>)>>,
    /// Which wait for a reading is the latest: an earlier one finds it is not and does nothing.
    generation: Cell<u64>,
    /// What a press on a square opens, which the build of the pane says.
    open: RefCell<Option<OpenPicker>>,
    /// What draws the pane again when the squares change.
    changed: Redraw,
}

impl ColorSquares {
    /// How long after the text settles it is read again.
    pub const EDIT_DELAY: Duration = Duration::from_millis(150);
    /// The most squares of a file that are drawn: a file with more has the first of them.
    pub const MOST: usize = 3000;

    /// The squares of a pane of `document`: those that were there when it was last shown are drawn until it is read.
    pub fn new(document: Rc<Document>, completer: Rc<Completer>) -> Rc<Self> {
        let found = Rc::clone(&document.kept_by_view::<PaneAnswers>().colors);
        Rc::new(Self {
            document,
            completer,
            found,
            edited: RefCell::default(),
            generation: Cell::default(),
            open: RefCell::default(),
            changed: Redraw::default(),
        })
    }

    /// Whether the file is one that colors are looked for in.
    pub fn is_for(document: &Document) -> bool {
        WrittenColor::is_read_in(document.language)
    }

    /// Adds what is called to draw the pane again when the squares change, which says whether the pane is still there.
    pub fn on_change(&self, hook: Rc<dyn Fn() -> bool>) {
        self.changed.add(hook);
    }

    /// Says what a press on a square opens.
    pub fn on_open(&self, open: OpenPicker) {
        *self.open.borrow_mut() = Some(open);
    }

    /// Reads the text again `delay` from now, unless it is asked for again before. Does nothing outside the runtime.
    pub fn schedule(self: &Rc<Self>, delay: Duration) {
        let Some(venus) = Venus::current() else {
            return;
        };
        let wanted = self.generation.get() + 1;
        self.generation.set(wanted);
        let (this, waited) = (Rc::downgrade(self), venus.sleep(delay));
        let reader = Rc::clone(&venus);
        venus.spawn(async move {
            let _ = waited.await;
            let latest = |this: &Weak<Self>| {
                this.upgrade()
                    .filter(|this| this.generation.get() == wanted)
            };
            let Some((text, language)) = latest(&this)
                .map(|this| (this.document.controller.snapshot(), this.document.language))
            else {
                return;
            };
            let read = text.clone();
            let colors = reader
                .spawn_blocking(move || {
                    let mut colors = WrittenColor::all_in(language, &read.slice(0..read.len()));
                    colors.truncate(Self::MOST);
                    colors
                })
                .await;
            if let Some(this) = latest(&this) {
                this.show(colors, text);
            }
        });
    }

    /// Takes over what was found in `text`. The pane is drawn again, for what is new and not for the same.
    fn show(&self, colors: Vec<WrittenColor>, text: TextSnapshot) {
        let same = match self.found.borrow().as_ref() {
            Some(found) => found.colors == colors,
            None => colors.is_empty(),
        };
        if same {
            // The offsets are the same in the newer text, and are of it from now on: an edit is told from the nearest text.
            if let Some(found) = self.found.borrow_mut().as_mut() {
                found.text = text;
            }
            *self.edited.borrow_mut() = None;
            return;
        }
        *self.found.borrow_mut() = Some(Found { colors, text });
        *self.edited.borrow_mut() = None;
        self.changed.fire();
    }

    /// The colors that begin in line `line` of `text`, the text as it is, where they are in it.
    fn of_line(&self, text: &TextSnapshot, line: usize) -> Vec<WrittenColor> {
        let found = self.found.borrow();
        let Some(found) = found.as_ref().filter(|found| !found.colors.is_empty() && line < text.line_count()) else {
            return Vec::new();
        };
        let mut edited = self.edited.borrow_mut();
        if !edited.as_ref().is_some_and(|(asked, _)| asked.ptr_eq(text)) {
            *edited = Some((text.clone(), found.text.diff(text)));
        }
        let edit = edited.as_ref().and_then(|(_, edit)| edit.as_ref());
        // Where a color is, or would be if it was not in what was replaced: in the order of the colors, so the first is searched for.
        let place = |color: &WrittenColor| match edit {
            Some((old, new)) if color.at >= old.end => color.at - old.end + new.end,
            Some((_, new)) => color.at.min(new.end),
            None => color.at,
        };
        let line = text.line_range(line);
        let first = found.colors.partition_point(|color| place(color) < line.start);
        found.colors[first..]
            .iter()
            .take_while(|color| place(color) <= line.end)
            .filter_map(|color| match edit {
                Some(edit) => moved(color, edit),
                None => Some(color.clone()),
            })
            .collect()
    }

    /// The square of the colors of line `line` of `text`, the text as it is: none for a line without colors.
    pub fn square_of(self: &Rc<Self>, text: &TextSnapshot, line: usize) -> Option<GutterSwatch> {
        let mut colors: Vec<Color> = Vec::new();
        for written in self.of_line(text, line) {
            if !colors.contains(&written.color) {
                colors.push(written.color);
            }
        }
        if colors.is_empty() {
            return None;
        }
        let square = GutterSwatch::new(colors);
        // A file that is only read has its colors shown, and no picker for them.
        if self.document.is_read_only() {
            return Some(square);
        }
        let this = Rc::downgrade(self);
        Some(square.on_press(move |spot| {
            if let Some(this) = this.upgrade() {
                this.press(line, spot);
            }
        }))
    }

    /// Opens what is to be opened for the colors of line `line` of the text as it is, whose square is at `spot`.
    fn press(self: &Rc<Self>, line: usize, spot: FieldSpot) {
        let open = self.open.borrow().clone();
        let colors = self.pressed(line);
        if let Some(open) = open.filter(|_| !colors.is_empty()) {
            open(colors, spot);
        }
    }

    /// The colors of line `line` of the text as it is, to choose from.
    fn pressed(self: &Rc<Self>, line: usize) -> Vec<LineColor> {
        let text = self.document.controller.snapshot();
        self.of_line(&text, line)
            .into_iter()
            .map(|written| LineColor {
                squares: Rc::clone(self),
                at: written.at,
                color: written.color,
                text: text.slice(written.range).into_owned(),
            })
            .collect()
    }

    /// The color at the byte `at` of the text as it is, to be picked.
    fn pick(self: &Rc<Self>, at: usize) -> Option<Rc<PickedColor>> {
        self.catch_up();
        let color = {
            let found = self.found.borrow();
            let colors = &found.as_ref()?.colors;
            colors.iter().find(|color| color.at == at)?.clone()
        };
        let text = self.document.controller.snapshot();
        Some(PickedColor::new(Rc::clone(self), color, &text))
    }

    /// Moves what was found to where it is in the text as it is, which may have been edited since it was read.
    fn catch_up(&self) {
        let text = self.document.controller.snapshot();
        if let Some(found) = self.found.borrow_mut().as_mut()
            && let Some(edit) = found.text.diff(&text)
        {
            found.colors = found
                .colors
                .iter()
                .filter_map(|color| moved(color, &edit))
                .collect();
            found.text = text;
            *self.edited.borrow_mut() = None;
        }
    }

    /// The colors of the file, each once, in the order they are in it.
    pub fn colors(&self) -> Vec<Color> {
        let mut colors = Vec::new();
        for color in self.found.borrow().iter().flat_map(|found| &found.colors) {
            if !colors.contains(&color.color) {
                colors.push(color.color);
            }
            if colors.len() == Self::MOST_OFFERED {
                break;
            }
        }
        colors
    }

    /// The most colors of the file that the picker offers.
    const MOST_OFFERED: usize = 18;

    /// Shows at once what an edit of the picker made of a color of the text that was [caught up](Self::catch_up) with: `before` is what
    /// its bytes were, and `now` what it is.
    fn repaint(&self, before: &Range<usize>, now: &WrittenColor) {
        let text = self.document.controller.snapshot();
        if let Some(found) = self.found.borrow_mut().as_mut() {
            let edit = (before.clone(), now.range.clone());
            let colors = std::mem::take(&mut found.colors);
            found.colors = colors
                .iter()
                .filter_map(|color| if color.at == now.at { Some(now.clone()) } else { moved(color, &edit) })
                .collect();
            found.text = text;
        }
        *self.edited.borrow_mut() = None;
        self.changed.fire();
    }
}

/// `color` where it is after an edit that replaced the first of the ranges by the second, if it was not in what was replaced.
fn moved(color: &WrittenColor, (old, new): &Edit) -> Option<WrittenColor> {
    let mut color = color.clone();
    if color.at >= old.end {
        let by = |at: usize| at - old.end + new.end;
        color.range = by(color.range.start)..by(color.range.end);
        color.at = by(color.at);
    } else if color.range.end > old.start {
        return None;
    }
    Some(color)
}

/// A color of the file while it is being picked. What is picked is written in the text at once, and all of it is one step to undo.
/// Dropping it ends the picking and keeps what was picked.
pub struct PickedColor {
    squares: Rc<ColorSquares>,
    /// The color as it was found, which says how each of the others is written, over the bytes that it has now.
    written: RefCell<WrittenColor>,
    /// What those bytes say: where they say something else, the text was changed by something else, and is left alone.
    text: RefCell<String>,
    edited: Cell<bool>,
}

impl PickedColor {
    fn new(squares: Rc<ColorSquares>, written: WrittenColor, text: &TextSnapshot) -> Rc<Self> {
        // However long the picking goes on, its edits are one step, and what was typed before is not in it.
        squares
            .document
            .controller
            .set_undo_merge_window(Duration::MAX);
        let said = text.slice(written.range.clone()).to_string();
        Rc::new(Self {
            squares,
            written: RefCell::new(written),
            text: RefCell::new(said),
            edited: Cell::new(false),
        })
    }

    /// The color as it is.
    pub fn color(&self) -> Color {
        self.written.borrow().color
    }

    /// The notation it is written in.
    pub fn notation(&self) -> ColorNotation {
        self.written.borrow().notation()
    }

    /// The colors to offer: those of the file.
    pub fn offered(&self) -> Vec<Color> {
        self.squares.colors()
    }

    /// Whether the text still says what was last written there.
    fn is_there(&self) -> bool {
        let text = self.squares.document.controller.snapshot();
        let range = self.written.borrow().range.clone();
        let is_whole = range.end <= text.len() && !self.squares.document.is_read_only();
        is_whole && text.slice(range) == self.text.borrow().as_str()
    }

    /// Writes `color` in the text, in the way the one that was there is written.
    pub fn set(&self, color: Color) {
        if !self.is_there() {
            return;
        }
        let before = self.written.borrow().range.clone();
        let said = self.written.borrow().rewritten(color);
        if said == *self.text.borrow() {
            return;
        }
        self.squares.catch_up();
        let controller = &self.squares.document.controller;
        self.squares
            .completer
            .without_menu(|| controller.replace_range(before.clone(), &said));
        self.edited.set(true);
        {
            let mut written = self.written.borrow_mut();
            written.range = before.start..before.start + said.len();
            written.color = color;
        }
        *self.text.borrow_mut() = said;
        self.squares.repaint(&before, &self.written.borrow());
    }

    /// Takes back all that was picked.
    pub fn take_back(&self) {
        if self.edited.get() && self.is_there() {
            self.edited.set(false);
            let controller = &self.squares.document.controller;
            self.squares.completer.without_menu(|| controller.undo());
            self.squares.schedule(Duration::ZERO);
        }
    }
}

impl Drop for PickedColor {
    fn drop(&mut self) {
        self.squares
            .document
            .controller
            .set_undo_merge_window(Document::UNDO_WINDOW);
    }
}

#[cfg(test)]
#[path = "tests/color_squares.rs"]
mod tests;
