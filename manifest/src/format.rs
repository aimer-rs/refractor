//! Formatting TOML.
//!
//! Only the space between the parts of a file is changed: around `=` and commas, inside brackets, at the start and the end of
//! a line, and between lines. Keys, tables, strings and comments are copied as they are. A blank line is kept only before a
//! table header, beside a line that is a comment, and inside an array. An array is on one line or has one
//! value to a line: one that is on several lines is given that shape, and so is one on a line that is too wide. An array that
//! is on several lines is not joined into one. The one thing added is the comma after the last value of an array whose `]`
//! has a line of its own. The text is read before and after, and is not given back changed in what it says.

use std::collections::HashSet;

/// A part of a TOML text.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Space,
    Newline,
    Comment,
    /// A string, or a run of what is not any of the others: a bare key, a number, a date.
    Value,
    /// `[` or `{`.
    Open(u8),
    /// `]` or `}`.
    Close(u8),
    Equals,
    Comma,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
}

/// The parts of one line, without the space at its ends, and the line break after it. A string of several lines is one part,
/// so what is a line here can be several in the text.
struct Line<'a> {
    /// How many characters of space it starts with.
    indent: usize,
    tokens: Vec<Token<'a>>,
    newline: Option<&'a str>,
}

impl<'a> Line<'a> {
    fn new(mut tokens: Vec<Token<'a>>, newline: Option<&'a str>) -> Self {
        while tokens
            .last()
            .is_some_and(|token| token.kind == Kind::Space)
        {
            tokens.pop();
        }
        let indent = match tokens.first() {
            Some(first) if first.kind == Kind::Space => tokens.remove(0).text.len(),
            _ => 0,
        };
        Self {
            indent,
            tokens,
            newline,
        }
    }

    /// How many columns what is written on it takes, without a comment after it. Nothing for a line with a string of
    /// several lines, which has no one width.
    fn width(&self) -> usize {
        if self
            .tokens
            .iter()
            .any(|token| token.text.contains('\n'))
        {
            return 0;
        }
        let mut end = self
            .tokens
            .iter()
            .position(|token| token.kind == Kind::Comment)
            .unwrap_or(self.tokens.len());
        while end > 0 && self.tokens[end - 1].kind == Kind::Space {
            end -= 1;
        }
        let written: usize = self.tokens[..end]
            .iter()
            .map(|token| token.text.chars().count())
            .sum();
        self.indent + written
    }

    /// How many characters into the line its first `=` is, which tells the lines that are lined up.
    fn equals_column(&self) -> Option<usize> {
        let at = self
            .tokens
            .iter()
            .position(|token| token.kind == Kind::Equals)?;
        Some(
            self.tokens[..at]
                .iter()
                .map(|token| token.text.chars().count())
                .sum(),
        )
    }
}

const BYTE_ORDER_MARK: char = '\u{feff}';

/// The widest a line with an array on it is left.
const COLUMNS: usize = 80;

/// `text` formatted, with `tab_spaces` spaces for each level of an array that is on several lines. Such an array, and one on a
/// line wider than 80 columns, has one value to a line. A text with nothing but space in it is given back as it is. The kind
/// of line break and a byte order mark are kept.
///
/// It costs what the whole text is, so it is not for a path that runs as the user types.
///
/// # Errors
///
/// Says why, with the line and column, where `text` is not TOML; nothing is made of such a text.
///
/// ```
/// # use refractor_cargo::format::format_toml;
/// assert_eq!(format_toml("a={b=1}", 4).unwrap(), "a = { b = 1 }\n");
/// ```
pub fn format_toml(text: &str, tab_spaces: usize) -> Result<String, String> {
    let body = text
        .strip_prefix(BYTE_ORDER_MARK)
        .unwrap_or(text);
    if body.trim().is_empty() {
        return Ok(text.to_owned());
    }
    let before = read(body)?;
    let mut parts = lines(body);
    commas_after_values(&mut parts);
    let mut laid = lay_out(&parts, tab_spaces);
    // Each time opens the outermost arrays of the lines that are too wide, so it is done as many times as they are deep.
    while let Some(next) = split_arrays(&lines(&laid)).map(|split| lay_out(&split, tab_spaces)) {
        laid = next;
    }
    // Compared as they are written for debugging, in which a `nan` is the same as itself.
    if read(&laid).map(|after| format!("{after:?}")) != Ok(format!("{before:?}")) {
        return Err(
            "formatting would change what the file says, so it was left as it is".to_owned(),
        );
    }
    if body.len() < text.len() {
        laid.insert(0, BYTE_ORDER_MARK);
    }
    Ok(laid)
}

