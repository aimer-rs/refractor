//! What a line of Markdown starts.

/// What is space at the ends of a line. Other spaces, such as the one that does not break, are text.
pub(super) const SPACE: [char; 2] = [' ', '\t'];

/// Tags that start a block of HTML, which ends at a blank line, even in the middle of a paragraph.
const BLOCK_TAGS: [&str; 62] = [
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// The columns of the space at the start of `line`, with tab stops every four, and the bytes it takes.
pub(super) fn indent(line: &str) -> (usize, usize) {
    let mut columns = 0;
    for (at, byte) in line.bytes().enumerate() {
        match byte {
            b' ' => columns += 1,
            b'\t' => columns += 4 - columns % 4,
            _ => return (columns, at),
        }
    }
    (columns, line.len())
}

/// `line` without the space at its start, where that is less than the four columns that make it code.
fn marked(line: &str) -> Option<&str> {
    let (columns, bytes) = indent(line);
    (columns < 4).then(|| &line[bytes..])
}

pub(super) fn is_blank(line: &str) -> bool {
    line.trim_matches(SPACE).is_empty()
}

/// The level of a `#` heading and what is written after the marks, without a closing run of them.
pub(super) fn heading(line: &str) -> Option<(usize, &str)> {
    let line = marked(line)?;
    let level = line
        .bytes()
        .take_while(|byte| *byte == b'#')
        .count();
    let rest = &line[level..];
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let content = rest.trim_matches(SPACE);
    let open = content.trim_end_matches('#');
    let content = if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim_end_matches(SPACE)
    } else {
        content
    };
    Some((level, content))
}

/// The level of the heading that `line` makes of the paragraph above it.
pub(super) fn underline(line: &str) -> Option<usize> {
    let line = marked(line)?.trim_end_matches(SPACE);
    if line.is_empty() {
        None
    } else if line.bytes().all(|byte| byte == b'=') {
        Some(1)
    } else if line.bytes().all(|byte| byte == b'-') {
        Some(2)
    } else {
        None
    }
}

/// The mark and the length of the run that opens a fenced block of code.
pub(super) fn fence(line: &str) -> Option<(u8, usize)> {
    let line = marked(line)?;
    let mark = *line.as_bytes().first()?;
    if mark != b'`' && mark != b'~' {
        return None;
    }
    let length = line
        .bytes()
        .take_while(|byte| *byte == mark)
        .count();
    (length >= 3 && !(mark == b'`' && line[length..].contains('`'))).then_some((mark, length))
}

pub(super) fn closes_fence(line: &str, (mark, length): (u8, usize)) -> bool {
    marked(line).is_some_and(|line| {
        let line = line.trim_end_matches(SPACE);
        line.len() >= length && line.bytes().all(|byte| byte == mark)
    })
}

pub(super) fn is_rule(line: &str) -> bool {
    let Some(line) = marked(line) else {
        return false;
    };
    let Some(mark @ (b'-' | b'*' | b'_')) = line.bytes().next() else {
        return false;
    };
    line.bytes()
        .all(|byte| byte == mark || byte == b' ' || byte == b'\t')
        && line
            .bytes()
            .filter(|byte| *byte == mark)
            .count()
            >= 3
}

/// What is quoted by a line that starts with `>`.
pub(super) fn quoted(line: &str) -> Option<&str> {
    let rest = marked(line)?.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// The mark that starts an item of a list.
#[derive(Clone, Copy)]
pub(super) struct Marker<'a> {
    /// The number of an ordered item.
    pub number: Option<u64>,
    /// `-`, `+` or `*`, or the `.` or `)` after a number. Items of one list have the same.
    pub mark: char,
    /// The column the content of the item starts at, which the lines of the item are indented to.
    pub offset: usize,
    /// What is on the line of the mark.
    pub content: &'a str,
}

impl Marker<'_> {
    pub fn same_list(&self, other: &Self) -> bool {
        self.mark == other.mark && self.number.is_some() == other.number.is_some()
    }
}

pub(super) fn marker(line: &str) -> Option<Marker<'_>> {
    let (columns, bytes) = indent(line);
    if columns >= 4 || is_rule(line) {
        return None;
    }
    let rest = &line[bytes..];
    let digits = rest
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let mark = rest[digits..].chars().next()?;
    let number = match (digits, mark) {
        (0, '-' | '+' | '*') => None,
        (1..=9, '.' | ')') => Some(rest[..digits].parse().ok()?),
        _ => return None,
    };
    let after = &rest[digits + 1..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let (space, space_bytes) = indent(after);
    // An item with nothing on its line, or that starts with code, has its content one column after the mark.
    let (width, content) = if space_bytes == after.len() {
        (1, "")
    } else if space > 4 {
        (1, &after[1..])
    } else {
        (space, &after[space_bytes..])
    };
    Some(Marker {
        number,
        mark,
        offset: columns + digits + 1 + width,
        content,
    })
}

/// How a block of HTML ends.
#[derive(Clone, Copy)]
pub(super) enum HtmlEnd {
    /// On the line that has this.
    On(&'static str),
    /// Before a blank line.
    Blank,
}

/// How the block of HTML that `line` starts ends, and whether it can start in the middle of a paragraph.
pub(super) fn html(line: &str) -> Option<(HtmlEnd, bool)> {
    let line = marked(line)?.strip_prefix('<')?;
    for (start, end) in [("!--", "-->"), ("?", "?>"), ("![CDATA[", "]]>")] {
        if line.starts_with(start) {
            return Some((HtmlEnd::On(end), true));
        }
    }
    if line
        .strip_prefix('!')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic()))
    {
        return Some((HtmlEnd::On(">"), true));
    }
    let closing = line.starts_with('/');
    let name = &line[usize::from(closing)..];
    let length = name
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    let (name, after) = name.split_at(length);
    if name.is_empty() || !(after.is_empty() || after.starts_with([' ', '\t', '>', '/'])) {
        return None;
    }
    let is = |tag: &&str| name.eq_ignore_ascii_case(tag);
    for (tag, end) in [
        ("pre", "</pre>"),
        ("script", "</script>"),
        ("style", "</style>"),
        ("textarea", "</textarea>"),
    ] {
        if !closing && is(&tag) {
            return Some((HtmlEnd::On(end), true));
        }
    }
    if BLOCK_TAGS.iter().any(is) {
        return Some((HtmlEnd::Blank, true));
    }
    // Any other tag starts a block only when it is alone on its line.
    let alone = line.trim_end_matches(SPACE).ends_with('>')
        && line.find('>') == Some(line.trim_end_matches(SPACE).len() - 1);
    alone.then_some((HtmlEnd::Blank, false))
}

/// Whether `line` is the definition of a link or of a footnote, and which: `Some(true)` for a footnote.
pub(super) fn definition(line: &str) -> Option<bool> {
    let rest = marked(line)?.strip_prefix('[')?;
    let end = rest.find("]:")?;
    let label = &rest[..end];
    (!label.is_empty() && !label.contains(['[', ']'])).then_some(label.starts_with('^'))
}

/// Whether `line` ends a paragraph that is above it, by starting a block of its own.
pub(super) fn interrupts(line: &str) -> bool {
    heading(line).is_some()
        || fence(line).is_some()
        || is_rule(line)
        || quoted(line).is_some()
        || marker(line).is_some_and(|m| !m.content.is_empty() && m.number.is_none_or(|n| n == 1))
        || html(line).is_some_and(|(_, interrupts)| interrupts)
        || definition(line) == Some(true)
}
