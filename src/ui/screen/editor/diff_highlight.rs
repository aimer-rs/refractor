//! Pre-computed per-line syntax tokens for read-only diff panes, reusing `arborium` grammars and
//! [`SyntaxPalette`].

use std::ops::Range;
use std::path::Path;

use aimer::Color;
use aimer::FontStyle;
use aimer::FontWeight;
use arborium::tree_sitter::{Language, Parser, Query, QueryCursor, StreamingIterator};

use refractor_text::syntax::SyntaxPalette;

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
    let total_bytes: usize = lines.iter().map(|l| l.len() + 1).sum();
    let Some((language, highlights)) = grammar_for_path(path) else {
        return plain_lines(lines, default_color);
    };
    if total_bytes == 0 || total_bytes > MAX_HIGHLIGHT_BYTES {
        return plain_lines(lines, default_color);
    }

    let Ok(query) = Query::new(&language, highlights) else {
        return plain_lines(lines, default_color);
    };
    let mut parser = Parser::new();
    if parser.set_language(&language).is_err() {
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

    let Some(tree) = parser.parse(&source, None) else {
        return plain_lines(lines, default_color);
    };

    let capture_styles: Vec<Option<(Color, u16, bool)>> = query
        .capture_names()
        .iter()
        .map(|name| {
            let style = palette.style_for(name)?;
            let color = style.color?;
            let weight = match style.font_weight {
                Some(FontWeight::Bold) => 700,
                _ => 400,
            };
            let italic = style.font_style == Some(FontStyle::Italic);
            Some((color, weight, italic))
        })
        .collect();

    // Collect raw captures per line.
    let mut per_line: Vec<Vec<(Range<usize>, Color, u16, bool)>> = vec![Vec::new(); lines.len()];
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());

    while let Some(m) = matches.next() {
        for capture in m.captures {
            let Some(Some((color, weight, italic))) = capture_styles.get(capture.index as usize)
            else {
                continue;
            };
            let start = capture.node.start_byte();
            let end = capture.node.end_byte();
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
                    per_line[line_idx].push((local_start..local_end, *color, *weight, *italic));
                }
            }
        }
    }

    lines
        .iter()
        .enumerate()
        .map(|(idx, line)| flatten_line_tokens(line, &per_line[idx], default_color))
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

/// Flattens overlapping captures on a single line (later captures override earlier ones) into
/// contiguous, non-overlapping [`LineToken`] spans covering `0..line.len()`.
fn flatten_line_tokens(
    line: &str,
    captures: &[(Range<usize>, Color, u16, bool)],
    default_color: Color,
) -> Vec<LineToken> {
    if line.is_empty() {
        return Vec::new();
    }
    if captures.is_empty() {
        return vec![LineToken {
            range: 0..line.len(),
            color: default_color,
            weight: 400,
            italic: false,
        }];
    }

    // Collect sorted unique boundary offsets that lie on char boundaries.
    let mut cuts = Vec::with_capacity(captures.len() * 2 + 2);
    cuts.push(0);
    cuts.push(line.len());
    for (range, _, _, _) in captures {
        if line.is_char_boundary(range.start) {
            cuts.push(range.start);
        }
        if line.is_char_boundary(range.end) {
            cuts.push(range.end);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut result: Vec<LineToken> = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (s, e) = (pair[0], pair[1]);
        if s >= e {
            continue;
        }
        // Last capture covering `[s, e)` wins (matching tree-sitter specificity order).
        let (color, weight, italic) = captures
            .iter()
            .rev()
            .find(|(r, _, _, _)| r.start <= s && r.end >= e)
            .map(|&(_, c, w, it)| (c, w, it))
            .unwrap_or((default_color, 400, false));

        if let Some(last) = result.last_mut()
            && last.color == color
            && last.weight == weight
            && last.italic == italic
            && last.range.end == s
        {
            last.range.end = e;
        } else {
            result.push(LineToken {
                range: s..e,
                color,
                weight,
                italic,
            });
        }
    }
    result
}

fn grammar_for_path(path: &Path) -> Option<(Language, &'static str)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some((
            arborium::lang_rust::language().into(),
            arborium::lang_rust::HIGHLIGHTS_QUERY,
        )),
        "toml" => Some((
            arborium::lang_toml::language().into(),
            arborium::lang_toml::HIGHLIGHTS_QUERY,
        )),
        "json" => Some((
            arborium::lang_json::language().into(),
            arborium::lang_json::HIGHLIGHTS_QUERY,
        )),
        "md" | "markdown" => Some((
            arborium::lang_markdown::language().into(),
            arborium::lang_markdown::HIGHLIGHTS_QUERY,
        )),
        "html" | "htm" => Some((
            arborium::lang_html::language().into(),
            arborium::lang_html::HIGHLIGHTS_QUERY,
        )),
        _ => None,
    }
}
