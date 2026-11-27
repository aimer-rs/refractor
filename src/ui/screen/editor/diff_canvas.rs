//! High-performance viewport-only [`CanvasPainter`] for side-by-side and unified diff views.
//!
//! Only the lines currently visible in the viewport are painted, and all visible center-gutter
//! cubic bezier connector bands are batched into a single SVG draw call.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use aimer::canvas::{
    Canvas, FontFamily, FontStyle, Rect, TextHorizontalAlign, TextOverflowMode,
};
use aimer::{CanvasPainter, Color, ResolvedSize, SvgDocument, Vec2d};

use refractor_text::diff::{
    FileDiff, HunkKind, PaneRow, SideBySideLayout, UnifiedLayout, UnifiedRow,
};
use refractor_workspace::workspace::diff::DiffViewMode;
use refractor_base::settings::ThemeMode;
use crate::ui::fonts;
use crate::ui::screen::editor::diff_highlight::LineToken;
use crate::ui::screen::editor::diff_selection::{DiffSelection, DiffSide};
use crate::ui::theme::CodeTheme;

/// Width of the center gutter in side-by-side mode: left line numbers + bezier bridge + right line numbers.
pub const SIDE_GUTTER_WIDTH: f32 = 104.0;
const SIDE_LEFT_NUM_WIDTH: f32 = 40.0;
const SIDE_RIGHT_NUM_X: f32 = 64.0;
/// Width of the dual line-number + sign gutter in unified mode.
pub const UNIFIED_GUTTER_WIDTH: f32 = 96.0;
pub(crate) const CODE_PAD_LEFT: f32 = 10.0;
/// JetBrains Mono advance width per em (600 / 1000).
pub(crate) const MONO_ADVANCE_RATIO: f32 = 0.6;
/// Corner radius for text selection rectangles, matching [`super::pane::EditorPane`].
const SELECTION_RADIUS: f32 = 4.0;

#[inline]
fn pt(x: f32, y: f32) -> Vec2d {
    Vec2d { x, y }
}

#[inline]
fn tpt(x: f32, y: f32) -> aimer::cupid::draw_cmd::Vec2d {
    aimer::cupid::draw_cmd::Vec2d { x, y }
}

#[inline]
fn sz(width: f32, height: f32) -> ResolvedSize {
    ResolvedSize { width, height }
}

/// Diff-specific surface tints for dark and light themes.
#[derive(Clone, Copy)]
pub struct DiffColors {
    pub modified_line: Color,
    pub modified_inline: Color,
    pub modified_band: Color,
    pub added_line: Color,
    pub added_inline: Color,
    pub added_band: Color,
    pub deleted_line: Color,
    pub deleted_inline: Color,
    pub deleted_band: Color,
    pub gutter_bg: Color,
    pub collapsed_bg: Color,
}

impl DiffColors {
    pub fn for_theme(mode: ThemeMode, theme: &CodeTheme) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                modified_line: Color::Rgba(58, 114, 186, 56),
                modified_inline: Color::Rgba(86, 158, 240, 102),
                modified_band: Color::Rgba(58, 114, 186, 56),
                added_line: Color::Rgba(64, 154, 92, 58),
                added_inline: Color::Rgba(88, 202, 122, 106),
                added_band: Color::Rgba(64, 154, 92, 58),
                deleted_line: Color::Rgba(200, 76, 96, 56),
                deleted_inline: Color::Rgba(234, 98, 120, 102),
                deleted_band: Color::Rgba(200, 76, 96, 56),
                gutter_bg: theme.editor.blend(theme.bar, 0.12),
                collapsed_bg: theme.divider.with_alpha(0.45),
            },
            ThemeMode::Light => Self {
                modified_line: Color::Rgba(48, 118, 212, 38),
                modified_inline: Color::Rgba(48, 118, 212, 80),
                modified_band: Color::Rgba(48, 118, 212, 38),
                added_line: Color::Rgba(36, 148, 72, 40),
                added_inline: Color::Rgba(36, 148, 72, 84),
                added_band: Color::Rgba(36, 148, 72, 40),
                deleted_line: Color::Rgba(206, 56, 74, 38),
                deleted_inline: Color::Rgba(206, 56, 74, 80),
                deleted_band: Color::Rgba(206, 56, 74, 38),
                gutter_bg: theme.editor.blend(theme.bar, 0.12),
                collapsed_bg: theme.divider.with_alpha(0.6),
            },
        }
    }

    fn line_bg(&self, kind: HunkKind) -> Color {
        match kind {
            HunkKind::Modified => self.modified_line,
            HunkKind::Added => self.added_line,
            HunkKind::Deleted => self.deleted_line,
        }
    }

    fn inline_bg(&self, kind: HunkKind) -> Color {
        match kind {
            HunkKind::Modified => self.modified_inline,
            HunkKind::Added => self.added_inline,
            HunkKind::Deleted => self.deleted_inline,
        }
    }

    fn band_bg(&self, kind: HunkKind) -> Color {
        match kind {
            HunkKind::Modified => self.modified_band,
            HunkKind::Added => self.added_band,
            HunkKind::Deleted => self.deleted_band,
        }
    }
}

