//! Viewport-only [`CanvasPainter`] implementations for the 3-pane merge conflict resolver:
//! read-only `Ours` / `Theirs` code panes, interactive bezier bridge gutters with per-region
//! accept/append/revert buttons, and background region shading behind the editable `Result` pane.

use std::cell::RefCell;
use std::rc::Rc;

use aimer::canvas::{Canvas, FontStyle, Rect, TextHorizontalAlign, TextOverflowMode};
use aimer::{CanvasPainter, Color, ResolvedSize, ScrollController};

use crate::fonts;
use crate::screen::editor::diff_canvas::{
    CODE_PAD_LEFT, DiffColors, MONO_ADVANCE_RATIO, SIDE_GUTTER_WIDTH,
};
use crate::screen::editor::diff_highlight::LineToken;
use crate::screen::editor::diff_paint::{
    append_colored_path, draw_line_number, draw_svg_paths, paint_code_line,
    paint_inline_highlights, pt, span_y, sz, tpt,
};
use crate::theme::CodeTheme;
use refractor_base::settings::ThemeMode;
use refractor_text::merge::{MergeModel, MergeRegion, MergeRegionKind, ResolutionState};

/// Width of the unified Left-to-Center bridge gutter (`40px` Ours line# + `24px` bezier + `40px`
/// Result line#), matching [`SIDE_GUTTER_WIDTH`] from the Diff viewer identically.
pub const MERGE_LEFT_GUTTER_WIDTH: f32 = SIDE_GUTTER_WIDTH;
/// Width of the Right-to-Center bridge gutter (`24px` bezier + `40px` Theirs line#).
pub const MERGE_RIGHT_GUTTER_WIDTH: f32 = 64.0;
/// Width of each line-number column inside the bridge gutters.
pub const MERGE_LINE_NUM_WIDTH: f32 = 40.0;

const ACTION_BTN_W: f32 = 18.0;
const ACTION_BTN_GAP: f32 = 2.0;
const ACTION_RIGHT_PAD: f32 = 6.0;

/// Where the `Result` pane is scrolled to, vertically, in logical pixels.
///
/// The `Result` pane scrolls on its own: its offset moves in the frame of the wheel event, while
/// a value copied into the view's state reaches the painters a frame later, and for that frame the
/// bands and bridges lag behind the text they belong to. A painter runs in the frame it draws, so
/// it asks the scroller itself and keeps `recorded` only for a scroller that is not attached yet.
pub fn result_scroll_y(live: &ScrollController, recorded: f32) -> f32 {
    if live.is_attached() {
        live.offset().y.max(0.0)
    } else {
        recorded
    }
}

/// Where the `Result` pane is scrolled to, sideways, in logical pixels; see [`result_scroll_y`].
pub fn result_scroll_x(live: &ScrollController, recorded: f32) -> f32 {
    if live.is_attached() {
        live.offset().x.max(0.0)
    } else {
        recorded
    }
}

/// Which side of the 3-pane merge view a gutter or side pane belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterSide {
    Left,
    Right,
}

/// Clickable per-region action inside a merge bridge gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterAction {
    /// Apply this side's lines (`>>` from Left, `<<` from Right) into the Result pane.
    Accept,
    /// Apply both sides (`Ours` + `Theirs` from Left `+`, `Theirs` + `Ours` from Right `+`).
    AcceptBoth,
    /// Revert this region back to `base` (or empty if no base).
    Revert,
}

/// Theme-aware surface colors for the 3-pane conflict resolver, sharing the exact palette of
/// [`DiffColors`] so diff and conflict highlights look identical across both views.
#[derive(Clone, Copy)]
pub struct MergeColors {
    pub diff: DiffColors,
    pub resolved_line: Color,
    pub resolved_band: Color,
}

impl MergeColors {
    pub fn for_theme(mode: ThemeMode, theme: &CodeTheme) -> Self {
        let diff = DiffColors::for_theme(mode, theme);
        let (r, g, b, a) = diff.added_line.to_rgba();
        let resolved = Color::Rgba(r, g, b, (a / 2).max(16));
        Self {
            diff,
            resolved_line: resolved,
            resolved_band: resolved,
        }
    }

