//! Wrapping the words of a paragraph to a width, and how wide text is.

use super::syntax;
use super::syntax::SPACE;

/// The columns that `text` takes in a fixed-width font: two for the wide characters of East Asian scripts and emoji, none
/// for the marks that combine with the character before them.
pub(super) fn width(text: &str) -> usize {
    text.chars()
        .map(|c| match u32::from(c) {
            0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x20D0..=0x20FF => 0,
            0xFE00..=0xFE0F | 0xFE20..=0xFE2F => 0,
            0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F => 2,
            0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD => 2,
            _ => 1,
        })
        .sum()
}

/// Whether the line break after `line` is one that is shown: two spaces or a backslash end it.
pub(super) fn is_hard_break(line: &str) -> bool {
    line.ends_with("  ") || ends_escaping(line)
}

/// Whether `text` ends with a backslash that is not itself escaped.
fn ends_escaping(text: &str) -> bool {
    text.bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count()
        % 2
        == 1
}

/// Writes the lines of a paragraph, joined and wrapped at `width`. A line break that is shown stays, and so do the lines
/// whose breaks mean something to what reads Markdown: math between `$$`, the `:::` of a callout and the `[!NOTE]` of an
/// alert.
pub(super) fn wrap(lines: &[&str], width: usize, out: &mut Vec<String>) {
    if lines
        .iter()
        .any(|line| line.trim_start_matches(SPACE).starts_with("$$"))
    {
        out.extend(
            lines
                .iter()
                .map(|line| line.trim_end_matches(SPACE).to_owned()),
        );
        return;
    }
    let mut segment = String::new();
    for (at, line) in lines.iter().enumerate() {
        let last = at + 1 == lines.len();
        let text = line.trim_matches(SPACE);
        let alone =
            text.starts_with(":::") || (at == 0 && text.starts_with("[!") && text.ends_with(']'));
        if alone {
            fill(&segment, width, "", out);
            segment.clear();
            let broken = !last && line.ends_with("  ");
            out.push(if broken {
                format!("{text}  ")
            } else {
                text.to_owned()
            });
            continue;
        }
        if !segment.is_empty() {
            segment.push(' ');
        }
        segment.push_str(text);
        if !last && is_hard_break(line) {
            // A backslash is part of the text; two spaces are written back.
            let ending = if ends_escaping(text) { "" } else { "  " };
            fill(&segment, width, ending, out);
            segment.clear();
        }
    }
    fill(&segment, width, "", out);
}

/// Writes the words of `text` in lines of at most `width` columns, where the words allow, and `ending` after the last.
fn fill(text: &str, width: usize, ending: &str, out: &mut Vec<String>) {
    let mut line = String::new();
    let mut columns = 0;
    let mut escaping = false;
    let first = out.len();
    for word in words(text) {
        let wide = self::width(word);
        if line.is_empty() {
            columns = wide;
        } else if columns + 1 + wide <= width
            || escaping
            || !may_start_a_line(word)
            || (out.len() == first && !may_be_a_line(&line))
        {
            line.push(' ');
            columns += 1 + wide;
        } else {
            out.push(std::mem::take(&mut line));
            columns = wide;
        }
        line.push_str(word);
        // A backslash at the end of a line would be a break.
        escaping = ends_escaping(word);
    }
    if !line.is_empty() {
        line.push_str(ending);
        out.push(line);
    }
}

/// Whether the words of `line` can be the whole of the first line of a paragraph: not a rule, a tag that starts a block of
/// HTML, the mark of an item or the box of a task.
fn may_be_a_line(line: &str) -> bool {
    !(syntax::is_rule(line)
        || syntax::heading(line).is_some()
        || syntax::marker(line).is_some()
        || syntax::html(line).is_some()
        || matches!(line, "[" | "[ ]" | "[x]" | "[X]"))
}

/// Whether `word` at the start of a line is still a word, and does not start a block or turn the line above into a heading
/// or a table.
fn may_start_a_line(word: &str) -> bool {
    let all = |mark: u8| word.bytes().all(|byte| byte == mark);
    let number = word
        .strip_suffix(['.', ')'])
        .is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        });
    !(number
        || word == "+"
        || all(b'-')
        || all(b'*')
        || all(b'_')
        || all(b'=')
        || (word.len() <= 6 && all(b'#'))
        || ["```", "~~~", ">", "|", ":-", ":|", ":::", "$$"]
            .iter()
            .any(|start| word.starts_with(start))
        || (word.starts_with("[^") && word.contains("]:"))
        || syntax::html(word).is_some_and(|(_, interrupts)| interrupts))
}

/// The parts of `text` that a line may be broken between. A code span, a link and a tag are not broken.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && !matches!(bytes[at], b' ' | b'\t') {
            at = match bytes[at] {
                b'\\' => at + 2,
                b'`' => code_end(bytes, at),
                b'<' => tag_end(text, at),
                b'[' => link_end(bytes, at),
                _ => at + 1,
            };
        }
        // An escape of a character of several bytes ends inside it.
        at = at.min(bytes.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
        (start < at).then(|| &text[start..at])
    })
}

/// Where the code span that starts at `at` ends, or the end of its backticks where nothing closes them.
fn code_end(bytes: &[u8], at: usize) -> usize {
    let run = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|byte| **byte == b'`')
            .count()
    };
    let length = run(at);
    let mut next = at + length;
    while next < bytes.len() {
        if bytes[next] == b'`' {
            let closing = run(next);
            if closing == length {
                return next + closing;
            }
            next += closing;
        } else {
            next += 1;
        }
    }
    at + length
}

/// Where the tag, comment or address between `<` and `>` that starts at `at` ends.
fn tag_end(text: &str, at: usize) -> usize {
    let rest = &text[at + 1..];
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
        return at + 1;
    }
    let close = if rest.starts_with("!--") { "-->" } else { ">" };
    rest.find(close)
        .map_or(at + 1, |end| at + 1 + end + close.len())
}

/// Where the link that starts with the `[` at `at` ends, or the byte after it where it is not one.
fn link_end(bytes: &[u8], at: usize) -> usize {
    let closing = |from: usize, open: u8, close: u8| {
        let mut depth = 0;
        let mut next = from;
        while next < bytes.len() {
            match bytes[next] {
                b'\\' => next += 1,
                b'`' if open == b'[' => {
                    next = code_end(bytes, next);
                    continue;
                }
                byte if byte == open => depth += 1,
                byte if byte == close => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(next + 1);
                    }
                }
                _ => {}
            }
            next += 1;
        }
        None
    };
    let Some(label) = closing(at, b'[', b']') else {
        return at + 1;
    };
    match bytes.get(label) {
        Some(b'(') => closing(label, b'(', b')'),
        Some(b'[') => closing(label, b'[', b']'),
        _ => None,
    }
    .unwrap_or(at + 1)
}
