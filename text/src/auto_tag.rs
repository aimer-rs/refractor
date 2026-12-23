//! Closing the tags of HTML as they are typed: the `>` that ends `<div>` puts `</div>` after the caret, and Return between the
//! two puts the closing tag on a line of its own. Return after a start tag goes on a level deeper, and a closing tag that is typed on
//! a line of its own goes back to where the tag it closes is.
//!
//! Like [`AutoPair`], the rules read only what is near the caret, and what is done is one edit, which one undo takes back. Where
//! they cannot tell what is meant, the character is typed as it is.

use std::ops::Range;

use aimer::input::input::{TextEditingController, TextSnapshot};

use crate::auto_indent::AutoIndent;
use crate::auto_pair::AutoPair;
use crate::syntax::{HtmlPlace, SyntaxHighlighter};

/// The rules of closing tags.
pub struct AutoTag;

impl AutoTag {
    /// How many bytes before the caret are read for the start of the tag: a tag may be of several lines.
    const LOOKBEHIND: usize = 4096;
    /// The elements that have nothing in them, and no closing tag.
    const VOID: [&'static str; 14] = [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];
    /// The elements whose text is not markup: a `<` in it begins nothing.
    const RAW: [&'static str; 4] = ["script", "style", "textarea", "title"];

    /// Whether the element `name` has nothing in it, and no closing tag.
    pub(crate) fn is_void(name: &str) -> bool {
        Self::is_one_of(&Self::VOID, name)
    }

    /// Whether `typed` is a mark of a tag, for these rules and not for those of [`AutoPair`], to which it is the bracket of
    /// a generic.
    pub fn owns(typed: &str) -> bool {
        matches!(typed, "<" | ">" | "/")
    }

    /// The name of the start tag that a `>` at `at` ends, and the byte it begins at. `None` where it ends none: in the value of an attribute, in a comment or
    /// a script, after a `/` that says that the tag has nothing in it, or where the tag began too far back to be read.
    fn opened(text: &TextSnapshot, at: usize) -> Option<(String, usize)> {
        let mut from = at.saturating_sub(Self::LOOKBEHIND);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        let read = text.slice(from..at);
        let mut rest: &str = &read;
        loop {
            rest = &rest[rest.find('<')?..];
            if let Some(comment) = rest.strip_prefix("<!--") {
                rest = &comment[comment.find("-->")? + "-->".len()..];
                continue;
            }
            let start = from + read.len() - rest.len();
            rest = &rest[1..];
            if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue;
            }
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/' | '<'))
                .unwrap_or(rest.len());
            let (name, attributes) = rest.split_at(end);
            let Some(end) = Self::end_of_tag(attributes)? else {
                let is_name = name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'));
                return (is_name && !attributes.ends_with('/')).then(|| (name.to_owned(), start));
            };
            rest = &attributes[end..];
            if rest.starts_with('>') && Self::is_one_of(&Self::RAW, name) {
                rest = &rest[Self::closing(rest, name)?..];
            }
        }
    }

    /// Where the tag whose attributes are at the start of `attributes` ends: at its `>`, or at a `<`, which begins another. Within,
    /// `None` where it does not end; and `None` where the text ends in the value of an attribute.
    fn end_of_tag(attributes: &str) -> Option<Option<usize>> {
        let mut quote = None;
        // The last character that is not a blank: a quote begins a value only after a `=`.
        let mut last = ' ';
        for (at, c) in attributes.char_indices() {
            match quote {
                Some(open) if c == open => quote = None,
                Some(_) => {}
                None if matches!(c, '"' | '\'') && last == '=' => quote = Some(c),
                None if matches!(c, '<' | '>') => return Some(Some(at)),
                None => {}
            }
            if !c.is_whitespace() {
                last = c;
            }
        }
        quote.is_none().then_some(None)
    }

    /// Where the closing tag of the element `name` begins in `text`.
    fn closing(text: &str, name: &str) -> Option<usize> {
        text.match_indices("</")
            .map(|(at, _)| at)
            .find(|&at| {
                text.as_bytes()
                    .get(at + 2..at + 2 + name.len())
                    .is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes()))
            })
    }

    fn is_one_of(names: &[&str], name: &str) -> bool {
        names.iter().any(|known| known.eq_ignore_ascii_case(name))
    }

    /// Whether the closing tag of `name` is at `at`.
    fn is_closed_at(text: &TextSnapshot, at: usize, name: &str) -> bool {
        let closing = format!("</{name}");
        closing.bytes().enumerate().all(|(offset, byte)| {
            text.byte_at(at + offset)
                .is_some_and(|found| found.eq_ignore_ascii_case(&byte))
        }) && !text
            .byte_at(at + closing.len())
            .is_some_and(|next| next.is_ascii_alphanumeric() || next == b'-')
    }

    /// The closing tag that a `>` typed at `at` puts after itself, if it does: where what follows is not a word, which the tag
    /// was put before to hold, nor the closing tag itself.
    fn closed_by(text: &TextSnapshot, at: usize) -> Option<String> {
        let room = AutoPair::char_after(text, at).is_none_or(|c| c.is_whitespace() || c == '<');
        if !room && at < text.len() {
            return None;
        }
        let (name, _) = Self::opened(text, at)?;
        (!Self::is_void(&name) && !Self::is_closed_at(text, at, &name))
            .then(|| format!("</{name}>"))
    }

    /// Does what typing `typed` does in the page of `controller`, whose parse is `syntax`, as one edit. Whether it did: `false`
    /// leaves the character to be typed by the field.
    pub fn apply_typed(
        controller: &TextEditingController,
        syntax: &SyntaxHighlighter,
        typed: &str,
    ) -> bool {
        let selection = controller.value().selection().range();
        if !matches!(typed, ">" | "/") || !selection.is_empty() {
            return false;
        }
        let (text, at) = (controller.snapshot(), selection.start);
        if let Some((blanks, indent)) = Self::closing_indent(&text, syntax, at, typed) {
            return controller.replace_ranges(&[(blanks, indent.as_str()), (at..at, typed)], 1);
        }
        if typed != ">" {
            return false;
        }
        let Some(closing) = Self::closed_by(&text, at) else {
            return false;
        };
        // What is near the caret does not tell a long script or comment from markup, and `a<b` in one is not a tag.
        if syntax.html_place(&text, at.saturating_sub(1)..at) != HtmlPlace::Markup {
            return false;
        }
        controller.replace_ranges(&[(at..at, ">"), (at..at, closing.as_str())], 0)
    }

    /// The blanks at the start of the line that `typed`, at `at`, makes a closing tag of, and those that put it as deep as the tag
    /// it closes. `None` where there is something else on the line, where it closes nothing, or where it is as deep already.
    fn closing_indent(
        text: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        at: usize,
        typed: &str,
    ) -> Option<(Range<usize>, String)> {
        /// Longer than any name of an element.
        const LONGEST: usize = 128;
        let line = text.line_range(text.byte_to_line(at)).start;
        let blanks = AutoIndent::indent_of(text, line, at)?;
        let tag = line + blanks.len();
        if blanks.is_empty() || at - tag > LONGEST {
            return None;
        }
        let written = text.slice(tag..at);
        let name = match typed {
            "/" => (&*written == "<").then_some(None)?,
            _ => Some(
                written
                    .strip_prefix("</")
                    .map(str::trim_end)
                    .filter(|name| !name.is_empty())?,
            ),
        };
        if syntax.html_place(text, tag..tag + 1) == HtmlPlace::Comment {
            return None;
        }
        let opened = syntax.open_tag_before(text, tag, name)?;
        let line_of_it = text.line_range(text.byte_to_line(opened)).start;
        let indent = AutoIndent::indent_of(text, line_of_it, opened)?;
        (indent != blanks).then_some((line..tag, indent))
    }

    /// Does what Return does after a start tag in the page of `controller`, whose parse is `syntax`, as one edit: the caret goes on a
    /// line that is a level of `spaces` deeper than the one the tag begins on, and where the closing tag is right after the caret, that
    /// goes on a line of its own after it. Whether it did: `false` leaves the key to the field.
    pub fn apply_return(
        controller: &TextEditingController,
        syntax: &SyntaxHighlighter,
        spaces: usize,
    ) -> bool {
        let selection = controller.value().selection().range();
        let (text, at) = (controller.snapshot(), selection.start);
        if !selection.is_empty() || AutoPair::char_before(&text, at) != Some('>') {
            return false;
        }
        let Some((name, start)) = Self::opened(&text, at - 1).filter(|(name, _)| !Self::is_void(name))
        else {
            return false;
        };
        let closed = Self::is_closed_at(&text, at, &name);
        // The closing tag of another is not in this one.
        if !closed && text.byte_at(at) == Some(b'<') && text.byte_at(at + 1) == Some(b'/') {
            return false;
        }
        if syntax.html_place(&text, at - 1..at) != HtmlPlace::Markup {
            return false;
        }
        let line = text.line_range(text.byte_to_line(start)).start;
        let Some(indent) = AutoIndent::indent_of(&text, line, start) else {
            return false;
        };
        let level = AutoIndent::level(&indent, spaces);
        let (inner, outer) = (format!("\n{indent}{level}"), format!("\n{indent}"));
        if closed {
            controller.replace_ranges(&[(at..at, inner.as_str()), (at..at, outer.as_str())], 0)
        } else {
            controller.replace_range(at..at, &inner)
        }
    }
}

#[cfg(test)]
#[path = "tests/auto_tag.rs"]
mod tests;