    pub fn gutter_bg(&self) -> Color {
        self.diff.gutter_bg
    }

    pub fn line_bg(&self, region: &MergeRegion) -> Option<Color> {
        match region.kind {
            MergeRegionKind::Unchanged => None,
            MergeRegionKind::Conflict => {
                if region.state == ResolutionState::Unresolved {
                    Some(self.diff.deleted_line)
                } else {
                    Some(self.resolved_line)
                }
            }
            MergeRegionKind::LeftOnly => Some(self.diff.modified_line),
            MergeRegionKind::RightOnly => Some(self.diff.added_line),
            MergeRegionKind::BothSame => Some(self.resolved_line),
        }
    }

    pub fn inline_bg(&self, region: &MergeRegion) -> Option<Color> {
        match region.kind {
            MergeRegionKind::Unchanged => None,
            MergeRegionKind::Conflict => {
                if region.state == ResolutionState::Unresolved {
                    Some(self.diff.deleted_inline)
                } else {
                    Some(self.diff.added_inline)
                }
            }
            MergeRegionKind::LeftOnly => Some(self.diff.modified_inline),
            MergeRegionKind::RightOnly => Some(self.diff.added_inline),
            MergeRegionKind::BothSame => Some(self.diff.added_inline),
        }
    }

    pub fn band_bg(&self, region: &MergeRegion) -> Option<Color> {
        match region.kind {
            MergeRegionKind::Unchanged => None,
            MergeRegionKind::Conflict => {
                if region.state == ResolutionState::Unresolved {
                    Some(self.diff.deleted_band)
                } else {
                    Some(self.resolved_band)
                }
            }
            MergeRegionKind::LeftOnly => Some(self.diff.modified_band),
            MergeRegionKind::RightOnly => Some(self.diff.added_band),
            MergeRegionKind::BothSame => Some(self.resolved_band),
        }
    }
}

/// Actions offered in a gutter for `region` on `side`.
pub fn gutter_actions_for(side: GutterSide, region: &MergeRegion) -> [Option<GutterAction>; 2] {
    match region.kind {
        MergeRegionKind::Unchanged => [None, None],
        MergeRegionKind::Conflict => {
            if region.state == ResolutionState::Unresolved {
                [Some(GutterAction::Accept), Some(GutterAction::AcceptBoth)]
            } else {
                [Some(GutterAction::Accept), Some(GutterAction::Revert)]
            }
        }
        MergeRegionKind::LeftOnly => match side {
            GutterSide::Left => [Some(GutterAction::Accept), Some(GutterAction::Revert)],
            GutterSide::Right => [None, None],
        },
        MergeRegionKind::RightOnly => match side {
            GutterSide::Right => [Some(GutterAction::Accept), Some(GutterAction::Revert)],
            GutterSide::Left => [None, None],
        },
        MergeRegionKind::BothSame => [None, None],
    }
}

/// Computes the hit rectangles of the floating inline action glyphs on top of the colored
/// highlight band at the right edge of a side pane (`Ours` or `Theirs`).
fn pane_action_rects(
    side: GutterSide,
    region: &MergeRegion,
    pane_width: f32,
    outer_top_row: f32,
    line_height: f32,
) -> Vec<(GutterAction, Rect)> {
    let actions = gutter_actions_for(side, region);
    let outer_start = match side {
        GutterSide::Left => region.ours_range.start,
        GutterSide::Right => region.theirs_range.start,
    };
    let y = ((outer_start as f32 - outer_top_row) * line_height).round();
    let total_count = actions.iter().flatten().count();
    if total_count == 0 {
        return Vec::new();
    }
    let total_w = total_count as f32 * ACTION_BTN_W
        + (total_count.saturating_sub(1)) as f32 * ACTION_BTN_GAP;
    let start_x = (pane_width - total_w - ACTION_RIGHT_PAD).max(4.0).floor();
    let mut out = Vec::with_capacity(total_count);
    let mut x = start_x;
    for action in actions.into_iter().flatten() {
        out.push((action, Rect::new(x, y, ACTION_BTN_W, line_height)));
        x += ACTION_BTN_W + ACTION_BTN_GAP;
    }
    out
}

