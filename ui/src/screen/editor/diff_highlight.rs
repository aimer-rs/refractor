//! Pre-computed per-line syntax tokens for read-only diff panes, reusing `arborium` grammars and
//! [`SyntaxPalette`].

use std::ops::Range;
use std::path::Path;

use aimer::Color;
use aimer::FontStyle;
use aimer::FontWeight;

use refractor_base::language::Language;
use refractor_text::syntax::{SyntaxHighlighter, SyntaxPalette};

/// Maximum total byte size of a diff side that gets tree-sitter syntax highlighting.
const MAX_HIGHLIGHT_BYTES: usize = 2 * 1024 * 1024;

/// One styled byte run within a single display line.
#[derive(Clone, Debug)]
pub struct LineToken {
    pub range: Range<usize>,
    pub color: Color,
    pub weight: u16,
    pub italic: bool,
}

/// Computes non-overlapping, full-line syntax tokens for every line in `lines`.
pub fn highlight_lines(
    lines: &[String],
    path: &Path,
    palette: SyntaxPalette,
    default_color: Color,
) -> Vec<Vec<LineToken>> {
    let language = Language::of_path(path);
    if language == Language::PlainText {
        return plain_lines(lines, default_color);
    }
    let total_bytes: usize = lines.iter().map(|l| l.len() + 1).sum();
    if total_bytes == 0 || total_bytes > MAX_HIGHLIGHT_BYTES {
        return plain_lines(lines, default_color);
    }

    // Reconstruct a single LF-joined buffer and track each line's start byte offset.
    let mut source = String::with_capacity(total_bytes);
    let mut line_starts = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        line_starts.push(source.len());
        source.push_str(line);
        if i + 1 < lines.len() {
            source.push('\n');
        }
    }

    let styled = SyntaxHighlighter::highlight_text(language, &source, palette);
    if styled.is_empty() {
        return plain_lines(lines, default_color);
    }

    let mut per_line: Vec<Vec<(Range<usize>, Color, u16, bool)>> = vec![Vec::new(); lines.len()];
    for run in styled {
        let color = run.style.color.unwrap_or(default_color);
        let weight = match run.style.font_weight {
            Some(FontWeight::Bold) => 700,
            _ => 400,
        };
        let italic = run.style.font_style == Some(FontStyle::Italic);
        let start = run.range.start;
        let end = run.range.end;
        if start >= end {
            continue;
        }
        let start_line = line_starts
            .partition_point(|&s| s <= start)
            .saturating_sub(1);
        let end_line = line_starts
            .partition_point(|&s| s < end)
            .saturating_sub(1)
            .min(lines.len().saturating_sub(1));

        for line_idx in start_line..=end_line {
            let line_start = line_starts[line_idx];
            let line_len = lines[line_idx].len();
            let local_start = start.saturating_sub(line_start).min(line_len);
            let local_end = end.saturating_sub(line_start).min(line_len);
            if local_start < local_end {
                per_line[line_idx].push((local_start..local_end, color, weight, italic));
            }
        }
    }

    lines
        .iter()
        .enumerate()
        .map(|(idx, line)| fill_line_tokens(line, &per_line[idx], default_color))
        .collect()
}

fn plain_lines(lines: &[String], default_color: Color) -> Vec<Vec<LineToken>> {
    lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                Vec::new()
            } else {
                vec![LineToken {
                    range: 0..line.len(),
                    color: default_color,
                    weight: 400,
                    italic: false,
                }]
            }
        })
        .collect()
}

/// Fills gaps between non-overlapping, sorted styled runs with `default_color` so the returned
/// [`LineToken`] list covers `0..line.len()`.
fn fill_line_tokens(
    line: &str,
    runs: &[(Range<usize>, Color, u16, bool)],
    default_color: Color,
) -> Vec<LineToken> {
    if line.is_empty() {
        return Vec::new();
    }
    if runs.is_empty() {
        return vec![LineToken {
            range: 0..line.len(),
            color: default_color,
            weight: 400,
            italic: false,
        }];
    }

    let mut result: Vec<LineToken> = Vec::with_capacity(runs.len() * 2 + 1);
    let mut cursor = 0;
    for (range, color, weight, italic) in runs {
        let start = range.start.max(cursor).min(line.len());
        let end = range.end.min(line.len());
        if start >= end || !line.is_char_boundary(start) || !line.is_char_boundary(end) {
            continue;
        }
        if start > cursor {
            push_token(&mut result, cursor..start, default_color, 400, false);
        }
        push_token(&mut result, start..end, *color, *weight, *italic);
        cursor = end;
    }
    if cursor < line.len() {
        push_token(&mut result, cursor..line.len(), default_color, 400, false);
    }
    result
}

fn push_token(
    out: &mut Vec<LineToken>,
    range: Range<usize>,
    color: Color,
    weight: u16,
    italic: bool,
) {
    if let Some(last) = out.last_mut()
        && last.color == color
        && last.weight == weight
        && last.italic == italic
        && last.range.end == range.start
    {
        last.range.end = range.end;
    } else {
        out.push(LineToken {
            range,
            color,
            weight,
            italic,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_arborium_languages_in_diffs_and_leaves_plain_text_plain() {
        let palette = SyntaxPalette::dark();
        let default_color = Color::Rgb(200, 200, 200);

        let py_lines = vec!["def greet():".to_owned(), "    return 42".to_owned()];
        let py_tokens = highlight_lines(&py_lines, Path::new("app.py"), palette, default_color);
        assert_eq!(py_tokens.len(), 2);
        assert!(
            py_tokens[0]
                .iter()
                .any(|t| t.color == palette.keyword)
        );
        assert!(
            py_tokens[1]
                .iter()
                .any(|t| t.color == palette.number)
        );

        let plain_lines = vec!["just notes".to_owned()];
        let plain_tokens =
            highlight_lines(&plain_lines, Path::new("notes.txt"), palette, default_color);
        assert_eq!(plain_tokens.len(), 1);
        assert_eq!(plain_tokens[0].len(), 1);
        assert_eq!(plain_tokens[0][0].color, default_color);
    }
}
