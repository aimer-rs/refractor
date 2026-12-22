//! What the server knows of each name of a file, as bytes of the text: which kind of name it is, and what is said of it.
//!
//! The tokens of the whole file are asked for, and they are given with the legend that says what their numbers stand for and the text
//! that they are of, since the text goes on changing while the server works them out and what shows them has to move them over what
//! was typed.

use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use aimer::input::input::TextSnapshot;

use super::client::Lsp;
use super::position::Encoding;
use super::protocol::{self, Legend};

/// A name, where it is and what the server calls it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    /// The bytes of the name, in the text that the tokens were asked for.
    pub range: Range<usize>,
    /// Which kind of the legend it is.
    pub kind: u32,
    /// Which modifiers of the legend it has, as bits.
    pub modifiers: u32,
}

/// The tokens of a file.
#[derive(Clone)]
pub struct SemanticTokens {
    /// In the order of the text, and none of them is empty.
    pub tokens: Vec<SemanticToken>,
    /// What the numbers of the tokens are called.
    pub legend: Rc<Legend>,
    /// The text they are of.
    pub text: TextSnapshot,
}

impl Lsp {
    /// Asks the server for the tokens of the open file `path` and calls `done` with them when it has said, or with none when it could
    /// not be asked, has no tokens to give, or could not say. `done` is not called from inside this unless it is with none, and not at
    /// all if the request is [cancelled](Self::cancel). The number that is returned is the request's.
    pub fn semantic_tokens(
        &self,
        path: &Path,
        done: impl FnOnce(Option<SemanticTokens>) + 'static,
    ) -> Option<i64> {
        let wanted = self.snapshot(path).zip(self.legend_for(path));
        let Some((text, legend)) = wanted else {
            done(None);
            return None;
        };
        let lsp = self.clone();
        let owned_path = path.to_path_buf();
        self.ask_for(
            path,
            protocol::SEMANTIC_TOKENS_FULL,
            protocol::semantic_params(path),
            move |reply| {
                done(reply.map(|reply| {
                    let encoding = lsp.encoding_for(&owned_path);
                    let raw = protocol::parse_tokens(&reply);
                    let tokens = decode_tokens(&text, encoding, raw);
                    SemanticTokens {
                        tokens,
                        legend,
                        text,
                    }
                }));
            },
        )
    }

    /// Adds what is called when the server says that its tokens are not as they were, and are to be asked for again: which is when it
    /// has found out what the names it did not know are. It says whether what it is for is still there, and is forgotten when it is not.
    pub fn on_semantic_refresh(&self, hook: Rc<dyn Fn() -> bool>) {
        self.add_semantic_refresh(hook);
    }
}

/// Converts raw LSP semantic tokens into byte-offset [`SemanticToken`]s in a single pass,
/// caching the active line's byte range and UTF-16 column cursor across consecutive tokens
/// on the same line instead of walking the rope twice per token.
fn decode_tokens(
    text: &TextSnapshot,
    encoding: Encoding,
    raw: Vec<protocol::RawToken>,
) -> Vec<SemanticToken> {
    let line_count = text.line_count();
    let mut tokens = Vec::with_capacity(raw.len());
    let mut cached_line: Option<usize> = None;
    let mut line_range: Range<usize> = 0..0;
    let mut line_str: Cow<'_, str> = Cow::Borrowed("");
    let mut is_ascii = true;
    let mut utf16_units = 0usize;
    let mut utf16_byte = 0usize;

    for token in raw {
        let line = token.line as usize;
        if line >= line_count {
            continue;
        }
        if cached_line != Some(line) {
            let range = text.line_range(line);
            let mut end = range.end;
            if end > range.start && text.byte_at(end - 1) == Some(b'\n') {
                end -= 1;
                if end > range.start && text.byte_at(end - 1) == Some(b'\r') {
                    end -= 1;
                }
            }
            line_range = range.start..end;
            if matches!(encoding, Encoding::Utf16) {
                line_str = text.slice(line_range.clone());
                is_ascii = line_str.is_ascii();
                utf16_units = 0;
                utf16_byte = 0;
            }
            cached_line = Some(line);
        }

        let start_col = token.start as usize;
        let end_col = token.start.saturating_add(token.length) as usize;
        let (start, end) = match encoding {
            Encoding::Utf8 => {
                let resolve = |col: usize| {
                    let mut at = line_range
                        .start
                        .saturating_add(col)
                        .min(line_range.end);
                    while at > line_range.start && !text.is_char_boundary(at) {
                        at -= 1;
                    }
                    at
                };
                (resolve(start_col), resolve(end_col))
            }
            Encoding::Utf16 if is_ascii => (
                line_range.start + start_col.min(line_str.len()),
                line_range.start + end_col.min(line_str.len()),
            ),
            Encoding::Utf16 => {
                let advance = |target: usize, units: &mut usize, byte: &mut usize| -> usize {
                    if target < *units {
                        *units = 0;
                        *byte = 0;
                    }
                    let tail = &line_str[*byte..];
                    for (offset, ch) in tail.char_indices() {
                        if *units >= target {
                            *byte += offset;
                            return line_range.start + *byte;
                        }
                        let ch_units = ch.len_utf16();
                        if *units + ch_units > target {
                            *byte += offset;
                            return line_range.start + *byte;
                        }
                        *units += ch_units;
                    }
                    *byte = line_str.len();
                    line_range.end
                };
                let s = advance(start_col, &mut utf16_units, &mut utf16_byte);
                let e = advance(end_col, &mut utf16_units, &mut utf16_byte);
                (s, e)
            }
        };

        if end > start {
            tokens.push(SemanticToken {
                range: start..end,
                kind: token.kind,
                modifiers: token.modifiers,
            });
        }
    }

    tokens
}

#[cfg(test)]
#[path = "tests/semantic.rs"]
mod tests;