/// Hit-tests a pointer coordinate `(local_x, local_y)` against the floating inline action glyphs
/// drawn on top of a side pane's colored highlights.
pub fn hit_test_pane_actions(
    model: &MergeModel,
    side: GutterSide,
    pane_width: f32,
    scroll_result_y: f32,
    line_height: f32,
    local_x: f32,
    local_y: f32,
) -> Option<(usize, GutterAction)> {
    let result_top = (scroll_result_y / line_height).max(0.0);
    let (ours_top, theirs_top) = model.map_scroll_from_result(result_top);
    let outer_top = match side {
        GutterSide::Left => ours_top,
        GutterSide::Right => theirs_top,
    };
    for region in &model.regions {
        if !region.is_change() {
            continue;
        }
        for (action, rect) in pane_action_rects(side, region, pane_width, outer_top, line_height) {
            if local_x >= rect.x
                && local_x <= rect.x + rect.width
                && local_y >= rect.y
                && local_y <= rect.y + rect.height
            {
                return Some((region.id, action));
            }
        }
    }
    None
}

/// Viewport-only painter for the read-only `Ours` (left) or `Theirs` (right) code pane.
///
/// Code starts directly at [`CODE_PAD_LEFT`] (line numbers live inside the adjacent bridge
/// gutters), with full-width colored highlight bands, horizontally-scrollable syntax-highlighted
/// code + inline word-level diff highlights, and borderless action glyphs floating on top of the
/// colored highlight (low opacity at rest, full opacity on hover).
pub struct MergeSidePanePainter {
    /// The `Result` pane's scroller, read when painting; see [`result_scroll_y`].
    pub scroll_live: ScrollController,
    pub model: Rc<RefCell<MergeModel>>,
    pub tokens: Rc<Vec<Vec<LineToken>>>,
    pub side: GutterSide,
    pub theme: CodeTheme,
    pub colors: MergeColors,
    pub font_size: f32,
    pub line_height: f32,
    pub scroll_result_y: f32,
    pub scroll_x: f32,
    /// The `Result` pane's sideways scroller, read when painting; see [`result_scroll_x`].
    pub scroll_x_live: ScrollController,
    pub hovered: Option<(GutterSide, usize, GutterAction)>,
}