/// What the TOML `text` says, or where it cannot be read.
fn read(text: &str) -> Result<toml::Table, String> {
    toml::from_str::<toml::Table>(text).map_err(|error| {
        let before = &text[..error
            .span()
            .map_or(0, |span| span.start.min(text.len()))];
        let line = before.matches('\n').count() + 1;
        let column = before
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .chars()
            .count()
            + 1;
        format!(
            "invalid TOML at line {line}, column {column}: {}",
            error.message()
        )
    })
}

/// Moves each comma that starts a line to the end of the value before it, ahead of what is said of that value.
fn commas_after_values(lines: &mut Vec<Line>) {
    let written = |token: &Token| !matches!(token.kind, Kind::Space | Kind::Comment);
    // The last line that has a value or a bracket.
    let mut last = None;
    let mut at = 0;
    while at < lines.len() {
        if let Some(before) = last
            && lines[at]
                .tokens
                .first()
                .is_some_and(|token| token.kind == Kind::Comma)
        {
            let comma = lines[at].tokens.remove(0);
            let line: &mut Line = &mut lines[before];
            if let Some(end) = line.tokens.iter().rposition(written)
                && line.tokens[end].kind != Kind::Comma
            {
                line.tokens.insert(end + 1, comma);
            }
            while lines[at]
                .tokens
                .first()
                .is_some_and(|token| token.kind == Kind::Space)
            {
                lines[at].tokens.remove(0);
            }
            // A line that had only the comma is not left behind as a blank one.
            if lines[at].tokens.is_empty() {
                lines.remove(at);
                continue;
            }
        }
        if lines[at].tokens.iter().any(written) {
            last = Some(at);
        }
        at += 1;
    }
}

/// The brackets of `lines` that are closed on a later line than they are opened on, each by the line and the place on it
/// where it is opened.
fn spanning(lines: &[Line]) -> HashSet<(usize, usize)> {
    let mut open = Vec::new();
    let mut spanning = HashSet::new();
    for (number, line) in lines.iter().enumerate() {
        for (at, token) in line.tokens.iter().enumerate() {
            match token.kind {
                Kind::Open(_) => open.push((number, at)),
                Kind::Close(_) => {
                    if let Some(opened) = open.pop()
                        && opened.0 < number
                    {
                        spanning.insert(opened);
                    }
                }
                _ => {}
            }
        }
    }
    spanning
}

/// `lines` with one value to a line in each array that is on several lines, and in the outermost arrays of the lines that
/// are too wide; `None` where that is so already.
fn split_arrays<'a>(lines: &[Line<'a>]) -> Option<Vec<Line<'a>>> {
    let spanning = spanning(lines);
    let mut split = Vec::with_capacity(lines.len());
    let mut any = false;
    // For each bracket that is open, whether it is an array that is split.
    let mut open: Vec<bool> = Vec::new();
    for (number, line) in lines.iter().enumerate() {
        let wide = line.width() > COLUMNS;
        let mut piece: Vec<Token> = Vec::new();
        let mut pieces = 0;
        // Inside a bracket or after a `=`, a `[` starts an array and not the header of a table.
        let mut value = !open.is_empty();
        // Whether an array of this line is split for its width, and the brackets open around it.
        let mut narrowing: Option<usize> = None;
        for (at, token) in line.tokens.iter().enumerate() {
            // Whether something other than a comment follows on the line, which then goes to a line of its own.
            let followed = || {
                line.tokens[at + 1..]
                    .iter()
                    .any(|token| !matches!(token.kind, Kind::Space | Kind::Comment))
            };
            let mut ends_piece = false;
            match token.kind {
                Kind::Equals => value = true,
                Kind::Open(bracket) => {
                    let array = bracket == b'[' && value;
                    let narrow = array && wide && narrowing.is_none() && closes(&line.tokens[at..]);
                    if narrow {
                        narrowing = Some(open.len());
                    }
                    let is_split = narrow || array && spanning.contains(&(number, at));
                    open.push(is_split);
                    ends_piece = is_split && followed();
                }
                Kind::Close(_) => {
                    if open.pop() == Some(true)
                        && piece
                            .iter()
                            .any(|token| token.kind != Kind::Space)
                    {
                        split.push(Line::new(std::mem::take(&mut piece), None));
                        pieces += 1;
                        any = true;
                    }
                    if narrowing == Some(open.len()) {
                        narrowing = None;
                    }
                }
                Kind::Comma => ends_piece = open.last() == Some(&true) && followed(),
                _ => {}
            }
            piece.push(*token);
            if ends_piece {
                split.push(Line::new(std::mem::take(&mut piece), None));
                pieces += 1;
                any = true;
            }
        }
        let mut last = Line::new(piece, line.newline);
        if pieces == 0 {
            last.indent = line.indent;
        }
        split.push(last);
    }
    any.then_some(split)
}

