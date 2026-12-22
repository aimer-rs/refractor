//! Tables, padded so that their pipes line up.

use super::syntax::SPACE;
use super::{prose, syntax};

#[derive(Clone, Copy)]
enum Align {
    None,
    Left,
    Center,
    Right,
}

impl Align {
    /// The narrowest a column is: what the line under the header needs.
    const MIN_WIDTH: usize = 3;

    fn of(cell: &str) -> Option<Self> {
        let (left, cell) = match cell.strip_prefix(':') {
            Some(rest) => (true, rest),
            None => (false, cell),
        };
        let (right, cell) = match cell.strip_suffix(':') {
            Some(rest) => (true, rest),
            None => (false, cell),
        };
        let dashes = !cell.is_empty() && cell.bytes().all(|byte| byte == b'-');
        dashes.then_some(match (left, right) {
            (false, false) => Align::None,
            (true, false) => Align::Left,
            (true, true) => Align::Center,
            (false, true) => Align::Right,
        })
    }

    /// The cell under the header, `width` columns wide.
    fn rule(self, width: usize) -> String {
        let (left, right) = match self {
            Align::None => ("", ""),
            Align::Left => (":", ""),
            Align::Center => (":", ":"),
            Align::Right => ("", ":"),
        };
        format!(
            "{left}{}{right}",
            "-".repeat(width - left.len() - right.len())
        )
    }

    /// Writes `cell` into `out`, padded to `width` columns on the sides that put it where the column is aligned.
    fn pad(self, cell: &str, width: usize, out: &mut String) {
        let space = width.saturating_sub(prose::width(cell));
        let before = match self {
            Align::None | Align::Left => 0,
            Align::Center => space / 2,
            Align::Right => space,
        };
        out.extend(std::iter::repeat_n(' ', before));
        out.push_str(cell);
        out.extend(std::iter::repeat_n(' ', space - before));
    }
}

/// The cells of a row: what is between the pipes that are not escaped.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim_matches(SPACE);
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (at, byte) in line.bytes().enumerate() {
        match byte {
            b'|' if !escaped => {
                cells.push(line[start..at].trim_matches(SPACE));
                start = at + 1;
            }
            _ => {}
        }
        escaped = byte == b'\\' && !escaped;
    }
    // A pipe at the end of the row closes the last cell and does not start another.
    if start < line.len() || cells.is_empty() {
        cells.push(line[start..].trim_matches(SPACE));
    }
    cells
}

fn alignments(lines: &[&str]) -> Option<Vec<Align>> {
    let (header, rule) = (lines.first()?, lines.get(1)?);
    // `- | -` is an item of a list.
    if syntax::indent(rule).0 >= 4
        || syntax::marker(rule).is_some()
        || !(rule.contains('|') || header.contains('|'))
        || !rule.contains(['|', ':'])
    {
        return None;
    }
    let alignments: Vec<Align> = cells(rule)
        .into_iter()
        .map(Align::of)
        .collect::<Option<_>>()?;
    (alignments.len() == cells(header).len()).then_some(alignments)
}

/// Whether `lines` starts with a table.
pub(super) fn starts(lines: &[&str]) -> bool {
    alignments(lines).is_some()
}

/// Writes the table that `lines` starts with, and says how many lines it is. `None` where there is none.
pub(super) fn format(lines: &[&str], out: &mut Vec<String>) -> Option<usize> {
    let alignments = alignments(lines)?;
    let used = lines
        .iter()
        .enumerate()
        .skip(2)
        .find(|(_, line)| syntax::is_blank(line) || syntax::interrupts(line))
        .map_or(lines.len(), |(at, _)| at);
    let rows: Vec<Vec<&str>> = std::iter::once(&lines[0])
        .chain(&lines[2..used])
        .map(|line| cells(line))
        .collect();

    // A row may have fewer cells than the header, or more: each keeps the ones it has.
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![Align::MIN_WIDTH; columns];
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(prose::width(cell));
        }
    }
    let align = |column: usize| {
        alignments
            .get(column)
            .copied()
            .unwrap_or(Align::None)
    };
    let write = |row: &[&str]| {
        let mut line = String::from("|");
        for (column, cell) in row.iter().enumerate() {
            line.push(' ');
            align(column).pad(cell, widths[column], &mut line);
            line.push_str(" |");
        }
        line
    };
    out.push(write(&rows[0]));
    let rules: Vec<String> = (0..alignments.len())
        .map(|column| align(column).rule(widths[column]))
        .collect();
    out.push(write(
        &rules
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    ));
    out.extend(rows[1..].iter().map(|row| write(row)));
    Some(used)
}
