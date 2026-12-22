//! Where a name of an expansion is defined. The code of a block is in no file, so the server cannot be asked at it: a
//! name that the macro is written with is asked about where it is written, and any other is looked for by its name.

use std::ops::Range;
use std::path::Path;

use aimer::input::input::TextSnapshot;
use refractor_lsp::Symbol;
use refractor_text::syntax::SyntaxHighlighter;

/// A name of an expansion, as it is looked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wanted {
    pub name: String,
    /// The part of the path before it, such as `Box` of `alloc::boxed::Box::new`.
    pub qualifier: Option<String>,
}

/// Which of the definitions found by name is the one.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Pick<'a> {
    One(&'a Symbol),
    Several,
    None,
}

impl Wanted {
    /// Words that stand before a name and say nothing of what has it.
    const NOWHERE: [&'static str; 4] = ["crate", "self", "super", "Self"];
    /// The crates of the standard library, which give what each other have.
    const STANDARD: [&'static str; 3] = ["std", "core", "alloc"];

    /// The name at the bytes `name` of `text`. Only the line it is on is read.
    pub fn at(text: &TextSnapshot, name: Range<usize>) -> Self {
        let line = text.line_to_byte(text.byte_to_line(name.start));
        Self {
            name: text.slice(name.clone()).to_string(),
            qualifier: qualifier(&text.slice(line..name.start)),
        }
    }

    /// The byte of `file` where the name is written within `within`, with the same path before it. A name in a string
    /// or a comment is not written there.
    pub fn written_in(
        &self,
        file: &TextSnapshot,
        syntax: &SyntaxHighlighter,
        within: Range<usize>,
    ) -> Option<usize> {
        let written = file.slice(within.clone());
        written
            .match_indices(self.name.as_str())
            .map(|(at, _)| within.start + at..within.start + at + self.name.len())
            .find(|name| {
                syntax.link_at(file, name.start).as_ref() == Some(name)
                    && Self::at(file, name.clone()).qualifier == self.qualifier
            })
            .map(|name| name.start)
    }

    /// The definition among `symbols` that the name is, where only one fits. A name with a path before it is only one
    /// that the path fits: what has it, or else where its file is.
    pub fn pick<'a>(&self, symbols: &'a [Symbol]) -> Pick<'a> {
        let mut found: Vec<&Symbol> = Vec::new();
        for symbol in symbols
            .iter()
            .filter(|symbol| symbol.name == self.name)
        {
            // Two servers of one project say the same.
            if !found
                .iter()
                .any(|other| other.place == symbol.place)
            {
                found.push(symbol);
            }
        }
        if let Some(qualifier) = &self.qualifier {
            let has = |symbol: &&Symbol| {
                symbol
                    .container
                    .as_deref()
                    .is_some_and(|container| last_of(container) == qualifier)
            };
            if found.iter().any(has) {
                found.retain(has);
            } else {
                found.retain(|symbol| Self::is_under(&symbol.place.path, qualifier));
            }
        }
        match found[..] {
            [] => Pick::None,
            [one] => Pick::One(one),
            _ => Pick::Several,
        }
    }

    /// Whether the file at `path` is of the module or the crate `qualifier`.
    fn is_under(path: &Path, qualifier: &str) -> bool {
        let standard = Self::STANDARD.contains(&qualifier);
        // A crate that was downloaded is in a folder with its version, and may be spelled with a dash.
        let dashed = qualifier.replace('_', "-");
        path.components()
            .filter_map(|part| part.as_os_str().to_str())
            .any(|part| {
                let part = part.strip_suffix(".rs").unwrap_or(part);
                let versioned = |name: &str| {
                    part.strip_prefix(name)
                        .and_then(|rest| rest.strip_prefix('-'))
                        .is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
                };
                part == qualifier
                    || versioned(qualifier)
                    || versioned(&dashed)
                    || (standard && Self::STANDARD.contains(&part))
            })
    }
}

/// What a card says of a definition that was found by name: what it is, what has it, and its file.
pub(super) fn describe(symbol: &Symbol) -> String {
    let path: Vec<_> = symbol
        .place
        .path
        .iter()
        .map(|part| part.to_string_lossy())
        .collect();
    // The end of the path says which crate and module it is; the start says where the machine keeps them.
    let path = path[path.len().saturating_sub(4)..].join("/");
    let name = match &symbol.container {
        Some(container) => format!("{container}::{}", symbol.name),
        None => symbol.name.clone(),
    };
    format!("```rust\n{name}\n```\n\n{:?} in `{path}`", symbol.kind)
}

/// The part of the path that ends `before`, which is what a line has before a name.
fn qualifier(before: &str) -> Option<String> {
    let mut before = before.strip_suffix("::")?;
    if before.ends_with('>') {
        before = &before[..opening_angle(before)?];
        before = before.strip_suffix("::").unwrap_or(before);
    }
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_' || !c.is_ascii())
        .last()?
        .0;
    let word = &before[start..];
    (!Wanted::NOWHERE.contains(&word)).then(|| word.to_owned())
}

/// The byte of the `<` that the `>` at the end of `text` closes.
fn opening_angle(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut open = 0usize;
    for (at, byte) in bytes.iter().enumerate().rev() {
        match byte {
            // The `>` of a return arrow closes nothing.
            b'>' if at == 0 || bytes[at - 1] != b'-' => open += 1,
            b'<' => {
                open = open.checked_sub(1)?;
                if open == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The last part of what a symbol is in, without its generics: `Box` of `alloc::boxed::Box<T>`.
fn last_of(container: &str) -> &str {
    let container = container
        .split_once('<')
        .map_or(container, |(name, _)| name);
    container
        .rsplit("::")
        .next()
        .unwrap_or(container)
}

#[cfg(test)]
#[path = "../tests/macro_definition.rs"]
mod tests;