/// Whether the bracket `tokens` starts with is closed among them, with something inside it.
fn closes(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    let mut inside = false;
    for token in tokens {
        match token.kind {
            Kind::Open(_) => depth += 1,
            Kind::Close(_) => {
                depth -= 1;
                if depth == 0 {
                    return inside;
                }
            }
            _ => {}
        }
        inside |= token.kind != Kind::Space && !(depth == 1 && matches!(token.kind, Kind::Open(_)));
    }
    false
}

/// `lines` formatted.
fn lay_out(lines: &[Line], tab_spaces: usize) -> String {
    let newline = lines
        .iter()
        .find_map(|line| line.newline)
        .unwrap_or("\n");
    let mut out = String::new();
    // The line each bracket that is open was opened on.
    let mut open: Vec<usize> = Vec::new();
    // Where the last part that is not a comment ends in `out`, and what it is.
    let mut last: Option<(usize, Kind)> = None;
    let mut blank = None;
    // Whether the last line that was written is a table header, or only a comment.
    let (mut after_header, mut after_comment) = (false, false);
    for (number, line) in lines.iter().enumerate() {
        let Some(first) = line.tokens.first() else {
            // Several blank lines are one, and there is none at the start or the end.
            if !out.is_empty() {
                blank = line.newline;
            }
            continue;
        };
        let header = open.is_empty() && first.kind == Kind::Open(b'[');
        let comment = first.kind == Kind::Comment;
        // Between the keys of a table, and under its header, there is no blank line: one stays before a header, beside a
        // comment, which keeps groups that are named, and inside an array.
        if let Some(blank) = blank.take()
            && (header || !open.is_empty() || !after_header && (comment || after_comment))
        {
            out.push_str(blank);
        }
        (after_header, after_comment) = (header, comment);
        // A line that starts by closing is indented as the line that opened is.
        let closing = line
            .tokens
            .iter()
            .filter(|token| token.kind != Kind::Space)
            .take_while(|token| matches!(token.kind, Kind::Close(_)))
            .count();
        let around = &open[..open.len().saturating_sub(closing)];
        // Brackets opened on one line indent what is inside them once.
        let level = around.chunk_by(|a, b| a == b).count();
        if first.kind == Kind::Close(b']')
            && !open.is_empty()
            && let Some((end, kind)) = last
            && !matches!(kind, Kind::Comma | Kind::Open(_))
        {
            out.insert(end, ',');
        }
        out.extend(std::iter::repeat_n(' ', level * tab_spaces));
        let column = line.equals_column();
        let lined_up = column.is_some()
            && [number.checked_sub(1), Some(number + 1)]
                .into_iter()
                .flatten()
                .filter_map(|near| lines.get(near))
                .any(|near| near.equals_column() == column);
        let mut gap = "";
        let mut previous: Option<Kind> = None;
        let mut equals_seen = false;
        for token in &line.tokens {
            if token.kind == Kind::Space {
                gap = token.text;
                continue;
            }
            if let Some(previous) = previous {
                out.push_str(match (previous, token.kind) {
                    (_, Kind::Comment) if gap.is_empty() => " ",
                    (_, Kind::Comment) => gap,
                    (_, Kind::Comma) => "",
                    (_, Kind::Equals) if lined_up && !equals_seen && gap.len() > 1 => gap,
                    (_, Kind::Equals) | (Kind::Equals, _) => " ",
                    (Kind::Open(b'['), _) | (_, Kind::Close(b']')) => "",
                    (Kind::Open(b'{'), Kind::Close(b'}')) => "",
                    (Kind::Open(b'{'), _) | (_, Kind::Close(b'}')) | (Kind::Comma, _) => " ",
                    _ => gap,
                });
            }
            out.push_str(token.text);
            match token.kind {
                Kind::Open(_) => open.push(number),
                Kind::Close(_) => {
                    open.pop();
                }
                Kind::Equals => equals_seen = true,
                _ => {}
            }
            if token.kind != Kind::Comment {
                last = Some((out.len(), token.kind));
            }
            previous = Some(token.kind);
            gap = "";
        }
        out.push_str(line.newline.unwrap_or(newline));
    }
    out
}

