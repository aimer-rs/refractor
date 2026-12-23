//! How many spaces a level of indent is in a text, read from the text: a page that is indented by two is gone on with by two,
//! whatever the settings say of a new one.

use std::cell::RefCell;

use aimer::input::input::TextSnapshot;
use refractor_base::language::Language;

use crate::auto_indent::AutoIndent;

/// The level of the text it was asked about last, which is kept for as long as the text is the same.
pub struct IndentUnit {
    /// What the settings say a level is.
    spaces: usize,
    /// Whether the text is read for it: only a page is, whose files are as often of two spaces as of four.
    reads: bool,
    /// The text, and what was found in it.
    known: RefCell<Option<(TextSnapshot, Option<usize>)>>,
}

impl IndentUnit {
    /// How many lines are read, from the first.
    const LINES: usize = 400;
    /// The widest that a level is.
    const WIDEST: usize = 8;

    /// The level of the texts in `language`, which is `spaces` where a text does not say.
    pub fn new(language: Language, spaces: usize) -> Self {
        Self {
            spaces: spaces.max(1),
            reads: language == Language::Html,
            known: RefCell::new(None),
        }
    }

    /// How many spaces a level is in `text`.
    pub fn of(&self, text: &TextSnapshot) -> usize {
        if !self.reads {
            return self.spaces;
        }
        let mut known = self.known.borrow_mut();
        let found = match &*known {
            Some((of, found)) if of.ptr_eq(text) => *found,
            _ => {
                let found = Self::found_in(text);
                *known = Some((text.clone(), found));
                found
            }
        };
        found.unwrap_or(self.spaces)
    }

    /// How many spaces a level is to be once `text` is formatted: what it is now, where that is a width that anyone means, and
    /// else what the settings say, as for a page whose indents are all over the place.
    pub fn for_format(&self, text: &TextSnapshot) -> usize {
        match self.of(text) {
            unit @ (2 | 4 | 8) => unit,
            _ => self.spaces,
        }
    }

    /// The step that most of the lines which are deeper than the one before them are deeper by, and the smaller of two that are as
    /// common. `None` for a text with no such line, or that is indented with tabs.
    fn found_in(text: &TextSnapshot) -> Option<usize> {
        let mut steps = [0usize; Self::WIDEST + 1];
        let mut before = 0;
        for number in 0..text.line_count().min(Self::LINES) {
            let line = text.line_range(number);
            let Some(indent) = AutoIndent::indent_of(text, line.start, line.end) else {
                continue;
            };
            if indent.contains('\t') {
                return None;
            }
            // A line of only blanks is as deep as nothing.
            if matches!(text.byte_at(line.start + indent.len()), None | Some(b'\n' | b'\r')) {
                continue;
            }
            // A step of one is a line that is out of place, such as the ` *` of a comment.
            let step = indent.len().saturating_sub(before);
            if (2..=Self::WIDEST).contains(&step) {
                steps[step] += 1;
            }
            before = indent.len();
        }
        (2..=Self::WIDEST)
            .rev()
            .max_by_key(|&step| steps[step])
            .filter(|&step| steps[step] > 0)
    }
}

#[cfg(test)]
#[path = "tests/indent_unit.rs"]
mod tests;