/// Shared, pre-computed diff + highlight data passed to [`DiffCanvasPainter`].
pub struct DiffRenderData {
    pub diff: FileDiff,
    pub left_tokens: Vec<Vec<LineToken>>,
    pub right_tokens: Vec<Vec<LineToken>>,
    pub side_by_side: SideBySideLayout,
    pub unified: UnifiedLayout,
    /// Widest line column count on the left side (tabs expanded to 4 spaces).
    pub max_left_cols: usize,
    /// Widest line column count on the right side (tabs expanded to 4 spaces).
    pub max_right_cols: usize,
}

impl DiffRenderData {
    pub fn compute_max_cols(lines: &[String]) -> usize {
        lines
            .iter()
            .map(|line| {
                line.chars()
                    .map(|ch| match ch {
                        '\t' => 4,
                        '\u{1100}'..='\u{115F}'
                        | '\u{2E80}'..='\u{A4CF}'
                        | '\u{AC00}'..='\u{D7A3}'
                        | '\u{F900}'..='\u{FAFF}'
                        | '\u{FE10}'..='\u{FE6F}'
                        | '\u{FF00}'..='\u{FF60}'
                        | '\u{20000}'..='\u{3FFFD}' => 2,
                        _ => 1,
                    })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0)
    }
}

/// Painter for the diff viewport (both side-by-side and unified modes).
pub struct DiffCanvasPainter {
    pub data: Rc<DiffRenderData>,
    pub mode: DiffViewMode,
    pub theme: CodeTheme,
    pub colors: DiffColors,
    pub font_size: f32,
    pub line_height: f32,
    pub scroll_y: f32,
    pub left_scroll_x: f32,
    pub right_scroll_x: f32,
    pub selection: Option<DiffSelection>,
}

/// Lightweight overlay painter that draws only the active hunk's jump highlight at peak opacity
/// so [`aimer::animation::AnimatedPaint`] can pulse its opacity on the compositor without
/// re-recording the diff viewport.
pub struct DiffPulsePainter {
    pub data: Rc<DiffRenderData>,
    pub mode: DiffViewMode,
    pub theme: CodeTheme,
    pub line_height: f32,
    pub scroll_y: f32,
    pub hunk_idx: usize,
}

impl CanvasPainter for DiffPulsePainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        canvas.push_clip(Rect::new(0.0, 0.0, size.width, size.height), [0.0; 4]);
        let line_h = self.line_height;
        match self.mode {
            DiffViewMode::SideBySide => {
                let pane_w = ((size.width - SIDE_GUTTER_WIDTH) * 0.5).floor().max(1.0);
                let gutter_x = pane_w;
                let layout = &self.data.side_by_side;
                let master_row = (self.scroll_y / line_h).max(0.0);
                let (left_top, right_top) = layout.map_scroll(master_row);
                let vw = size.width.round().max(1.0);
                let vh = size.height.round().max(1.0);
                let x1 = gutter_x + SIDE_LEFT_NUM_WIDTH;
                let x2 = gutter_x + SIDE_RIGHT_NUM_X;
                let mx = (x1 + x2) * 0.5;
                if let Some(disp) = layout.hunks.iter().find(|h| h.hunk_idx == self.hunk_idx) {
                    let (ly0, ly1) = if disp.left.is_empty() {
                        let y = ((disp.left.start as f32 - left_top) * line_h).round();
                        (y, y + 2.0)
                    } else {
                        (
                            ((disp.left.start as f32 - left_top) * line_h).round(),
                            ((disp.left.end as f32 - left_top) * line_h).round(),
                        )
                    };
                    let (ry0, ry1) = if disp.right.is_empty() {
                        let y = ((disp.right.start as f32 - right_top) * line_h).round();
                        (y, y + 2.0)
                    } else {
                        (
                            ((disp.right.start as f32 - right_top) * line_h).round(),
                            ((disp.right.end as f32 - right_top) * line_h).round(),
                        )
                    };
                    if !(ly1 < -4.0 && ry1 < -4.0) && !(ly0 > vh + 4.0 && ry0 > vh + 4.0) {
                        let (mr, mg, mb, _) = self.theme.marker.to_rgba();
                        let d = format!(
                            "M 0,{ly0:.2} L {x1:.2},{ly0:.2} C {mx:.2},{ly0:.2} {mx:.2},{ry0:.2} {x2:.2},{ry0:.2} L {vw:.2},{ry0:.2} L {vw:.2},{ry1:.2} L {x2:.2},{ry1:.2} C {mx:.2},{ry1:.2} {mx:.2},{ly1:.2} {x1:.2},{ly1:.2} L 0,{ly1:.2} Z"
                        );
                        let svg = format!(
                            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{vw}\" height=\"{vh}\" viewBox=\"0 0 {vw} {vh}\" preserveAspectRatio=\"none\"><path d=\"{d}\" fill=\"#{mr:02x}{mg:02x}{mb:02x}\" fill-opacity=\"0.280\"/></svg>"
                        );
                        if let Ok(doc) = SvgDocument::from_svg(svg.as_bytes()) {
                            canvas.draw_svg(
                                Arc::clone(doc.scene()),
                                Rect::new(0.0, 0.0, vw, vh),
                                Arc::from([]),
                            );
                        }
                    }
                }
            }
            DiffViewMode::Unified => {
                let rows = &self.data.unified.rows;
                let top_row = (self.scroll_y / line_h).max(0.0);
                let first = (top_row.floor() as usize).min(rows.len());
                let visible = (size.height / line_h).ceil() as usize + 2;
                let last = (first + visible).min(rows.len());
                let mut r = first;
                while r < last {
                    let matches_hunk = matches!(
                        rows[r],
                        UnifiedRow::Deleted { hunk_idx, .. } | UnifiedRow::Added { hunk_idx, .. }
                            if hunk_idx == self.hunk_idx
                    );
                    if !matches_hunk {
                        r += 1;
                        continue;
                    }
                    let start = r;
                    while r < last
                        && matches!(
                            rows[r],
                            UnifiedRow::Deleted { hunk_idx, .. }
                                | UnifiedRow::Added { hunk_idx, .. }
                                if hunk_idx == self.hunk_idx
                        )
                    {
                        r += 1;
                    }
                    let y0 = (start as f32 - top_row) * line_h;
                    let y1 = (r as f32 - top_row) * line_h;
                    canvas.fill_color_rect(
                        pt(0.0, y0),
                        sz(size.width, y1 - y0),
                        self.theme.marker.with_alpha(0.28),
                    );
                }
            }
        }
        canvas.pop_clip();
    }
}

