//! The colors that are written in a text: where each is, what color it is, and how another is written in its place in the same way.
//!
//! They are found by reading the text once from its start, with no more of the language than says what is a comment, a string or a
//! value. That is a walk of the whole text, so it is for a thread that nothing waits for.

use std::ops::Range;

use aimer::Color;
use aimer::picker::ColorNotation;
use refractor_base::language::Language;

mod page;
mod rust;
mod sheet;

/// A color that is written in a text.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenColor {
    /// The byte it begins at for the reader, which is before the path of a Rust one.
    pub at: usize,
    /// The bytes that another color is written over.
    pub range: Range<usize>,
    pub color: Color,
    form: Form,
}

/// How a color is written.
#[derive(Clone, Debug, PartialEq)]
enum Form {
    Css(sheet::CssForm),
    Rust(rust::RustForm),
}

impl WrittenColor {
    /// The colors of `text`, in order. A language that has none that are known has none.
    pub fn all_in(language: Language, text: &str) -> Vec<Self> {
        let mut found = Vec::new();
        match language {
            Language::Css | Language::Scss => sheet::read(text, 0, language == Language::Scss, &mut found),
            Language::Html => page::read(text, &mut found),
            Language::Rust => rust::read(text, &mut found),
            _ => {}
        }
        found
    }

    /// Whether the texts of `language` are read at all.
    pub fn is_read_in(language: Language) -> bool {
        matches!(language, Language::Css | Language::Scss | Language::Html | Language::Rust)
    }

    /// The notation it is written in, or the nearest to it of those of CSS.
    pub fn notation(&self) -> ColorNotation {
        match &self.form {
            Form::Css(form) => form.notation,
            Form::Rust(form) => form.notation(),
        }
    }

    /// What goes over [`range`](Self::range) for `color`: the notation this one has, in its case and its length, where it can say the
    /// color, and the nearest to it where it cannot.
    pub fn rewritten(&self, color: Color) -> String {
        match &self.form {
            Form::Css(form) => form.write(color),
            Form::Rust(form) => form.write(color),
        }
    }
}

#[cfg(test)]
#[path = "tests/colors.rs"]
mod tests;
