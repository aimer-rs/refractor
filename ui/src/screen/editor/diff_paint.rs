//! Shared low-level canvas drawing primitives reused by both the Diff viewer
//! ([`super::diff_canvas`]) and the 3-pane Conflict Resolver ([`super::conflict_canvas`]).

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use aimer::canvas::{
    Canvas, FontFamily, FontStyle, Rect, TextHorizontalAlign, TextOverflowMode,
};
use aimer::{Color, ResolvedSize, SvgDocument, Vec2d};

use crate::screen::editor::diff_highlight::LineToken;

#[inline]
pub(crate) fn pt(x: f32, y: f32) -> Vec2d {
    Vec2d { x, y }
}

#[inline]
pub(crate) fn tpt(x: f32, y: f32) -> aimer::cupid::draw_cmd::Vec2d {
    aimer::cupid::draw_cmd::Vec2d { x, y }
}

#[inline]
pub(crate) fn sz(width: f32, height: f32) -> ResolvedSize {
    ResolvedSize { width, height }
}

/// Maps a 0-based line `range` to vertical pixel coordinates `(y0, y1)` relative to `top_row`.
/// Empty ranges render as a crisp `2.0px` hairline, matching the diff viewer.
#[inline]
pub(crate) fn span_y(range: &Range<usize>, top_row: f32, line_h: f32) -> (f32, f32) {
    if range.is_empty() {
        let y = ((range.start as f32 - top_row) * line_h).round();
        (y, y + 2.0)
    } else {
        (
            ((range.start as f32 - top_row) * line_h).round(),
            ((range.end as f32 - top_row) * line_h).round(),
        )
    }
}

/// Appends one filled SVG `<path>` element with `color`'s RGB and alpha to `svg_paths`.
pub(crate) fn append_colored_path(svg_paths: &mut String, d: &str, color: Color) {
    let (r, g, b, a) = color.to_rgba();
    let alpha = f32::from(a) / 255.0;
    svg_paths.push_str(&format!(
        "<path d=\"{d}\" fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{alpha:.3}\"/>"
    ));
}

/// Batches `svg_paths` into a single `SvgDocument` and draws it across `0..vw x 0..vh`.
pub(crate) fn draw_svg_paths(canvas: &Canvas, vw: f32, vh: f32, svg_paths: &str) {
    if svg_paths.is_empty() {
        return;
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{vw}\" height=\"{vh}\" viewBox=\"0 0 {vw} {vh}\" preserveAspectRatio=\"none\">{svg_paths}</svg>"
    );
    if let Ok(doc) = SvgDocument::from_svg(svg.as_bytes()) {
        canvas.draw_svg(
            Arc::clone(doc.scene()),
            Rect::new(0.0, 0.0, vw, vh),
            Arc::from([]),
        );
    }
}

/// Paints word-level inline diff highlight rectangles for `ranges` on a single line.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_inline_highlights(
    canvas: &Canvas,
    line: &str,
    ranges: &[Range<usize>],
    base_x: f32,
    y: f32,
    line_height: f32,
    color: Color,
    char_w: f32,
) {
    for range in ranges {
        if range.start >= range.end || range.end > line.len() {
            continue;
        }
        let x0 = base_x + measure_prefix(line, range.start, char_w);
        let x1 = base_x + measure_prefix(line, range.end, char_w);
        let w = (x1 - x0).max(2.0);
        canvas.fill_color_rect(
            pt(x0, y + 1.0),
            sz(w, (line_height - 2.0).max(2.0)),
            color,
        );
    }
}

/// Paints one syntax-highlighted code line with tab-to-4-space expansion.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_code_line(
    canvas: &Canvas,
    line: &str,
    tokens: &[LineToken],
    base_x: f32,
    y: f32,
    font_size: f32,
    line_height: f32,
    code_family: FontFamily,
    char_w: f32,
    default_color: Color,
) {
    if line.is_empty() {
        return;
    }
    let text_y = y + (line_height + font_size * 0.72) * 0.5;
    if tokens.is_empty() {
        let display = if line.contains('\t') {
            line.replace('\t', "    ")
        } else {
            line.to_string()
        };
        canvas.draw_text_styled(
            display,
            tpt(base_x, text_y),
            font_size,
            default_color.into(),
            None,
            Some(line_height),
            TextOverflowMode::Clip,
            TextHorizontalAlign::Left,
            code_family,
            FontStyle::Normal,
            400,
            None,
            true,
        );
        return;
    }

    let mut cursor_x = base_x;
    for token in tokens {
        let Some(slice) = line.get(token.range.clone()) else {
            continue;
        };
        if slice.is_empty() {
            continue;
        }
        let display: Cow<'_, str> = if slice.contains('\t') {
            Cow::Owned(slice.replace('\t', "    "))
        } else {
            Cow::Borrowed(slice)
        };
        let style = if token.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let advance = measure_str(&display, char_w);
        canvas.draw_text_styled(
            display.into_owned(),
            tpt(cursor_x, text_y),
            font_size,
            token.color.into(),
            None,
            Some(line_height),
            TextOverflowMode::Clip,
            TextHorizontalAlign::Left,
            code_family.clone(),
            style,
            token.weight,
            None,
            true,
        );
        cursor_x += advance;
    }
}

/// Paints a single right-aligned monospace line number.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_line_number(
    canvas: &Canvas,
    x: f32,
    width: f32,
    y: f32,
    line_h: f32,
    font_size: f32,
    number: usize,
    color: Color,
    code_family: FontFamily,
) {
    let text_y = y + (line_h + font_size * 0.72) * 0.5;
    canvas.draw_text_styled(
        number.to_string(),
        tpt(x, text_y),
        font_size,
        color.into(),
        Some(width),
        Some(line_h),
        TextOverflowMode::Clip,
        TextHorizontalAlign::Right,
        code_family,
        FontStyle::Normal,
        400,
        None,
        true,
    );
}

pub(crate) fn measure_prefix(line: &str, byte_end: usize, char_w: f32) -> f32 {
    let prefix = line.get(..byte_end).unwrap_or(line);
    measure_str(prefix, char_w)
}

pub(crate) fn measure_str(s: &str, char_w: f32) -> f32 {
    if s.is_ascii() {
        let cols: usize = s
            .bytes()
            .map(|b| if b == b'\t' { 4 } else { 1 })
            .sum();
        return cols as f32 * char_w;
    }
    let cols: f32 = s
        .chars()
        .map(|ch| match ch {
            '\t' => 4.0,
            // Wide CJK / fullwidth characters take roughly 2 monospace cells.
            '\u{1100}'..='\u{115F}'
            | '\u{2E80}'..='\u{A4CF}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{20000}'..='\u{3FFFD}' => 2.0,
            _ => 1.0,
        })
        .sum();
    cols * char_w
}