impl CanvasPainter for DiffCanvasPainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        // Clip the entire diff viewport so partially scrolled lines or bezier connectors can
        // never leak into the sub-header or adjacent UI containers.
        canvas.push_clip(Rect::new(0.0, 0.0, size.width, size.height), [0.0; 4]);

        let code_family = fonts::code_family();
        let ui_family = fonts::ui_family();
        let char_w = self.font_size * MONO_ADVANCE_RATIO;

        match self.mode {
            DiffViewMode::SideBySide => {
                self.paint_side_by_side(canvas, size, code_family, ui_family, char_w);
            }
            DiffViewMode::Unified => {
                self.paint_unified(canvas, size, code_family, ui_family, char_w);
            }
        }

        canvas.pop_clip();
    }
}

impl DiffCanvasPainter {
    fn paint_side_by_side(
        &self,
        canvas: &Canvas,
        size: ResolvedSize,
        code_family: FontFamily,
        ui_family: FontFamily,
        char_w: f32,
    ) {
        let pane_w = ((size.width - SIDE_GUTTER_WIDTH) * 0.5).floor().max(1.0);
        let gutter_x = pane_w;
        let right_x = pane_w + SIDE_GUTTER_WIDTH;
        let right_w = (size.width - right_x).max(1.0);
        let line_h = self.line_height;

        let layout = &self.data.side_by_side;
        let master_row = (self.scroll_y / line_h).max(0.0);
        let (left_top, right_top) = layout.map_scroll(master_row);

        // 1. Center gutter background + subtle border rules.
        canvas.fill_color_rect(
            pt(gutter_x, 0.0),
            sz(SIDE_GUTTER_WIDTH, size.height),
            self.colors.gutter_bg,
        );
        canvas.fill_color_rect(
            pt(gutter_x, 0.0),
            sz(1.0, size.height),
            self.theme.divider,
        );
        canvas.fill_color_rect(
            pt(right_x - 1.0, 0.0),
            sz(1.0, size.height),
            self.theme.divider,
        );

        // 2. Unified full-width hunk bands (left pane + center gutter bezier + right pane) drawn as
        // one continuous SVG path per hunk so there is mathematically zero seam or thickness jump
        // at the gutter boundaries.
        self.paint_side_hunk_bands(
            canvas,
            gutter_x,
            size.width,
            size.height,
            left_top,
            right_top,
        );

        // 3. Left pane code lines.
        canvas.push_clip(Rect::new(0.0, 0.0, pane_w, size.height), [0.0; 4]);
        self.paint_side_pane(
            canvas,
            &layout.left_rows,
            true,
            0.0,
            pane_w,
            size.height,
            left_top,
            self.left_scroll_x,
            code_family,
            ui_family,
            char_w,
        );
        canvas.pop_clip();

        // 4. Right pane code lines.
        canvas.push_clip(Rect::new(right_x, 0.0, right_w, size.height), [0.0; 4]);
        self.paint_side_pane(
            canvas,
            &layout.right_rows,
            false,
            right_x,
            right_w,
            size.height,
            right_top,
            self.right_scroll_x,
            code_family,
            ui_family,
            char_w,
        );
        canvas.pop_clip();

        // 5. Left & right line numbers on top of the gutter connector bands (clipped to gutter).
        canvas.push_clip(
            Rect::new(gutter_x, 0.0, SIDE_GUTTER_WIDTH, size.height),
            [0.0; 4],
        );
        self.paint_side_line_numbers(
            canvas,
            &layout.left_rows,
            true,
            gutter_x,
            SIDE_LEFT_NUM_WIDTH - 8.0,
            size.height,
            left_top,
            code_family,
        );
        self.paint_side_line_numbers(
            canvas,
            &layout.right_rows,
            false,
            gutter_x + SIDE_RIGHT_NUM_X,
            (SIDE_GUTTER_WIDTH - SIDE_RIGHT_NUM_X) - 8.0,
            size.height,
            right_top,
            code_family,
        );
        canvas.pop_clip();
    }