impl CanvasPainter for MergeSidePanePainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        canvas.push_clip(Rect::new(0.0, 0.0, size.width, size.height), [0.0; 4]);
        canvas.fill_color_rect(pt(0.0, 0.0), size, self.theme.editor);

        let model = self.model.borrow();
        let line_h = self.line_height;
        let result_top = (result_scroll_y(&self.scroll_live, self.scroll_result_y) / line_h).max(0.0);
        let (ours_top, theirs_top) = model.map_scroll_from_result(result_top);
        let (lines, top_row) = match self.side {
            GutterSide::Left => (&model.ours_lines, ours_top),
            GutterSide::Right => (&model.theirs_lines, theirs_top),
        };

        let first = (top_row.floor() as usize).min(lines.len());
        let visible = (size.height / line_h).ceil() as usize + 2;
        let last = (first + visible).min(lines.len());

        // 1. Full-width region highlight bands so colored ribbons flow seamlessly into the bridge,
        // and the inline word-level diff highlights of the visible lines of each region. Both
        // come from the regions that touch the window: no line asks which region it belongs to.
        let code_family = fonts::code_family();
        let char_w = self.font_size * MONO_ADVANCE_RATIO;
        let code_x = CODE_PAD_LEFT - result_scroll_x(&self.scroll_x_live, self.scroll_x);
        for region in &model.regions {
            let Some(bg) = self.colors.line_bg(region) else {
                continue;
            };
            if (self.side == GutterSide::Left && region.kind == MergeRegionKind::RightOnly)
                || (self.side == GutterSide::Right && region.kind == MergeRegionKind::LeftOnly)
            {
                continue;
            }
            let range = match self.side {
                GutterSide::Left => &region.ours_range,
                GutterSide::Right => &region.theirs_range,
            };
            if range.end < first || range.start > last {
                continue;
            }
            let y0 = ((range.start as f32 - top_row) * line_h).round();
            if range.is_empty() {
                canvas.fill_color_rect(pt(0.0, y0), sz(size.width, 2.0), bg);
                continue;
            }
            let h = (range.len() as f32 * line_h).round();
            canvas.fill_color_rect(pt(0.0, y0), sz(size.width, h), bg);

            let Some(inline_color) = self.colors.inline_bg(region) else {
                continue;
            };
            for line_idx in range.start.max(first)..range.end.min(last) {
                let line = &lines[line_idx];
                let ranges = match self.side {
                    GutterSide::Left => region.ours_inline_for(line_idx),
                    GutterSide::Right => region.theirs_inline_for(line_idx),
                };
                if line.is_empty() || ranges.is_empty() {
                    continue;
                }
                let y = ((line_idx as f32 - top_row) * line_h).round();
                paint_inline_highlights(
                    canvas,
                    line,
                    ranges,
                    code_x,
                    y,
                    line_h,
                    inline_color,
                    char_w,
                );
            }
        }

        // 2. Horizontally-scrollable syntax-highlighted code.
        for line_idx in first..last {
            let line = &lines[line_idx];
            if line.is_empty() {
                continue;
            }
            let y = ((line_idx as f32 - top_row) * line_h).round();
            let line_tokens = self
                .tokens
                .get(line_idx)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            paint_code_line(
                canvas,
                line,
                line_tokens,
                code_x,
                y,
                self.font_size,
                line_h,
                code_family.clone(),
                char_w,
                self.theme.code,
            );
        }

        // 3. Borderless inline action glyphs (`»` / `«`, `+`, `×`) floating on top of the colored
        // highlight at lower resting opacity (0.38) and full opacity (1.0) on hover.
        let ui_family = fonts::ui_family();
        let vh = size.height;
        for region in &model.regions {
            if !region.is_change() {
                continue;
            }
            for (action, rect) in
                pane_action_rects(self.side, region, size.width, top_row, line_h)
            {
                if rect.y + rect.height < -4.0 || rect.y > vh + 4.0 {
                    continue;
                }
                let is_hovered = self.hovered == Some((self.side, region.id, action));
                if is_hovered {
                    canvas.fill_color_rect(
                        pt(rect.x, rect.y + 1.0),
                        sz(rect.width, (rect.height - 2.0).max(2.0)),
                        self.theme.marker.with_alpha(0.32),
                    );
                }
                let fg = if is_hovered {
                    Color::WHITE
                } else if region.is_unresolved_conflict() && action == GutterAction::Accept {
                    self.theme.marker.with_alpha(0.55)
                } else {
                    self.theme.text.with_alpha(0.38)
                };
                let glyph = match (self.side, action) {
                    (GutterSide::Left, GutterAction::Accept) => "\u{00BB}",  // »
                    (GutterSide::Right, GutterAction::Accept) => "\u{00AB}", // «
                    (_, GutterAction::AcceptBoth) => "+",
                    (_, GutterAction::Revert) => "\u{00D7}", // ×
                };
                let glyph_size = 13.0;
                let glyph_y = rect.y + (rect.height + glyph_size * 0.72) * 0.5;
                canvas.draw_text_styled(
                    glyph.to_string(),
                    tpt(rect.x, glyph_y),
                    glyph_size,
                    fg.into(),
                    Some(rect.width),
                    Some(rect.height),
                    TextOverflowMode::Clip,
                    TextHorizontalAlign::Center,
                    ui_family.clone(),
                    FontStyle::Normal,
                    700,
                    None,
                    true,
                );
            }
        }

        canvas.pop_clip();
    }
}

