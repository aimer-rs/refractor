//! The commenting shortcut in a language that has no comment of a line: `<!-- -->` in HTML and `/* */` in CSS. In a page, the
//! CSS and the JavaScript that are written in it are commented as they are in a file of their own.
//!
//! Such comments do not nest: a comment that is put round another ends where that one does. So lines that have a comment in them
//! are left as they are, and in a comment the shortcut takes that comment away.

use std::ops::Range;

use aimer::input::input::{TextEditingController, TextSnapshot};
use refractor_base::language::{BlockMarks, Language};

use crate::auto_indent::{AutoIndent, Shifted};
use crate::line_comment::LineComment;
use crate::syntax::{HtmlPlace, SyntaxHighlighter};

/// The rules of commenting with a mark before and a mark after.
pub struct BlockComment;

impl BlockComment {
    /// How far from the caret the marks of the comment it is in are looked for.
    const REACH: usize = 64 * 1024;

    /// Whether the shortcut does something in `language`.
    pub fn has_comment(language: Language) -> bool {
        language.line_comment().is_some() || language.block_comment().is_some()
    }

    /// Does what the shortcut does in the text of `controller`, which is in `language` and has the parse `syntax`, as one edit
    /// that one undo takes back. Whether anything was changed.
    pub fn apply_in(
        controller: &TextEditingController,
        language: Language,
        syntax: Option<&SyntaxHighlighter>,
    ) -> bool {
        let selection = controller.value().selection();
        let (text, range) = (controller.snapshot(), selection.range());
        let language = match (language, syntax) {
            (Language::Html, Some(syntax)) => {
                let Some(lines) = Self::region(&text, &range) else {
                    return false;
                };
                match syntax.html_place(&text, lines.start..lines.start + 1) {
                    HtmlPlace::Script => Language::Javascript,
                    HtmlPlace::Style => Language::Css,
                    HtmlPlace::Markup | HtmlPlace::Comment => Language::Html,
                }
            }
            _ => language,
        };
        if let Some(marker) = language.line_comment() {
            return LineComment::apply(controller, marker);
        }
        language
            .block_comment()
            .and_then(|marks| Self::toggle(&text, selection.anchor(), selection.focus(), marks))
            .is_some_and(|toggled| toggled.apply(controller))
    }

    /// What the shortcut does with the selection `anchor` to `focus` in `text`: the lines that it touches are made one comment, or
    /// the comment that they are or are in is taken away. `None` where no line has text, or where there is a comment among them.
    pub fn toggle(
        text: &TextSnapshot,
        anchor: usize,
        focus: usize,
        marks: BlockMarks,
    ) -> Option<Shifted> {
        let region = Self::region(text, &(anchor.min(focus)..anchor.max(focus)))?;
        if let Some(comment) = Self::around(text, &region, marks) {
            return Some(Self::taken_away(text, anchor, focus, comment, marks));
        }
        let inside = text.slice(region.clone());
        if inside.contains(marks.open) || inside.contains(marks.close) {
            return None;
        }
        let (open, close) = (format!("{} ", marks.open), format!(" {}", marks.close));
        // A caret goes on after the mark that is put in at it, and before the one after the text, so that what is typed is
        // in the comment.
        let caret = anchor == focus;
        let moved = |at: usize| {
            let after_open = at > region.start || (caret && at == region.start);
            at + if after_open { open.len() } else { 0 }
                + if at > region.end { close.len() } else { 0 }
        };
        Some(Shifted {
            anchor: moved(anchor),
            focus: moved(focus),
            edits: vec![
                (region.start..region.start, open.clone()),
                (region.end..region.end, close.clone()),
            ],
        })
    }

    /// The lines that `selection` touches, from the first that is not a blank to the last. `None` where all are blanks.
    fn region(text: &TextSnapshot, selection: &Range<usize>) -> Option<Range<usize>> {
        let lines = AutoIndent::touched_lines(text, selection.start, selection.end);
        let (first, last) = (lines.first()?.start, lines.last()?.end);
        let blank = |at: usize| {
            text.byte_at(at)
                .is_none_or(|byte| byte.is_ascii_whitespace())
        };
        let start = (first..last).find(|&at| !blank(at))?;
        let end = (start..last).rev().find(|&at| !blank(at))? + 1;
        Some(start..end)
    }

    /// The comment, with its marks, that has all of `region` in it, or that `region` is.
    fn around(
        text: &TextSnapshot,
        region: &Range<usize>,
        marks: BlockMarks,
    ) -> Option<Range<usize>> {
        let on_character = |mut at: usize| {
            while !text.is_char_boundary(at) {
                at += 1;
            }
            at
        };
        // A mark that the region begins with is the start of its comment.
        let head_end = on_character((region.start + marks.open.len()).min(region.end));
        let head_start = on_character(region.start.saturating_sub(Self::REACH));
        let head = text.slice(head_start..head_end);
        let open = head.rfind(marks.open)?;
        let after_open = open + marks.open.len();
        // One that is closed before the region is another comment.
        if head[after_open..].contains(marks.close) {
            return None;
        }
        let from = head_start + after_open;
        let tail = text.slice(from..on_character((region.end + Self::REACH).min(text.len())));
        let end = from + tail.find(marks.close)? + marks.close.len();
        (end >= region.end).then_some(head_start + open..end)
    }

    /// Takes the marks of `comment` away, and the blank that is inside each.
    fn taken_away(
        text: &TextSnapshot,
        anchor: usize,
        focus: usize,
        comment: Range<usize>,
        marks: BlockMarks,
    ) -> Shifted {
        let mut inner = comment.start + marks.open.len()..comment.end - marks.close.len();
        let blank = |at: usize| text.byte_at(at) == Some(b' ');
        if !inner.is_empty() && blank(inner.start) {
            inner.start += 1;
        }
        if !inner.is_empty() && blank(inner.end - 1) {
            inner.end -= 1;
        }
        let edits = vec![
            (comment.start..inner.start, String::new()),
            (inner.end..comment.end, String::new()),
        ];
        Shifted {
            anchor: AutoIndent::moved(anchor, &edits, false),
            focus: AutoIndent::moved(focus, &edits, false),
            edits,
        }
    }
}

#[cfg(test)]
#[path = "tests/block_comment.rs"]
mod tests;