    /// Paints every visible side-by-side hunk (left pane block/hairline, center gutter bezier
    /// bridge, and right pane block/hairline) as a single continuous full-width SVG path so
    /// pane-to-gutter transitions are 100% seamless with zero subpixel step.
    fn paint_side_hunk_bands(
        &self,
        canvas: &Canvas,
        gutter_x: f32,
        viewport_w: f32,
        viewport_h: f32,
        left_top: f32,
        right_top: f32,
    ) {
        let layout = &self.data.side_by_side;
        let line_h = self.line_height;
        let mut svg_paths = String::new();
        let vw = viewport_w.round().max(1.0);
        let vh = viewport_h.round().max(1.0);
        let x1 = gutter_x + SIDE_LEFT_NUM_WIDTH;
        let x2 = gutter_x + SIDE_RIGHT_NUM_X;
        let mx = (x1 + x2) * 0.5;

        for disp in &layout.hunks {
            let hunk = &self.data.diff.hunks[disp.hunk_idx];
            let (ly0, ly1) = if disp.left.is_empty() {
                let y = ((disp.left.start as f32 - left_top) * line_h).round();
                (y, y + 2.0)
            } else {
                (
                    ((disp.left.start as f32 - left_top) * line_h).round(),
                    ((disp.left.end as f32 - left_top) * line_h).round(),
                )
            };
            let (ry0, ry1) = if disp.right.is_empty() {
                let y = ((disp.right.start as f32 - right_top) * line_h).round();
                (y, y + 2.0)
            } else {
                (
                    ((disp.right.start as f32 - right_top) * line_h).round(),
                    ((disp.right.end as f32 - right_top) * line_h).round(),
                )
            };

            if ly1 < -4.0 && ry1 < -4.0 {
                continue;
            }
            if ly0 > vh + 4.0 && ry0 > vh + 4.0 {
                break;
            }

            let d = format!(
                "M 0,{ly0:.2} L {x1:.2},{ly0:.2} C {mx:.2},{ly0:.2} {mx:.2},{ry0:.2} {x2:.2},{ry0:.2} L {vw:.2},{ry0:.2} L {vw:.2},{ry1:.2} L {x2:.2},{ry1:.2} C {mx:.2},{ry1:.2} {mx:.2},{ly1:.2} {x1:.2},{ly1:.2} L 0,{ly1:.2} Z"
            );

            let color = self.colors.band_bg(hunk.kind);
            let (r, g, b, a) = color.to_rgba();
            let alpha = f32::from(a) / 255.0;
            svg_paths.push_str(&format!(
                "<path d=\"{d}\" fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{alpha:.3}\"/>"
            ));
        }

        if !svg_paths.is_empty() {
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
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_side_pane(
        &self,
        canvas: &Canvas,
        rows: &[PaneRow],
        is_left: bool,
        pane_x: f32,
        pane_w: f32,
        viewport_h: f32,
        top_row: f32,
        scroll_x: f32,
        code_family: FontFamily,
        ui_family: FontFamily,
        char_w: f32,
    ) {
        if rows.is_empty() {
            return;
        }
        let line_h = self.line_height;
        let first = (top_row.floor() as isize).max(0) as usize;
        let visible_count = (viewport_h / line_h).ceil() as usize + 2;
        let last = (first + visible_count).min(rows.len());

        for (row_idx, row) in rows.iter().enumerate().take(last).skip(first) {
            let y = (row_idx as f32 - top_row) * line_h;
            match *row {
                PaneRow::Line(line_idx) => {
                    let (line_text, tokens, hunk_opt, inline_ranges) = if is_left {
                        (
                            self.data.diff.left_lines[line_idx].as_str(),
                            &self.data.left_tokens[line_idx],
                            self.data.diff.left_line_hunk[line_idx],
                            self.data.diff.left_inline_for(line_idx),
                        )
                    } else {
                        (
                            self.data.diff.right_lines[line_idx].as_str(),
                            &self.data.right_tokens[line_idx],
                            self.data.diff.right_line_hunk[line_idx],
                            self.data.diff.right_inline_for(line_idx),
                        )
                    };

                    if let Some(hunk_idx) = hunk_opt
                        && !inline_ranges.is_empty()
                    {
                        let kind = self.data.diff.hunks[hunk_idx].kind;
                        self.paint_inline_highlights(
                            canvas,
                            line_text,
                            inline_ranges,
                            pane_x + CODE_PAD_LEFT - scroll_x,
                            y,
                            self.colors.inline_bg(kind),
                            char_w,
                        );
                    }

                    let side = if is_left {
                        DiffSide::Left
                    } else {
                        DiffSide::Right
                    };
                    self.paint_row_selection(
                        canvas,
                        side,
                        row_idx,
                        line_text,
                        pane_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        char_w,
                    );

                    self.paint_code_line(
                        canvas,
                        line_text,
                        tokens,
                        pane_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        code_family,
                        char_w,
                    );
                }
                PaneRow::Collapsed { hidden_count, .. } => {
                    self.paint_collapsed_row(
                        canvas,
                        pane_x,
                        y,
                        pane_w,
                        hidden_count,
                        ui_family,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_side_line_numbers(
        &self,
        canvas: &Canvas,
        rows: &[PaneRow],
        is_left: bool,
        col_x: f32,
        col_w: f32,
        viewport_h: f32,
        top_row: f32,
        code_family: FontFamily,
    ) {
        if rows.is_empty() {
            return;
        }
        let line_h = self.line_height;
        let first = (top_row.floor() as isize).max(0) as usize;
        let visible_count = (viewport_h / line_h).ceil() as usize + 2;
        let last = (first + visible_count).min(rows.len());
        let num_size = (self.font_size - 1.5).max(10.0);
        let text_y_pad = (line_h + num_size * 0.72) * 0.5;

        for (row_idx, row) in rows.iter().enumerate().take(last).skip(first) {
            if let PaneRow::Line(line_idx) = *row {
                let y = (row_idx as f32 - top_row) * line_h + text_y_pad;
                let hunk_opt = if is_left {
                    self.data.diff.left_line_hunk[line_idx]
                } else {
                    self.data.diff.right_line_hunk[line_idx]
                };
                let color = if hunk_opt.is_some() {
                    self.theme.line_number_active
                } else {
                    self.theme.line_number
                };
                canvas.draw_text_styled(
                    (line_idx + 1).to_string(),
                    tpt(col_x, y),
                    num_size,
                    color.into(),
                    Some(col_w),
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
        }
    }

    fn paint_unified(
        &self,
        canvas: &Canvas,
        size: ResolvedSize,
        code_family: FontFamily,
        ui_family: FontFamily,
        char_w: f32,
    ) {
        let rows = &self.data.unified.rows;
        let line_h = self.line_height;
        let top_row = (self.scroll_y / line_h).max(0.0);
        let code_x = UNIFIED_GUTTER_WIDTH;
        let code_w = (size.width - code_x).max(1.0);

        // Gutter background + divider.
        canvas.fill_color_rect(
            pt(0.0, 0.0),
            sz(UNIFIED_GUTTER_WIDTH, size.height),
            self.colors.gutter_bg,
        );
        canvas.fill_color_rect(
            pt(UNIFIED_GUTTER_WIDTH - 1.0, 0.0),
            sz(1.0, size.height),
            self.theme.divider,
        );

        if rows.is_empty() {
            return;
        }

        let first = (top_row.floor() as isize).max(0) as usize;
        let visible_count = (size.height / line_h).ceil() as usize + 2;
        let last = (first + visible_count).min(rows.len());
        let num_size = (self.font_size - 1.5).max(10.0);
        let num_y_pad = (line_h + num_size * 0.72) * 0.5;

        // Pass 1a: coalesced contiguous Deleted / Added background blocks (zero 1px seams).
        let mut r = first;
        while r < last {
            let run_kind = match rows[r] {
                UnifiedRow::Deleted { hunk_idx, .. } => Some((HunkKind::Deleted, hunk_idx)),
                UnifiedRow::Added { hunk_idx, .. } => Some((HunkKind::Added, hunk_idx)),
                _ => None,
            };
            let Some((kind, hunk_idx)) = run_kind else {
                r += 1;
                continue;
            };
            let start = r;
            r += 1;
            while r < last {
                let same = match (kind, rows[r]) {
                    (HunkKind::Deleted, UnifiedRow::Deleted { hunk_idx: h, .. }) => h == hunk_idx,
                    (HunkKind::Added, UnifiedRow::Added { hunk_idx: h, .. }) => h == hunk_idx,
                    _ => false,
                };
                if same {
                    r += 1;
                } else {
                    break;
                }
            }
            let y0 = (start as f32 - top_row) * line_h;
            let y1 = (r as f32 - top_row) * line_h;
            canvas.fill_color_rect(pt(0.0, y0), sz(size.width, y1 - y0), self.colors.line_bg(kind));
        }

        // Pass 1b: gutter numbers, signs, and collapsed banners.
        for (row_idx, row) in rows.iter().enumerate().take(last).skip(first) {
            let y = (row_idx as f32 - top_row) * line_h;
            match *row {
                UnifiedRow::Context {
                    left_line,
                    right_line,
                } => {
                    draw_unified_num(canvas, 4.0, 34.0, y + num_y_pad, line_h, num_size, left_line + 1, self.theme.line_number, code_family);
                    draw_unified_num(canvas, 40.0, 34.0, y + num_y_pad, line_h, num_size, right_line + 1, self.theme.line_number, code_family);
                }
                UnifiedRow::Deleted { left_line, .. } => {
                    draw_unified_num(canvas, 4.0, 34.0, y + num_y_pad, line_h, num_size, left_line + 1, self.theme.line_number_active, code_family);
                    draw_unified_sign(canvas, 78.0, y + num_y_pad, line_h, num_size, "-", self.theme.deleted, code_family);
                }
                UnifiedRow::Added { right_line, .. } => {
                    draw_unified_num(canvas, 40.0, 34.0, y + num_y_pad, line_h, num_size, right_line + 1, self.theme.line_number_active, code_family);
                    draw_unified_sign(canvas, 78.0, y + num_y_pad, line_h, num_size, "+", self.theme.success, code_family);
                }
                UnifiedRow::Collapsed { hidden_count, .. } => {
                    self.paint_collapsed_row(
                        canvas,
                        0.0,
                        y,
                        size.width,
                        hidden_count,
                        ui_family,
                    );
                }
            }
        }

        // Pass 2: code lines clipped once to the code column.
        let scroll_x = self.left_scroll_x;
        canvas.push_clip(Rect::new(code_x, 0.0, code_w, size.height), [0.0; 4]);
        for (row_idx, row) in rows.iter().enumerate().take(last).skip(first) {
            let y = (row_idx as f32 - top_row) * line_h;
            match *row {
                UnifiedRow::Context { right_line, .. } => {
                    let line = &self.data.diff.right_lines[right_line];
                    self.paint_row_selection(
                        canvas,
                        DiffSide::Unified,
                        row_idx,
                        line,
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        char_w,
                    );
                    self.paint_code_line(
                        canvas,
                        line,
                        &self.data.right_tokens[right_line],
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        code_family,
                        char_w,
                    );
                }
                UnifiedRow::Deleted { left_line, .. } => {
                    let line = &self.data.diff.left_lines[left_line];
                    let inline = self.data.diff.left_inline_for(left_line);
                    if !inline.is_empty() {
                        self.paint_inline_highlights(
                            canvas,
                            line,
                            inline,
                            code_x + CODE_PAD_LEFT - scroll_x,
                            y,
                            self.colors.deleted_inline,
                            char_w,
                        );
                    }
                    self.paint_row_selection(
                        canvas,
                        DiffSide::Unified,
                        row_idx,
                        line,
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        char_w,
                    );
                    self.paint_code_line(
                        canvas,
                        line,
                        &self.data.left_tokens[left_line],
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        code_family,
                        char_w,
                    );
                }
                UnifiedRow::Added { right_line, .. } => {
                    let line = &self.data.diff.right_lines[right_line];
                    let inline = self.data.diff.right_inline_for(right_line);
                    if !inline.is_empty() {
                        self.paint_inline_highlights(
                            canvas,
                            line,
                            inline,
                            code_x + CODE_PAD_LEFT - scroll_x,
                            y,
                            self.colors.added_inline,
                            char_w,
                        );
                    }
                    self.paint_row_selection(
                        canvas,
                        DiffSide::Unified,
                        row_idx,
                        line,
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        char_w,
                    );
                    self.paint_code_line(
                        canvas,
                        line,
                        &self.data.right_tokens[right_line],
                        code_x + CODE_PAD_LEFT - scroll_x,
                        y,
                        code_family,
                        char_w,
                    );
                }
                UnifiedRow::Collapsed { .. } => {}
            }
        }
        canvas.pop_clip();
    }

    /// Paints the active text selection rectangle with rounded outer corners (matching
    /// `EditorPane::SELECTION_RADIUS`), or a collapsed caret bar on single click.
    #[allow(clippy::too_many_arguments)]
    fn paint_row_selection(
        &self,
        canvas: &Canvas,
        side: DiffSide,
        row_idx: usize,
        line: &str,
        base_x: f32,
        y: f32,
        char_w: f32,
    ) {
        let Some(sel) = self.selection else {
            return;
        };
        if sel.side != side {
            return;
        }
        let (start, end) = sel.ordered();
        if row_idx < start.row || row_idx > end.row {
            return;
        }
        if sel.is_empty() {
            let byte = start.byte.min(line.len());
            let x = base_x + measure_prefix(line, byte, char_w);
            canvas.fill_color_rect(
                pt(x, y + 2.0),
                sz(1.5, (self.line_height - 4.0).max(2.0)),
                self.theme.marker,
            );
            return;
        }
        let Some((x0, x1)) = self.selection_span_x(side, row_idx, line, base_x, char_w, start, end)
        else {
            return;
        };

        let r = SELECTION_RADIUS;
        let prev_span = row_idx.checked_sub(1).and_then(|prev| {
            let prev_line = crate::ui::screen::editor::diff_selection::row_text(&self.data, side, prev)?;
            self.selection_span_x(side, prev, prev_line, base_x, char_w, start, end)
        });
        let next_span = crate::ui::screen::editor::diff_selection::row_text(&self.data, side, row_idx + 1)
            .and_then(|next_line| {
                self.selection_span_x(side, row_idx + 1, next_line, base_x, char_w, start, end)
            });

        let tl = match prev_span {
            None => r,
            Some((px0, _)) if x0 < px0 - 0.5 => r,
            _ => 0.0,
        };
        let tr = match prev_span {
            None => r,
            Some((_, px1)) if x1 > px1 + 0.5 => r,
            _ => 0.0,
        };
        let bl = match next_span {
            None => r,
            Some((nx0, _)) if x0 < nx0 - 0.5 => r,
            _ => 0.0,
        };
        let br = match next_span {
            None => r,
            Some((_, nx1)) if x1 > nx1 + 0.5 => r,
            _ => 0.0,
        };

        let y0 = y.round();
        let y1 = (y + self.line_height).round();
        canvas.fill_rect_styled(
            Rect::new(x0, y0, x1 - x0, (y1 - y0).max(1.0)),
            self.theme.selection.with_alpha(0.13).into(),
            [tl, tr, br, bl],
            [0.0; 4],
            Color::Transparent.into(),
            [0.0; 4],
            Color::Transparent.into(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn selection_span_x(
        &self,
        _side: DiffSide,
        row_idx: usize,
        line: &str,
        base_x: f32,
        char_w: f32,
        start: crate::ui::screen::editor::diff_selection::DiffPos,
        end: crate::ui::screen::editor::diff_selection::DiffPos,
    ) -> Option<(f32, f32)> {
        if row_idx < start.row || row_idx > end.row {
            return None;
        }
        let s_byte = if row_idx == start.row {
            start.byte.min(line.len())
        } else {
            0
        };
        let e_byte = if row_idx == end.row {
            end.byte.min(line.len())
        } else {
            line.len()
        };
        let x0 = base_x + measure_prefix(line, s_byte, char_w);
        let mut x1 = base_x + measure_prefix(line, e_byte, char_w);
        if row_idx < end.row {
            x1 += char_w;
        }
        (x1 > x0).then_some((x0, x1))
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_inline_highlights(
        &self,
        canvas: &Canvas,
        line: &str,
        ranges: &[Range<usize>],
        base_x: f32,
        y: f32,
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
                sz(w, (self.line_height - 2.0).max(2.0)),
                color,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_code_line(
        &self,
        canvas: &Canvas,
        line: &str,
        tokens: &[LineToken],
        base_x: f32,
        y: f32,
        code_family: FontFamily,
        char_w: f32,
    ) {
        if line.is_empty() {
            return;
        }
        let text_y = y + (self.line_height + self.font_size * 0.72) * 0.5;
        let mut cursor_x = base_x;

        for token in tokens {
            let Some(slice) = line.get(token.range.clone()) else {
                continue;
            };
            if slice.is_empty() {
                continue;
            }
            // Expand tabs cleanly to 4 spaces for consistent monospace alignment.
            let display: std::borrow::Cow<'_, str> = if slice.contains('\t') {
                std::borrow::Cow::Owned(slice.replace('\t', "    "))
            } else {
                std::borrow::Cow::Borrowed(slice)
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
                self.font_size,
                token.color.into(),
                None,
                Some(self.line_height),
                TextOverflowMode::Clip,
                TextHorizontalAlign::Left,
                code_family,
                style,
                token.weight,
                None,
                true,
            );
            cursor_x += advance;
        }
    }

    fn paint_collapsed_row(
        &self,
        canvas: &Canvas,
        x: f32,
        y: f32,
        width: f32,
        hidden_count: usize,
        ui_family: FontFamily,
    ) {
        canvas.fill_color_rect(
            pt(x, y),
            sz(width, self.line_height),
            self.colors.collapsed_bg,
        );
        let label = format!("··· {hidden_count} unchanged lines (click to expand) ···");
        let text_size = 11.5;
        let text_y = y + (self.line_height + text_size * 0.72) * 0.5;
        canvas.draw_text_styled(
            label,
            tpt(x, text_y),
            text_size,
            self.theme.muted.into(),
            Some(width),
            Some(self.line_height),
            TextOverflowMode::Ellipsis,
            TextHorizontalAlign::Center,
            ui_family,
            FontStyle::Normal,
            500,
            None,
            true,
        );
    }
}

fn measure_prefix(line: &str, byte_end: usize, char_w: f32) -> f32 {
    measure_str(&line[..byte_end], char_w)
}

fn measure_str(s: &str, char_w: f32) -> f32 {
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

#[allow(clippy::too_many_arguments)]
fn draw_unified_num(
    canvas: &Canvas,
    x: f32,
    w: f32,
    y: f32,
    line_h: f32,
    font_size: f32,
    number: usize,
    color: Color,
    code_family: FontFamily,
) {
    canvas.draw_text_styled(
        number.to_string(),
        tpt(x, y),
        font_size,
        color.into(),
        Some(w),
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

#[allow(clippy::too_many_arguments)]
fn draw_unified_sign(
    canvas: &Canvas,
    x: f32,
    y: f32,
    line_h: f32,
    font_size: f32,
    sign: &str,
    color: Color,
    code_family: FontFamily,
) {
    canvas.draw_text_styled(
        sign,
        tpt(x, y),
        font_size,
        color.into(),
        Some(14.0),
        Some(line_h),
        TextOverflowMode::Clip,
        TextHorizontalAlign::Center,
        code_family,
        FontStyle::Normal,
        700,
        None,
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_max_cols_counts_tabs_and_wide_cjk_chars() {
        let lines = vec![
            "\tlet s = \"世界你好\";".to_string(),
        ];
        // Tab = 4, `let s = "` = 9, 4 CJK chars = 8, `";` = 2 => 23 columns.
        assert_eq!(DiffRenderData::compute_max_cols(&lines), 23);
    }
}
