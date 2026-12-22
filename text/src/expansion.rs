//! The macros of a document that are shown expanded: which, what is drawn in place of their lines, and what cannot be
//! edited while they are. The text itself is never changed.

mod replace;

pub use replace::replacement;

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use aimer::input::input::TextSnapshot;

use refractor_docs::doc_comments::line_bytes;

use crate::syntax::{MacroKind, MacroSite, SyntaxHighlighter};

/// What is drawn in place of the lines of one macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedBlock {
    /// The byte where the macro starts, which tells it from every other.
    pub anchor: usize,
    /// The bytes of the whole lines that are not drawn, without the last line break.
    pub lines: Range<usize>,
    /// The comment drawn above the code, which says what was expanded: `// Macro expansion of vec![..]`.
    pub title: String,
    /// The expansion, with what shared its lines kept round it, and no indent of its own.
    pub code: String,
    /// The bytes of indent of the first line, which the block is drawn after.
    pub indent: usize,
    /// Whether the code may be written in place of the lines: see [`replacement`].
    pub replaceable: bool,
}

/// The macros of one document that are shown expanded.
#[derive(Default)]
pub struct Expansions {
    kept: RefCell<Kept>,
}

#[derive(Default)]
struct Kept {
    /// The text that the places are bytes of.
    text: Option<TextSnapshot>,
    /// Where each open macro starts, and what it expands to.
    open: Vec<(usize, Rc<str>)>,
    /// What [`Expansions::sites`] found of `open` in `text`, kept as the margin asks for every line it draws.
    found: Option<Sites>,
}

/// The macros that are shown, as the text has them, each with what it expands to.
type Sites = Rc<[(MacroSite, Rc<str>)]>;

impl Expansions {
    /// Shows the macro that starts at the byte `anchor` of `text` as `parts`, which are what each macro used there
    /// expands to. One that is shown on some of the same lines is shown as written again. Does nothing where no macro
    /// starts there.
    pub fn show(
        &self,
        text: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        anchor: usize,
        parts: &[String],
    ) {
        let Some(lines) = site_at(text, syntax, anchor).map(|site| lines_of(text, &site)) else {
            return;
        };
        let code: Vec<&str> = parts
            .iter()
            .map(|part| part.trim_end())
            .collect();
        let mut kept = self.kept.borrow_mut();
        kept.move_to(text);
        kept.open.retain(|(other, _)| {
            site_at(text, syntax, *other).is_some_and(|site| {
                let held = lines_of(text, &site);
                *other != anchor && (held.end < lines.start || held.start > lines.end)
            })
        });
        kept.open.push((anchor, code.join("\n").into()));
        kept.open.sort_by_key(|(anchor, _)| *anchor);
        kept.found = None;
    }

    /// Shows the macro that starts at `anchor` as written. Says whether it was expanded.
    pub fn hide(&self, text: &TextSnapshot, anchor: usize) -> bool {
        let mut kept = self.kept.borrow_mut();
        kept.move_to(text);
        let before = kept.open.len();
        kept.open.retain(|(other, _)| *other != anchor);
        kept.found = None;
        kept.open.len() != before
    }

    /// Whether none is expanded.
    pub fn is_empty(&self) -> bool {
        self.kept.borrow().open.is_empty()
    }

    /// Where the expanded macros start in `text`.
    pub fn anchors(&self, text: &TextSnapshot) -> Vec<usize> {
        let mut kept = self.kept.borrow_mut();
        kept.move_to(text);
        kept.open
            .iter()
            .map(|(anchor, _)| *anchor)
            .collect()
    }

    /// What is drawn for the expanded macros of `text`, in the order of the text, with no line in two of them. One whose
    /// start has been edited is forgotten; one whose macro the text does not parse to for now is not drawn.
    pub fn blocks(&self, text: &TextSnapshot, syntax: &SyntaxHighlighter) -> Vec<ExpandedBlock> {
        self.sites(text, syntax)
            .iter()
            .map(|(site, code)| block(text, site, code))
            .collect()
    }

    /// The byte where the macro starts that is shown expanded from line `line` of `text`, if one is. Its cost is that
    /// of the macros that are open, and nothing is written out.
    pub fn starting_on(
        &self,
        text: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        line: usize,
    ) -> Option<usize> {
        // The margin asks this of every line it draws: nothing is done where nothing is expanded.
        if self.is_empty() {
            return None;
        }
        self.sites(text, syntax)
            .iter()
            .find(|(site, _)| text.byte_to_line(site.replaces.start) == line)
            .map(|(site, _)| site.head.start)
    }

    /// Whether an edit that removes the bytes `removed` of `text` (or inserts at `removed.start`, when the range is
    /// empty) would change lines that are not drawn. That is one that lands on them, and one that takes the line break
    /// at their edge so that the code beside them joins them.
    pub fn protects(
        &self,
        text: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        removed: Range<usize>,
    ) -> bool {
        self.sites(text, syntax)
            .iter()
            .any(|(site, _)| {
                let lines = lines_of(text, site);
                if removed.start > lines.end || removed.end < lines.start {
                    return false;
                }
                // Whole lines before the block can go, with the line break that ends them.
                let whole_lines_before = !removed.is_empty()
                    && removed.end == lines.start
                    && text.line_to_byte(text.byte_to_line(removed.start)) == removed.start;
                !whole_lines_before
            })
    }

