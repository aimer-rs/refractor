//! The blocks of a text, each written in its formatted shape. A quote and an item of a list hold blocks of their own, which
//! are formatted from their lines without the quote mark or the indent, in the width that is left.

use super::syntax::SPACE;
use super::{prose, syntax, table};

/// How deep quotes and lists may be in each other. It bounds the recursion.
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Paragraph,
    Heading,
    Rule,
    Fence,
    Table,
    List,
    /// Code by indent, HTML, a quote or a definition.
    Other,
}

impl Kind {
    /// Whether the block is set off with a blank line even where there was none.
    fn is_set_off(self) -> bool {
        matches!(
            self,
            Kind::Heading | Kind::Rule | Kind::Fence | Kind::Table | Kind::List
        )
    }
}

#[derive(Clone, Copy)]
struct Context {
    /// The columns that are left for the text.
    width: usize,
    depth: usize,
    /// In an item of a list, where a blank line that is added would make the list a loose one.
    in_item: bool,
}

/// The lines of `lines` formatted, without blank lines at the start and the end.
pub(super) fn format(lines: &[&str], width: usize) -> Result<Vec<String>, String> {
    blocks(
        lines,
        Context {
            width,
            depth: 0,
            in_item: false,
        },
    )
}

fn blocks(lines: &[&str], context: Context) -> Result<Vec<String>, String> {
    if context.depth > MAX_DEPTH {
        return Err("quotes and lists are nested too deeply".to_owned());
    }
    let mut out: Vec<String> = Vec::new();
    let mut previous: Option<Kind> = None;
    // The mark of the bullet list that is the block before.
    let mut bullet = None;
    let mut at = 0;
    let mut blank_before = false;
    while at < lines.len() {
        if syntax::is_blank(lines[at]) {
            blank_before = true;
            at += 1;
            continue;
        }
        let mut written = Vec::new();
        let (kind, used) = block(&lines[at..], context, &mut bullet, &mut written)?;
        if let Some(previous) = previous
            && (blank_before || (!context.in_item && (previous.is_set_off() || kind.is_set_off())))
        {
            out.push(String::new());
        }
        out.append(&mut written);
        previous = Some(kind);
        blank_before = false;
        at += used;
    }
    while out
        .last()
        .is_some_and(|line| line.trim_matches(SPACE).is_empty())
    {
        out.pop();
    }
    Ok(out)
}

/// Writes the block that `lines` starts with, and says what it is and how many lines it is.
fn block(
    lines: &[&str],
    context: Context,
    bullet: &mut Option<char>,
    out: &mut Vec<String>,
) -> Result<(Kind, usize), String> {
    let line = lines[0];
    let previous_bullet = bullet.take();
    if syntax::indent(line).0 >= 4 {
        return Ok((Kind::Other, indented_code(lines, out)));
    }
    if let Some(fence) = syntax::fence(line) {
        return Ok((Kind::Fence, fenced_code(lines, fence, out)));
    }
    if let Some((level, content)) = syntax::heading(line) {
        out.push(heading(level, content));
        return Ok((Kind::Heading, 1));
    }
    if syntax::is_rule(line) {
        out.push(line.trim_matches(SPACE).to_owned());
        return Ok((Kind::Rule, 1));
    }
    if syntax::quoted(line).is_some() {
        return Ok((Kind::Other, quote(lines, context, out)?));
    }
    if let Some(marker) = syntax::marker(line) {
        let mark = marker.number.is_none().then(|| {
            if previous_bullet == Some('-') {
                '*'
            } else {
                '-'
            }
        });
        *bullet = mark;
        return Ok((Kind::List, list(lines, marker, mark, context, out)?));
    }
    if let Some((end, _)) = syntax::html(line) {
        return Ok((Kind::Other, html(lines, end, out)));
    }
    if let Some(footnote) = syntax::definition(line) {
        return Ok((Kind::Other, definition(lines, footnote, out)));
    }
    if let Some(used) = table::format(lines, out) {
        return Ok((Kind::Table, used));
    }
    Ok(paragraph(lines, context, out))
}

fn heading(level: usize, content: &str) -> String {
    let marks = "#".repeat(level);
    if content.is_empty() {
        marks
    } else {
        format!("{marks} {content}")
    }
}

fn indented_code(lines: &[&str], out: &mut Vec<String>) -> usize {
    let mut used = 0;
    for (at, line) in lines.iter().enumerate() {
        if syntax::is_blank(line) {
            continue;
        }
        if syntax::indent(line).0 < 4 {
            break;
        }
        used = at + 1;
    }
    out.extend(
        lines[..used]
            .iter()
            .map(|line| (*line).to_owned()),
    );
    used
}