/// The lines of `text`, which is TOML.
fn lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut tokens: Vec<Token> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let token = token_at(&text[at..]);
        at += token.text.len();
        if token.kind == Kind::Newline {
            lines.push(Line::new(std::mem::take(&mut tokens), Some(token.text)));
        } else {
            tokens.push(token);
        }
    }
    if !tokens.is_empty() {
        lines.push(Line::new(tokens, None));
    }
    lines
}

/// The part that `rest`, which is not empty, starts with.
fn token_at(rest: &str) -> Token<'_> {
    const ENDS_A_VALUE: &[char] = &[
        ' ', '\t', '\r', '\n', '#', '"', '\'', '[', ']', '{', '}', '=', ',',
    ];
    let bytes = rest.as_bytes();
    let run = |is: fn(&u8) -> bool| {
        bytes
            .iter()
            .position(|byte| !is(byte))
            .unwrap_or(bytes.len())
    };
    let (kind, len) = match bytes[0] {
        b' ' | b'\t' => (Kind::Space, run(|byte| matches!(byte, b' ' | b'\t'))),
        b'\n' => (Kind::Newline, 1),
        b'\r' if bytes.get(1) == Some(&b'\n') => (Kind::Newline, 2),
        b'#' => {
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            (
                Kind::Comment,
                line.trim_end_matches(['\r', ' ', '\t']).len(),
            )
        }
        b'"' | b'\'' => (Kind::Value, string_len(bytes)),
        byte @ (b'[' | b'{') => (Kind::Open(byte), 1),
        byte @ (b']' | b'}') => (Kind::Close(byte), 1),
        b'=' => (Kind::Equals, 1),
        b',' => (Kind::Comma, 1),
        _ => {
            // At least its first character, so that something is always read.
            let first = rest.chars().next().map_or(1, char::len_utf8);
            let len = rest[first..]
                .find(ENDS_A_VALUE)
                .map_or(rest.len(), |end| first + end);
            (Kind::Value, len)
        }
    };
    Token {
        kind,
        text: &rest[..len],
    }
}

/// How many bytes the string that `bytes` starts with has, quotes and all.
fn string_len(bytes: &[u8]) -> usize {
    let quote = bytes[0];
    let long = bytes.starts_with(&[quote; 3]);
    let mut at = if long { 3 } else { 1 };
    while at < bytes.len() {
        if bytes[at] == b'\\' && quote == b'"' {
            at += 2;
        } else if !long && bytes[at] == quote {
            return at + 1;
        } else if long && bytes[at..].starts_with(&[quote; 3]) {
            // Up to two more quotes can be the last of what is in the string.
            let quotes = bytes[at..]
                .iter()
                .take_while(|&&byte| byte == quote)
                .count();
            return at + quotes.min(5);
        } else {
            at += 1;
        }
    }
    bytes.len()
}

#[cfg(test)]
#[path = "tests/format.rs"]
mod tests;