    /// Whether Backspace (`backwards`) or Delete with the selection `selection` would change lines that are not drawn.
    /// With no selection they take the character beside the caret, which is a whole line break next to one.
    pub fn refuses_deletion(
        &self,
        text: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        selection: Range<usize>,
        backwards: bool,
    ) -> bool {
        if !selection.is_empty() {
            return self.protects(text, syntax, selection);
        }
        let caret = selection.start;
        let removed = if backwards {
            let Some(before) = caret.checked_sub(1) else {
                return false;
            };
            let crlf = text.byte_at(before) == Some(b'\n')
                && before >= 1
                && text.byte_at(before - 1) == Some(b'\r');
            before - usize::from(crlf)..caret
        } else {
            if caret >= text.len() {
                return false;
            }
            let crlf = text.byte_at(caret) == Some(b'\r') && text.byte_at(caret + 1) == Some(b'\n');
            caret..caret + 1 + usize::from(crlf)
        };
        self.protects(text, syntax, removed)
    }

    /// The open macros as `text` has them, with what each expands to, leaving out one that is on a line of another.
    fn sites(&self, text: &TextSnapshot, syntax: &SyntaxHighlighter) -> Sites {
        let mut kept = self.kept.borrow_mut();
        if kept.open.is_empty() {
            return Rc::default();
        }
        kept.move_to(text);
        if let Some(found) = &kept.found {
            return Rc::clone(found);
        }
        let mut found: Vec<(MacroSite, Rc<str>)> = Vec::with_capacity(kept.open.len());
        for (anchor, code) in &kept.open {
            let Some(site) = site_at(text, syntax, *anchor) else {
                continue;
            };
            let apart = found
                .last()
                .is_none_or(|(before, _)| lines_of(text, before).end < lines_of(text, &site).start);
            if apart {
                found.push((site, Rc::clone(code)));
            }
        }
        let found: Sites = found.into();
        kept.found = Some(Rc::clone(&found));
        found
    }
}

impl Kept {
    /// Moves the places over the edits that make `text` of the text they are of. One whose start was edited is gone.
    fn move_to(&mut self, text: &TextSnapshot) {
        if let Some(before) = &self.text {
            if before.ptr_eq(text) {
                return;
            }
            if let Some((old, new)) = before.diff(text) {
                self.open.retain_mut(|(anchor, _)| {
                    if *anchor >= old.end {
                        // A byte is never taken from before the start of the edit.
                        *anchor = *anchor + new.len() - old.len();
                        true
                    } else {
                        *anchor < old.start
                    }
                });
            }
        }
        self.text = Some(text.clone());
        self.found = None;
    }
}

/// The macro that starts at `anchor`, and is not one that only holds that byte.
fn site_at(text: &TextSnapshot, syntax: &SyntaxHighlighter, anchor: usize) -> Option<MacroSite> {
    syntax
        .macro_at(text, anchor)
        .filter(|site| site.head.start == anchor)
}

/// The bytes of the whole lines that `site` replaces, without the last line break.
fn lines_of(text: &TextSnapshot, site: &MacroSite) -> Range<usize> {
    let first = text.byte_to_line(site.replaces.start);
    let last = text.byte_to_line(
        site.replaces
            .end
            .saturating_sub(1)
            .max(site.replaces.start),
    );
    line_bytes(text, first).start..line_bytes(text, last).end
}

/// What is drawn for `site` expanded to `expansion`.
fn block(text: &TextSnapshot, site: &MacroSite, expansion: &str) -> ExpandedBlock {
    let lines = lines_of(text, site);
    let before = text.slice(lines.start..site.replaces.start);
    let indent = before.len() - before.trim_start_matches([' ', '\t']).len();
    let after = text.slice(site.replaces.end.min(lines.end)..lines.end);
    let mut code = format!("{}{expansion}", &before[indent..]);
    // A derive is added to the item, which is not to be glued to what the derive gives.
    if site.kind == MacroKind::Derive && !after.trim().is_empty() {
        code.push('\n');
        code.push_str(after.trim_start());
    } else {
        code.push_str(&after);
    }
    ExpandedBlock {
        anchor: site.head.start,
        title: format!("// Macro expansion of {}", written(text, site)),
        code,
        indent,
        lines,
        replaceable: site.kind != MacroKind::Derive,
    }
}

/// The macro of `site` as it is spoken of, with what it was given left out: `vec![..]`, `#[tokio::main(..)]`.
fn written(text: &TextSnapshot, site: &MacroSite) -> String {
    let name = &site.name;
    match site.kind {
        // An invocation ends with the bracket that closes what it is given.
        MacroKind::Call => match text.byte_at(site.head.end.saturating_sub(1)) {
            Some(b']') => format!("{name}[..]"),
            Some(b'}') => format!("{name}{{..}}"),
            _ => format!("{name}(..)"),
        },
        MacroKind::Attribute => match text.byte_at(site.head.end.saturating_sub(2)) {
            Some(b')') => format!("#[{name}(..)]"),
            _ => format!("#[{name}]"),
        },
        MacroKind::Derive => format!("#[{name}]"),
    }
}

#[cfg(test)]
#[path = "tests/expansion.rs"]
mod tests;