fn fenced_code(lines: &[&str], fence: (u8, usize), out: &mut Vec<String>) -> usize {
    // The fence is written at the margin, so what is in it loses the indent the fence had.
    let (indent, _) = syntax::indent(lines[0]);
    out.push(lines[0].trim_matches(SPACE).to_owned());
    for (at, line) in lines.iter().enumerate().skip(1) {
        if syntax::closes_fence(line, fence) {
            out.push(line.trim_matches(SPACE).to_owned());
            return at + 1;
        }
        let space = line
            .bytes()
            .take(indent)
            .take_while(|byte| *byte == b' ')
            .count();
        out.push(line[space..].to_owned());
    }
    lines.len()
}

fn html(lines: &[&str], end: syntax::HtmlEnd, out: &mut Vec<String>) -> usize {
    let used = match end {
        syntax::HtmlEnd::On(mark) => lines
            .iter()
            .position(|line| {
                line.to_ascii_lowercase()
                    .contains(&mark.to_ascii_lowercase())
            })
            .map_or(lines.len(), |at| at + 1),
        syntax::HtmlEnd::Blank => lines
            .iter()
            .position(|line| syntax::is_blank(line))
            .unwrap_or(lines.len()),
    };
    out.extend(
        lines[..used]
            .iter()
            .map(|line| (*line).to_owned()),
    );
    used
}

/// A definition is copied with the lines that go on with it: the indented ones of a footnote, or the destination and the
/// title of a link that are on lines of their own.
fn definition(lines: &[&str], footnote: bool, out: &mut Vec<String>) -> usize {
    let mut used = 1;
    if footnote {
        for (at, line) in lines.iter().enumerate().skip(1) {
            if syntax::is_blank(line) {
                continue;
            }
            let lazy =
                used == at && !syntax::interrupts(line) && syntax::definition(line).is_none();
            if syntax::indent(line).0 < 4 && !lazy {
                break;
            }
            used = at + 1;
        }
    } else {
        used = link_definition_len(lines);
    }
    out.extend(
        lines[..used]
            .iter()
            .map(|line| line.trim_end_matches(SPACE).to_owned()),
    );
    used
}

/// How many lines the definition of a link is: its destination and its title may be on lines of their own, and the title
/// may go over several.
fn link_definition_len(lines: &[&str]) -> usize {
    let mut used = 1;
    let after = lines[0]
        .split_once("]:")
        .map_or("", |(_, after)| after.trim_matches(SPACE));
    let (destination, mut title) = after
        .split_once([' ', '\t'])
        .unwrap_or((after, ""));
    if destination.is_empty()
        && let Some(line) = lines.get(used)
    {
        title = line
            .trim_matches(SPACE)
            .split_once([' ', '\t'])
            .map_or("", |(_, title)| title);
        used += 1;
    }
    let mut title = title.trim_matches(SPACE);
    if title.is_empty() {
        match lines
            .get(used)
            .map(|line| line.trim_matches(SPACE))
        {
            Some(line) if line.starts_with(['"', '\'', '(']) => {
                title = line;
                used += 1;
            }
            _ => return used,
        }
    }
    let close = match title.chars().next() {
        Some(quote @ ('"' | '\'')) => quote,
        Some('(') => ')',
        _ => return used,
    };
    let mut closed = title.len() > 1 && title.ends_with(close);
    while !closed
        && let Some(line) = lines
            .get(used)
            .filter(|line| !syntax::is_blank(line))
    {
        closed = line.trim_end_matches(SPACE).ends_with(close);
        used += 1;
    }
    used
}

fn paragraph(lines: &[&str], context: Context, out: &mut Vec<String>) -> (Kind, usize) {
    let mut used = 1;
    while used < lines.len() {
        let line = lines[used];
        if syntax::is_blank(line) {
            break;
        }
        if let Some(level) = syntax::underline(line) {
            setext_heading(&lines[..used], line, level, out);
            return (Kind::Heading, used + 1);
        }
        if syntax::interrupts(line) || table::starts(&lines[used..]) {
            break;
        }
        used += 1;
    }
    prose::wrap(&lines[..used], context.width, out);
    (Kind::Paragraph, used)
}

/// Writes an underlined heading with `#`, where one line can say it.
fn setext_heading(lines: &[&str], underline: &str, level: usize, out: &mut Vec<String>) {
    let breaks = lines[..lines.len() - 1]
        .iter()
        .any(|line| prose::is_hard_break(line));
    let content = lines
        .iter()
        .map(|line| line.trim_matches(SPACE))
        .collect::<Vec<_>>()
        .join(" ");
    if breaks || content.ends_with('#') {
        out.extend(
            lines
                .iter()
                .map(|line| line.trim_start_matches(SPACE).to_owned()),
        );
        out.push(underline.trim_matches(SPACE).to_owned());
    } else {
        out.push(heading(level, &content));
    }
}