/// Viewport-only painter for each unified bridge gutter:
/// - Left bridge (`104px`, matching Diff View's `SIDE_GUTTER_WIDTH`): `40px` `Ours` line numbers +
///   `24px` cubic bezier + `40px` `Result` line numbers, all inside one seamless gutter.
/// - Right bridge (`64px`): `24px` cubic bezier + `40px` `Theirs` line numbers.
pub struct MergeGutterPainter {
    /// The `Result` pane's scroller, read when painting; see [`result_scroll_y`].
    pub scroll_live: ScrollController,
    pub model: Rc<RefCell<MergeModel>>,
    pub side: GutterSide,
    pub theme: CodeTheme,
    pub colors: MergeColors,
    pub font_size: f32,
    pub line_height: f32,
    pub scroll_result_y: f32,
}

impl CanvasPainter for MergeGutterPainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        canvas.push_clip(Rect::new(0.0, 0.0, size.width, size.height), [0.0; 4]);
        canvas.fill_color_rect(pt(0.0, 0.0), size, self.colors.gutter_bg());
        canvas.fill_color_rect(pt(0.0, 0.0), sz(1.0, size.height), self.theme.divider);
        canvas.fill_color_rect(
            pt(size.width - 1.0, 0.0),
            sz(1.0, size.height),
            self.theme.divider,
        );

        let model = self.model.borrow();
        let line_h = self.line_height;
        let result_top = (result_scroll_y(&self.scroll_live, self.scroll_result_y) / line_h).max(0.0);
        let (ours_top, theirs_top) = model.map_scroll_from_result(result_top);
        let (outer_lines, outer_top) = match self.side {
            GutterSide::Left => (&model.ours_lines, ours_top),
            GutterSide::Right => (&model.theirs_lines, theirs_top),
        };

        let vw = size.width.round().max(1.0);
        let vh = size.height.round().max(1.0);
        let mut svg_paths = String::new();

        // 1. Continuous highlight bands across line-number column(s) + 24px bezier curve.
        for region in &model.regions {
            let Some(band) = self.colors.band_bg(region) else {
                continue;
            };
            let outer_range = match self.side {
                GutterSide::Left => &region.ours_range,
                GutterSide::Right => &region.theirs_range,
            };
            let res_range = &region.result_range;

            let (oy0, oy1) = span_y(outer_range, outer_top, line_h);
            let (ry0, ry1) = span_y(res_range, result_top, line_h);

            if (oy1 < -4.0 && ry1 < -4.0) || (oy0 > vh + 4.0 && ry0 > vh + 4.0) {
                continue;
            }

            match self.side {
                GutterSide::Left => {
                    let bx0 = MERGE_LINE_NUM_WIDTH;
                    let bx1 = (vw - MERGE_LINE_NUM_WIDTH).max(bx0);
                    let mx = (bx0 + bx1) * 0.5;
                    if region.kind == MergeRegionKind::RightOnly {
                        // Right-only change: tint only Result's line-number column (`bx1..vw`).
                        let d = format!(
                            "M {bx1:.2},{ry0:.2} L {vw:.2},{ry0:.2} L {vw:.2},{ry1:.2} L {bx1:.2},{ry1:.2} Z"
                        );
                        append_colored_path(&mut svg_paths, &d, band);
                    } else {
                        let d = format!(
                            "M 0,{oy0:.2} L {bx0:.2},{oy0:.2} C {mx:.2},{oy0:.2} {mx:.2},{ry0:.2} {bx1:.2},{ry0:.2} L {vw:.2},{ry0:.2} L {vw:.2},{ry1:.2} L {bx1:.2},{ry1:.2} C {mx:.2},{ry1:.2} {mx:.2},{oy1:.2} {bx0:.2},{oy1:.2} L 0,{oy1:.2} Z"
                        );
                        append_colored_path(&mut svg_paths, &d, band);
                    }
                }
                GutterSide::Right => {
                    if region.kind == MergeRegionKind::LeftOnly {
                        continue;
                    }
                    let bx0 = 0.0;
                    let bx1 = (vw - MERGE_LINE_NUM_WIDTH).max(0.0);
                    let mx = (bx0 + bx1) * 0.5;
                    let d = format!(
                        "M {bx0:.2},{ry0:.2} C {mx:.2},{ry0:.2} {mx:.2},{oy0:.2} {bx1:.2},{oy0:.2} L {vw:.2},{oy0:.2} L {vw:.2},{oy1:.2} L {bx1:.2},{oy1:.2} C {mx:.2},{oy1:.2} {mx:.2},{ry1:.2} {bx0:.2},{ry1:.2} Z"
                    );
                    append_colored_path(&mut svg_paths, &d, band);
                }
            }
        }

        draw_svg_paths(canvas, vw, vh, &svg_paths);

        // 2. Line numbers drawn on top of the highlight bands.
        let code_family = fonts::code_family();
        let num_size = (self.font_size - 2.0).max(10.0);
        let num_w = (MERGE_LINE_NUM_WIDTH - 8.0).max(1.0);
        let visible = (size.height / line_h).ceil() as usize + 2;

        // Outer pane line numbers (`Ours` on left of Left bridge, `Theirs` on right of Right bridge).
        let outer_num_x = match self.side {
            GutterSide::Left => 0.0,
            GutterSide::Right => (vw - MERGE_LINE_NUM_WIDTH).max(0.0),
        };
        let first = (outer_top.floor() as usize).min(outer_lines.len());
        let last = (first + visible).min(outer_lines.len());
        for line_idx in first..last {
            let y = ((line_idx as f32 - outer_top) * line_h).round();
            draw_line_number(
                canvas,
                outer_num_x,
                num_w,
                y,
                line_h,
                num_size,
                line_idx + 1,
                self.theme.line_number,
                code_family.clone(),
            );
        }

        // Result line numbers on the right side of the unified Left bridge (`64..104px`).
        if self.side == GutterSide::Left {
            let res_num_x = (vw - MERGE_LINE_NUM_WIDTH).max(0.0);
            let res_len = model.result_lines.len().max(1);
            let r_first = (result_top.floor() as usize).min(res_len);
            let r_last = (r_first + visible).min(res_len);
            for line_idx in r_first..r_last {
                let y = ((line_idx as f32 - result_top) * line_h).round();
                draw_line_number(
                    canvas,
                    res_num_x,
                    num_w,
                    y,
                    line_h,
                    num_size,
                    line_idx + 1,
                    self.theme.line_number,
                    code_family.clone(),
                );
            }
        }

        canvas.pop_clip();
    }
}

