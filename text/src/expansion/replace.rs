//! Writing what a macro expands to into the text, in place of its lines.

use std::ops::Range;

use aimer::input::input::TextSnapshot;

use super::{block, lines_of, site_at};
use crate::syntax::{MacroKind, SyntaxHighlighter};

/// The edit that writes the macro that starts at the byte `anchor` of `text` out as `parts`: the bytes of its whole
/// lines, and what is put there. The lines are indented as the macro was, and end as the lines of the file do.
///
/// None where no macro starts there, and for a derive: what the server gives for one is not all that it stands for, as
/// the standard derives are missing from it and the item's helper attributes would be left with no derive to read them.
pub fn replacement(
    text: &TextSnapshot,
    syntax: &SyntaxHighlighter,
    anchor: usize,
    parts: &[String],
) -> Option<(Range<usize>, String)> {
    let site = site_at(text, syntax, anchor).filter(|site| site.kind != MacroKind::Derive)?;
    let parts: Vec<&str> = parts
        .iter()
        .map(|part| part.trim_end())
        .collect();
    let written = block(text, &site, &parts.join("\n"));
    let lines = lines_of(text, &site);
    let indent = text.slice(lines.start..lines.start + written.indent);
    // The break that ends the first line of the file says what a break is here.
    let crlf = text.len() > 0 && {
        let second = text.line_to_byte(1);
        second >= 2
            && text.byte_at(second - 2) == Some(b'\r')
            && text.byte_at(second - 1) == Some(b'\n')
    };
    let mut with = String::with_capacity(written.code.len());
    for (number, (line, in_string)) in written
        .code
        .split('\n')
        .zip(starting_in_a_string(&written.code))
        .enumerate()
    {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if number > 0 {
            with.push_str(if crlf { "\r\n" } else { "\n" });
        }
        if !in_string && !line.is_empty() {
            with.push_str(&indent);
        }
        with.push_str(line);
    }
    Some((lines, with))
}

/// For each line of the Rust `code`, whether it starts inside a string, where what is put before it would be part of
/// the string and change what the program says.
fn starting_in_a_string(code: &str) -> Vec<bool> {
    #[derive(Clone, Copy)]
    enum Inside {
        Code,
        String,
        /// A raw string, which ends with a quote and this many `#`.
        Raw(usize),
        LineComment,
        BlockComment(usize),
    }
    let bytes = code.as_bytes();
    let is_word = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric() || !byte.is_ascii();
    let (mut inside, mut at, mut starts) = (Inside::Code, 0, vec![false]);
    while at < bytes.len() {
        let (byte, next) = (bytes[at], bytes.get(at + 1).copied());
        let mut taken = 1;
        if byte == b'\n' {
            if matches!(inside, Inside::LineComment) {
                inside = Inside::Code;
            }
            starts.push(matches!(inside, Inside::String | Inside::Raw(_)));
        }
        match inside {
            Inside::Code => match byte {
                b'"' => inside = Inside::String,
                // `r"..."`, `br"..."` and `cr"..."`, and not a name that ends in an `r`.
                b'r' if at == 0
                    || !is_word(bytes[at - 1])
                    || (matches!(bytes[at - 1], b'b' | b'c')
                        && (at == 1 || !is_word(bytes[at - 2]))) =>
                {
                    let hashes = bytes[at + 1..]
                        .iter()
                        .take_while(|byte| **byte == b'#')
                        .count();
                    if bytes.get(at + 1 + hashes) == Some(&b'"') {
                        inside = Inside::Raw(hashes);
                        taken = hashes + 2;
                    }
                }
                // A character, which may be a quote, and not the name of a lifetime.
                b'\'' if next == Some(b'\\') => {
                    taken = bytes
                        .get(at + 3..)
                        .and_then(|rest| rest.iter().position(|byte| *byte == b'\''))
                        .map_or(1, |end| end + 4);
                }
                b'\'' => {
                    if let Some(only) = code[at + 1..].chars().next()
                        && bytes.get(at + 1 + only.len_utf8()) == Some(&b'\'')
                    {
                        taken = only.len_utf8() + 2;
                    }
                }
                b'/' if next == Some(b'/') => inside = Inside::LineComment,
                b'/' if next == Some(b'*') => (inside, taken) = (Inside::BlockComment(1), 2),
                _ => {}
            },
            // What is escaped is passed over, but not a line break, which is counted.
            Inside::String if byte == b'\\' && next != Some(b'\n') => taken = 2,
            Inside::String if byte == b'"' => inside = Inside::Code,
            Inside::Raw(hashes)
                if byte == b'"'
                    && bytes[at + 1..]
                        .iter()
                        .take_while(|byte| **byte == b'#')
                        .count()
                        >= hashes =>
            {
                inside = Inside::Code;
                taken = hashes + 1;
            }
            Inside::BlockComment(depth) if byte == b'*' && next == Some(b'/') => {
                inside = if depth == 1 {
                    Inside::Code
                } else {
                    Inside::BlockComment(depth - 1)
                };
                taken = 2;
            }
            Inside::BlockComment(depth) if byte == b'/' && next == Some(b'*') => {
                (inside, taken) = (Inside::BlockComment(depth + 1), 2);
            }
            _ => {}
        }
        at += taken;
    }
    starts
}

#[cfg(test)]
#[path = "../tests/expansion_replace.rs"]
mod tests;