/// Whether the last of the `lines` of a quote or an item is of a paragraph, which a line without the quote mark or the
/// indent goes on with.
fn open_paragraph(lines: &[&str]) -> bool {
    let mut fence = None;
    for line in lines {
        match fence {
            Some(open) if syntax::closes_fence(line, open) => fence = None,
            Some(_) => {}
            None => fence = syntax::fence(line),
        }
    }
    fence.is_none()
        && lines.last().is_some_and(|line| {
            !syntax::is_blank(line) && syntax::heading(line).is_none() && !syntax::is_rule(line)
        })
}

fn quote(lines: &[&str], context: Context, out: &mut Vec<String>) -> Result<usize, String> {
    let mut content = Vec::new();
    for line in lines {
        if let Some(rest) = syntax::quoted(line) {
            content.push(rest);
        } else if !syntax::is_blank(line) && !syntax::interrupts(line) && open_paragraph(&content) {
            push_lazy(&mut content, line)?;
        } else {
            break;
        }
    }
    let inner = blocks(
        &content,
        Context {
            width: context.width.saturating_sub(2),
            depth: context.depth + 1,
            in_item: false,
        },
    )?;
    if inner.is_empty() {
        out.push(">".to_owned());
    }
    out.extend(inner.into_iter().map(|line| {
        if line.is_empty() {
            ">".to_owned()
        } else {
            format!("> {line}")
        }
    }));
    Ok(content.len())
}

/// Writes the list that starts with `first`: its bullets as `bullet`, or numbered from the number of the first item.
fn list(
    lines: &[&str],
    first: syntax::Marker<'_>,
    bullet: Option<char>,
    context: Context,
    out: &mut Vec<String>,
) -> Result<usize, String> {
    let mut marker = first;
    let mut at = 0;
    let mut index = 0;
    loop {
        let (content, used) = item(&lines[at..], marker)?;
        let written = match (bullet, first.number) {
            (Some(bullet), _) => bullet.to_string(),
            (None, number) => format!("{}{}", number.unwrap_or(1) + index, first.mark),
        };
        let indent = written.len() + 1;
        let inner = blocks(
            &content,
            Context {
                width: context.width.saturating_sub(indent),
                depth: context.depth + 1,
                in_item: true,
            },
        )?;
        let mut inner = inner.into_iter();
        match inner.next() {
            Some(line) => out.push(format!("{written} {line}")),
            None => out.push(written),
        }
        out.extend(inner.map(|line| {
            if line.is_empty() {
                line
            } else {
                format!("{:indent$}{line}", "")
            }
        }));
        at += used;
        index += 1;

        let blank = lines[at..]
            .iter()
            .take_while(|line| syntax::is_blank(line))
            .count();
        match lines
            .get(at + blank)
            .and_then(|line| syntax::marker(line))
        {
            Some(next) if next.same_list(&first) => {
                if blank > 0 {
                    out.push(String::new());
                }
                at += blank;
                marker = next;
            }
            _ => return Ok(at),
        }
    }
}

/// The lines of the item that `lines` starts with, without its mark and indent, and how many they are, without the blank
/// lines after it.
fn item<'a>(
    lines: &[&'a str],
    marker: syntax::Marker<'_>,
) -> Result<(Vec<&'a str>, usize), String> {
    // What the mark is followed by, as a part of the line it is in.
    let first = &lines[0][lines[0].len() - marker.content.len()..];
    let mut content = vec![first];
    let mut used = 1;
    let mut blank = false;
    for (at, line) in lines.iter().enumerate().skip(1) {
        if syntax::is_blank(line) {
            blank = true;
            continue;
        }
        let (columns, _) = syntax::indent(line);
        if columns >= marker.offset {
            content.extend(
                lines[used..at]
                    .iter()
                    .map(|line| unindent(line, marker.offset)),
            );
            content.push(unindent(line, marker.offset));
        } else if !blank
            && syntax::marker(line).is_none()
            && !syntax::interrupts(line)
            && open_paragraph(&content)
        {
            push_lazy(&mut content, line)?;
        } else {
            break;
        }
        used = at + 1;
        blank = false;
    }
    Ok((content, used))
}

/// Adds a line that goes on with the paragraph of a quote or an item without its mark or indent. Such a line is words and
/// nothing else, so what looks like the line under the header of a table is refused with what to do about it, as it would be
/// a table once it is written with the mark.
fn push_lazy<'a>(content: &mut Vec<&'a str>, line: &'a str) -> Result<(), String> {
    let line = line.trim_start_matches(SPACE);
    if let Some(header) = content.last()
        && table::starts(&[header, line])
    {
        return Err(format!(
            "put a blank line before the table `{header}`: without one it is part of the text above it"
        ));
    }
    content.push(line);
    Ok(())
}

/// `line` without `columns` columns of the space at its start. A tab that goes past them goes whole.
fn unindent(line: &str, columns: usize) -> &str {
    let mut column = 0;
    for (at, byte) in line.bytes().enumerate() {
        if column >= columns {
            return &line[at..];
        }
        match byte {
            b' ' => column += 1,
            b'\t' => column += 4 - column % 4,
            _ => return &line[at..],
        }
    }
    ""
}