/// Paints conflict/change line background bands behind the editable center `TextArea`.
pub struct MergeResultBgPainter {
    pub model: Rc<RefCell<MergeModel>>,
    pub theme: CodeTheme,
    pub colors: MergeColors,
    pub line_height: f32,
}

impl CanvasPainter for MergeResultBgPainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        canvas.fill_color_rect(pt(0.0, 0.0), size, self.theme.editor);
        let model = self.model.borrow();
        let line_h = self.line_height;
        for region in &model.regions {
            let Some(bg) = self.colors.line_bg(region) else {
                continue;
            };
            let y0 = (region.result_range.start as f32 * line_h).round();
            if region.result_range.is_empty() {
                canvas.fill_color_rect(pt(0.0, y0), sz(size.width, 2.0), bg);
            } else {
                let h = (region.result_range.len() as f32 * line_h).round();
                canvas.fill_color_rect(pt(0.0, y0), sz(size.width, h), bg);
            }
        }
    }
}

/// Lightweight overlay painter matching [`super::diff_canvas::DiffPulsePainter`]: draws only the
/// active conflict region's full-width pink jump highlight (spanning Left pane, Left gutter bezier,
/// Center Result pane, Right gutter bezier, and Right pane) at peak opacity so [`aimer::animation::AnimatedPaint`]
/// pulses its opacity on the compositor without re-recording the viewport.
pub struct MergePulsePainter {
    /// The `Result` pane's scroller, read when painting; see [`result_scroll_y`].
    pub scroll_live: ScrollController,
    pub model: Rc<RefCell<MergeModel>>,
    pub theme: CodeTheme,
    pub line_height: f32,
    pub scroll_result_y: f32,
    pub region_id: usize,
}

impl CanvasPainter for MergePulsePainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        if size.width <= 1.0 || size.height <= 1.0 {
            return;
        }
        let model = self.model.borrow();
        let Some(region) = model.regions.get(self.region_id) else {
            return;
        };
        canvas.push_clip(Rect::new(0.0, 0.0, size.width, size.height), [0.0; 4]);
        let line_h = self.line_height;
        let result_top = (result_scroll_y(&self.scroll_live, self.scroll_result_y) / line_h).max(0.0);
        let (ours_top, theirs_top) = model.map_scroll_from_result(result_top);

        let pane_w = ((size.width - MERGE_LEFT_GUTTER_WIDTH - MERGE_RIGHT_GUTTER_WIDTH) / 3.0)
            .floor()
            .max(1.0);
        let g1_x0 = pane_w + MERGE_LINE_NUM_WIDTH;
        let g1_x1 = pane_w + MERGE_LEFT_GUTTER_WIDTH - MERGE_LINE_NUM_WIDTH;
        let g1_mx = (g1_x0 + g1_x1) * 0.5;
        let g2_x0 = pane_w + MERGE_LEFT_GUTTER_WIDTH + pane_w;
        let g2_x1 = g2_x0 + MERGE_RIGHT_GUTTER_WIDTH - MERGE_LINE_NUM_WIDTH;
        let g2_mx = (g2_x0 + g2_x1) * 0.5;
        let vw = size.width.round().max(1.0);
        let vh = size.height.round().max(1.0);

        let (ly0, ly1) = span_y(&region.ours_range, ours_top, line_h);
        let (cy0, cy1) = span_y(&region.result_range, result_top, line_h);
        let (ry0, ry1) = span_y(&region.theirs_range, theirs_top, line_h);

        if !(ly1 < -4.0 && cy1 < -4.0 && ry1 < -4.0)
            && !(ly0 > vh + 4.0 && cy0 > vh + 4.0 && ry0 > vh + 4.0)
        {
            let d = format!(
                "M 0,{ly0:.2} L {g1_x0:.2},{ly0:.2} C {g1_mx:.2},{ly0:.2} {g1_mx:.2},{cy0:.2} {g1_x1:.2},{cy0:.2} L {g2_x0:.2},{cy0:.2} C {g2_mx:.2},{cy0:.2} {g2_mx:.2},{ry0:.2} {g2_x1:.2},{ry0:.2} L {vw:.2},{ry0:.2} L {vw:.2},{ry1:.2} L {g2_x1:.2},{ry1:.2} C {g2_mx:.2},{ry1:.2} {g2_mx:.2},{cy1:.2} {g2_x0:.2},{cy1:.2} L {g1_x1:.2},{cy1:.2} C {g1_mx:.2},{cy1:.2} {g1_mx:.2},{ly1:.2} {g1_x0:.2},{ly1:.2} L 0,{ly1:.2} Z"
            );
            let mut svg_paths = String::new();
            append_colored_path(&mut svg_paths, &d, self.theme.marker.with_alpha(0.28));
            draw_svg_paths(canvas, vw, vh, &svg_paths);
        }
        canvas.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_action_hit_test_finds_floating_accept_and_append_glyphs() {
        let model = MergeModel::compute(
            Some("a\nbase\nc\n"),
            "a\nours\nc\n",
            "a\ntheirs\nc\n",
        );
        let conflict_id = model.conflict_region_ids()[0];
        let line_h = 20.0;
        let pane_w = 300.0;
        // Conflict starts at row 1 (y = 20..40). Floating glyphs sit at right edge:
        // total_w = 18 + 2 + 18 = 38, start_x = 300 - 38 - 6 = 256.
        let hit_accept =
            hit_test_pane_actions(&model, GutterSide::Left, pane_w, 0.0, line_h, 262.0, 28.0);
        assert_eq!(hit_accept, Some((conflict_id, GutterAction::Accept)));

        let hit_both =
            hit_test_pane_actions(&model, GutterSide::Left, pane_w, 0.0, line_h, 282.0, 28.0);
        assert_eq!(hit_both, Some((conflict_id, GutterAction::AcceptBoth)));

        // Miss outside floating glyphs
        assert_eq!(
            hit_test_pane_actions(&model, GutterSide::Left, pane_w, 0.0, line_h, 100.0, 28.0),
            None
        );
    }
}
