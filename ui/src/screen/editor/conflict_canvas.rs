//! Viewport-only [`CanvasPainter`] implementations for the 3-pane merge conflict resolver:
//! read-only `Ours` / `Theirs` code panes, interactive bezier bridge gutters with per-region
//! accept/append/revert buttons, and background region shading behind the editable `Result` pane.

use std::cell::RefCell;
use std::rc::Rc;

use aimer::canvas::{Canvas, FontStyle, Rect, TextHorizontalAlign, TextOverflowMode};
use aimer::{CanvasPainter, Color, ResolvedSize, ScrollController};

use crate::components::frame_watch::Scale;
use crate::fonts;
use crate::screen::editor::diff_canvas::{
    CODE_PAD_LEFT, DiffColors, MONO_ADVANCE_RATIO, SIDE_GUTTER_WIDTH,
};
use crate::screen::editor::diff_highlight::LineToken;
use crate::screen::editor::diff_paint::{
    CodeMetrics, SelectionRow, append_colored_path, draw_line_number, draw_svg_paths,
    paint_code_line, paint_inline_highlights, paint_selection_row, pt, sz, tpt,
};
use crate::screen::editor::diff_selection::{DiffSelection, DiffSide};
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

impl GutterAction {
    /// What pressing it in the `side` pane does, as its tooltip says.
    pub fn tooltip(self, side: GutterSide) -> &'static str {
        match (self, side) {
            (Self::Accept, GutterSide::Left) => "Accept Ours",
            (Self::Accept, GutterSide::Right) => "Accept Theirs",
            (Self::AcceptBoth, GutterSide::Left) => "Accept Both, Ours First",
            (Self::AcceptBoth, GutterSide::Right) => "Accept Both, Theirs First",
            (Self::Revert, _) => "Revert to Base",
        }
    }
}

/// The chip the action glyphs of a change sit on.
struct ActionChip;

impl ActionChip {
    /// Room left of the first glyph and right of the last.
    const PAD: f32 = 2.0;
    const RADIUS: f32 = 4.0;
}

/// The tooltip of a hovered action glyph: the look of the diff view's toolbar tooltips, painted by
/// the pane so that it stays beside its glyph while the pane scrolls.
struct GlyphTooltip;

impl GlyphTooltip {
    const FONT_SIZE: f32 = 11.0;
    const HEIGHT: f32 = 22.0;
    const PAD_X: f32 = 8.0;
    /// The average advance of a character of the tooltip's font.
    const CHAR_WIDTH: f32 = 6.0;
    /// Between the glyph and the tooltip, and between the tooltip and the pane's edges.
    const GAP: f32 = 4.0;
    const RADIUS: f32 = 6.0;

    /// Where a tooltip `width` wide goes for the glyph at `glyph`, in a pane `pane_width` wide:
    /// above the glyph with its right edge on the glyph's, below the glyph when there is no room
    /// above, and moved in from the left edge when it is wider than the room before the glyph.
    fn place(glyph: Rect, width: f32, pane_width: f32) -> Rect {
        let right = (glyph.x + glyph.width).min(pane_width - Self::GAP);
        let x = (right - width).max(Self::GAP);
        let above = glyph.y - Self::GAP - Self::HEIGHT;
        let y = if above >= 0.0 {
            above
        } else {
            glyph.y + glyph.height + Self::GAP
        };
        Rect::new(x, y, width, Self::HEIGHT)
    }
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

    /// The opaque chip the action glyphs of `region` sit on in a side pane: the band as it is seen
    /// over `editor`, with the band's word-highlight tint on top, so it is the band's own hue, a
    /// step stronger, and hides the code under it. `None` for a run with no band.
    pub fn chip_bg(&self, region: &MergeRegion, editor: Color) -> Option<Color> {
        let over = |base: Color, tint: Color| {
            let (_, _, _, alpha) = tint.to_rgba();
            base.blend(tint.with_alpha(1.0), alpha as f32 / 255.0)
        };
        let line = self.line_bg(region)?;
        let inline = self.inline_bg(region).unwrap_or(line);
        Some(over(over(editor.with_alpha(1.0), line), inline))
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

/// Where the rows of a pane are drawn: the pane scrolled to a whole device pixel, as the `Result`
/// text area draws its own text (its glyphs are drawn on whole device pixels, each line on its own,
/// and a line is seldom a whole number of them tall: drawn at a scroll between two pixels, each row
/// would round its own way, and step a pixel out of line with the others and with the `Result` as
/// the panes scroll). In logical pixels, from the top of the pane.
/// `offset` logical pixels, rounded to a whole device pixel of a display of `scale` device pixels
/// to a logical one, as a `Scrollable` draws its content scrolled. See [`PaneRows`].
pub fn snap_to_device(offset: f32, scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        (offset * scale).round() / scale
    } else {
        offset
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneRows {
    scroll: f32,
    line_h: f32,
}

impl PaneRows {
    /// The rows of a pane scrolled to `scroll` logical pixels, on a display of `scale` device pixels
    /// to a logical one.
    pub fn new(scroll: f32, line_h: f32, scale: f32) -> Self {
        Self {
            scroll: snap_to_device(scroll, scale),
            line_h,
        }
    }

    /// The top of the row `line`.
    pub fn y(self, line: usize) -> f32 {
        line as f32 * self.line_h - self.scroll
    }

    /// The top and bottom of the band of the rows `range`: its edges are rounded where they sit in
    /// the text, as the `Result`'s own bands are. An empty range is a 2px rule at its place.
    pub fn band(self, range: &std::ops::Range<usize>) -> (f32, f32) {
        let y0 = (range.start as f32 * self.line_h).round() - self.scroll;
        if range.is_empty() {
            return (y0, y0 + 2.0);
        }
        (y0, (range.end as f32 * self.line_h).round() - self.scroll)
    }

    /// The row at `y`, with the fraction of it above `y`.
    pub fn row_at(self, y: f32) -> f32 {
        (y + self.scroll) / self.line_h
    }

    /// The first row seen, with the fraction of it scrolled past.
    pub fn top_row(self) -> f32 {
        self.row_at(0.0)
    }
}

/// The rows of the three panes, from where the `Result` is scrolled to (`Ours` and `Theirs` follow
/// it, row for row where they agree).
///
/// Only the `Result`'s scroll is rounded to a device pixel, and the side panes are moved by the
/// same amount: a row of a side is then drawn on the pixels of the `Result` row it is aligned with.
/// Rounded each on its own, a side that is some rows ahead or behind (where one file has lines the
/// other has not) would be a pixel off the `Result` whenever the two scrolls round apart.
#[derive(Clone, Copy, Debug)]
pub struct MergeRows {
    pub ours: PaneRows,
    pub result: PaneRows,
    pub theirs: PaneRows,
}

impl MergeRows {
    pub fn new(model: &MergeModel, result_scroll: f32, line_h: f32, scale: f32) -> Self {
        let result_top = (result_scroll / line_h).max(0.0);
        let (ours_top, theirs_top) = model.map_scroll_from_result(result_top);
        let result = PaneRows::new(result_top * line_h, line_h, scale);
        // What the rounding moved the `Result` by.
        let nudge = result.scroll - result_top * line_h;
        let side = |top: f32| PaneRows {
            scroll: top * line_h + nudge,
            line_h,
        };
        Self {
            ours: side(ours_top),
            result,
            theirs: side(theirs_top),
        }
    }

    /// The rows of `Ours` (left) or `Theirs` (right).
    pub fn side(self, side: GutterSide) -> PaneRows {
        match side {
            GutterSide::Left => self.ours,
            GutterSide::Right => self.theirs,
        }
    }
}

/// Computes the hit rectangles of the floating inline action glyphs on top of the colored
/// highlight band at the right edge of a side pane (`Ours` or `Theirs`).
fn pane_action_rects(
    side: GutterSide,
    region: &MergeRegion,
    pane_width: f32,
    rows: PaneRows,
) -> Vec<(GutterAction, Rect)> {
    let actions = gutter_actions_for(side, region);
    let outer_start = match side {
        GutterSide::Left => region.ours_range.start,
        GutterSide::Right => region.theirs_range.start,
    };
    let y = rows.y(outer_start);
    let total_count = actions.iter().flatten().count();
    if total_count == 0 {
        return Vec::new();
    }
    let total_w =
        total_count as f32 * ACTION_BTN_W + (total_count.saturating_sub(1)) as f32 * ACTION_BTN_GAP;
    let start_x = (pane_width - total_w - ACTION_RIGHT_PAD)
        .max(4.0)
        .floor();
    let mut out = Vec::with_capacity(total_count);
    let mut x = start_x;
    for action in actions.into_iter().flatten() {
        out.push((action, Rect::new(x, y, ACTION_BTN_W, rows.line_h)));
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
    rows: PaneRows,
    local_x: f32,
    local_y: f32,
) -> Option<(usize, GutterAction)> {
    for region in &model.regions {
        if !region.is_change() {
            continue;
        }
        for (action, rect) in pane_action_rects(side, region, pane_width, rows) {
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
/// code + inline word-level diff highlights, the selected text, and the action glyphs of each change
/// on a chip over the code (with the tooltip of the one under the pointer).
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
    /// The text selected, painted when it is in this pane.
    pub selection: Option<DiffSelection>,
    /// The display's scale, which the rows are drawn on whole device pixels of.
    pub scale: Scale,
    /// Where the code's baseline is below the top of its row: the `Result` text area's, measured
    /// from the font (see [`CodeMetrics::from_font`]).
    pub baseline: f32,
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
        let scroll = result_scroll_y(&self.scroll_live, self.scroll_result_y);
        let rows = MergeRows::new(&model, scroll, line_h, self.scale.get()).side(self.side);
        let lines = match self.side {
            GutterSide::Left => &model.ours_lines,
            GutterSide::Right => &model.theirs_lines,
        };

        let first = (rows.top_row().floor() as usize).min(lines.len());
        let visible = (size.height / line_h).ceil() as usize + 2;
        let last = (first + visible).min(lines.len());

        // 1. Full-width region highlight bands so colored ribbons flow seamlessly into the bridge,
        // and the inline word-level diff highlights of the visible lines of each region. Both
        // come from the regions that touch the window: no line asks which region it belongs to.
        let code_family = fonts::code_family();
        let char_w = self.font_size * MONO_ADVANCE_RATIO;
        let code_x = CODE_PAD_LEFT
            - snap_to_device(
                result_scroll_x(&self.scroll_x_live, self.scroll_x),
                self.scale.get(),
            );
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
            let (y0, y1) = rows.band(range);
            canvas.fill_color_rect(pt(0.0, y0), sz(size.width, y1 - y0), bg);
            if range.is_empty() {
                continue;
            }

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
                let y = rows.y(line_idx);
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

        // 2. The selection, on the lines in view, under the code as the diff view paints it.
        let side = match self.side {
            GutterSide::Left => DiffSide::Left,
            GutterSide::Right => DiffSide::Right,
        };
        if let Some(selection) = self
            .selection
            .filter(|selection| selection.side == side)
        {
            let (start, end) = selection.ordered();
            for line_idx in start.row.max(first)..=end.row.min(last.saturating_sub(1)) {
                let Some(line) = lines.get(line_idx) else {
                    break;
                };
                paint_selection_row(
                    canvas,
                    &self.theme,
                    line_h,
                    char_w,
                    (start, end),
                    SelectionRow {
                        row: line_idx,
                        line,
                        prev: line_idx
                            .checked_sub(1)
                            .and_then(|prev| lines.get(prev))
                            .map(String::as_str),
                        next: lines.get(line_idx + 1).map(String::as_str),
                        base_x: code_x,
                        y: rows.y(line_idx),
                    },
                );
            }
        }

        // 3. Horizontally-scrollable syntax-highlighted code.
        for line_idx in first..last {
            let line = &lines[line_idx];
            if line.is_empty() {
                continue;
            }
            let y = rows.y(line_idx);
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
                CodeMetrics {
                    line_height: line_h,
                    baseline: self.baseline,
                },
                code_family.clone(),
                char_w,
                self.theme.code,
            );
        }

        // 4. The action glyphs (`»` / `«`, `+`, `×`) of each change, on a chip of the band's own
        // hue, a step stronger, that hides the code under them: found at a glance on any line.
        let ui_family = fonts::ui_family();
        let vh = size.height;
        let mut hovered_glyph = None;
        for region in &model.regions {
            if !region.is_change() {
                continue;
            }
            let rects = pane_action_rects(self.side, region, size.width, rows);
            let (Some((_, first)), Some((_, last))) = (rects.first(), rects.last()) else {
                continue;
            };
            if first.y + first.height < -4.0 || first.y > vh + 4.0 {
                continue;
            }
            // if let Some(chip) = self.colors.chip_bg(region, self.theme.editor) {
            //     canvas.fill_rect_with_border(
            //         Rect::new(
            //             first.x - ActionChip::PAD,
            //             first.y + 1.0,
            //             last.x + last.width - first.x + 2.0 * ActionChip::PAD,
            //             (first.height - 2.0).max(2.0),
            //         ),
            //         chip.into(),
            //         [ActionChip::RADIUS; 4],
            //         0.0,
            //         chip.into(),
            //     );
            // }
            for (action, rect) in rects {
                let is_hovered = self.hovered == Some((self.side, region.id, action));
                if is_hovered {
                    hovered_glyph = Some((action, rect));
                    canvas.fill_color_rect(
                        pt(rect.x, rect.y + 1.0),
                        sz(rect.width, (rect.height - 2.0).max(2.0)),
                        self.theme.marker.with_alpha(0.32),
                    );
                }
                let fg = if is_hovered {
                    Color::WHITE
                } else if region.is_unresolved_conflict() && action == GutterAction::Accept {
                    self.theme.marker
                } else {
                    self.theme.text
                };
                let glyph = match (self.side, action) {
                    (GutterSide::Left, GutterAction::Accept) => "\u{00BB}", // »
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

        // 5. The hovered glyph's tooltip, last, over the code.
        if let Some((action, glyph)) = hovered_glyph {
            self.paint_tooltip(canvas, action.tooltip(self.side), glyph, size.width);
        }

        canvas.pop_clip();
    }
}

impl MergeSidePanePainter {
    fn paint_tooltip(&self, canvas: &Canvas, label: &str, glyph: Rect, pane_width: f32) {
        let family = fonts::ui_family();
        // A painter's canvas cannot measure text, so the width is the diff toolbar's estimate for its
        // tooltips (6 per character at this size); the label is centered, so the padding absorbs
        // what the estimate misses.
        let text_width = label.chars().count() as f32 * GlyphTooltip::CHAR_WIDTH;
        let pill = GlyphTooltip::place(glyph, text_width + 2.0 * GlyphTooltip::PAD_X, pane_width);
        canvas.fill_rect_with_border(
            pill,
            self.theme.bar.into(),
            [GlyphTooltip::RADIUS; 4],
            1.0,
            self.theme.divider.into(),
        );
        let baseline = pill.y + (pill.height + GlyphTooltip::FONT_SIZE * 0.72) * 0.5;
        canvas.draw_text_styled(
            label.to_owned(),
            tpt(pill.x, baseline),
            GlyphTooltip::FONT_SIZE,
            self.theme.text.into(),
            Some(pill.width),
            Some(pill.height),
            TextOverflowMode::Clip,
            TextHorizontalAlign::Center,
            family,
            FontStyle::Normal,
            400,
            None,
            true,
        );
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
    /// The display's scale, which the rows are drawn on whole device pixels of.
    pub scale: Scale,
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
        let scroll = result_scroll_y(&self.scroll_live, self.scroll_result_y);
        let merge_rows = MergeRows::new(&model, scroll, line_h, self.scale.get());
        let (outer_rows, result_rows) = (merge_rows.side(self.side), merge_rows.result);
        let outer_lines = match self.side {
            GutterSide::Left => &model.ours_lines,
            GutterSide::Right => &model.theirs_lines,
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

            let (oy0, oy1) = outer_rows.band(outer_range);
            let (ry0, ry1) = result_rows.band(res_range);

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
        let first = (outer_rows.top_row().floor() as usize).min(outer_lines.len());
        let last = (first + visible).min(outer_lines.len());
        for line_idx in first..last {
            let y = outer_rows.y(line_idx);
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
            let r_first = (result_rows.top_row().floor() as usize).min(res_len);
            let r_last = (r_first + visible).min(res_len);
            for line_idx in r_first..r_last {
                let y = result_rows.y(line_idx);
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
    /// The display's scale, which the rows are drawn on whole device pixels of.
    pub scale: Scale,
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
        let scroll = result_scroll_y(&self.scroll_live, self.scroll_result_y);
        let rows = MergeRows::new(&model, scroll, self.line_height, self.scale.get());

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

        let (ly0, ly1) = rows.ours.band(&region.ours_range);
        let (cy0, cy1) = rows.result.band(&region.result_range);
        let (ry0, ry1) = rows.theirs.band(&region.theirs_range);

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
        let model = MergeModel::compute(Some("a\nbase\nc\n"), "a\nours\nc\n", "a\ntheirs\nc\n");
        let conflict_id = model.conflict_region_ids()[0];
        let line_h = 20.0;
        let pane_w = 300.0;
        // Conflict starts at row 1 (y = 20..40). Floating glyphs sit at right edge:
        // total_w = 18 + 2 + 18 = 38, start_x = 300 - 38 - 6 = 256.
        let hit_accept = hit_test_pane_actions(
            &model,
            GutterSide::Left,
            pane_w,
            PaneRows::new(0.0, line_h, 1.0),
            262.0,
            28.0,
        );
        assert_eq!(hit_accept, Some((conflict_id, GutterAction::Accept)));

        let hit_both = hit_test_pane_actions(
            &model,
            GutterSide::Left,
            pane_w,
            PaneRows::new(0.0, line_h, 1.0),
            282.0,
            28.0,
        );
        assert_eq!(hit_both, Some((conflict_id, GutterAction::AcceptBoth)));

        // Miss outside floating glyphs
        assert_eq!(
            hit_test_pane_actions(
                &model,
                GutterSide::Left,
                pane_w,
                PaneRows::new(0.0, line_h, 1.0),
                100.0,
                28.0
            ),
            None
        );
    }

    #[test]
    fn rows_are_drawn_on_the_device_pixels_the_result_text_is_drawn_on() {
        // A line seldom is a whole number of device pixels tall, and glyphs are drawn on whole ones.
        let (line_h, scale) = (12.2, 2.0);
        let gaps = |rows: PaneRows| {
            let top = |line: usize| (rows.y(line) * scale).round();
            (3..12)
                .map(|line| top(line + 1) - top(line))
                .collect::<Vec<_>>()
        };
        let at_rest = gaps(PaneRows::new(0.0, line_h, scale));
        for step in 1..60 {
            let scroll = step as f32 * 0.07;
            let rows = PaneRows::new(scroll, line_h, scale);
            assert_eq!(
                gaps(rows),
                at_rest,
                "at {scroll}, a row stepped out of line with the others"
            );
            // The `Result` text area draws at its scroll rounded to a whole device pixel.
            let result_scroll = (scroll * scale).round() / scale;
            assert!(
                (rows.y(7) - (7.0 * line_h - result_scroll)).abs() < 1e-4,
                "row 7 at {scroll}"
            );
            assert!((rows.top_row() - result_scroll / line_h).abs() < 1e-4);
        }
        let rows = PaneRows::new(40.3, line_h, scale);
        let scroll = 40.5;
        // A band's edges are where the `Result` paints its own: rounded in the text, then scrolled.
        assert_eq!(
            rows.band(&(4..6)),
            (
                (4.0 * line_h).round() - scroll,
                (6.0 * line_h).round() - scroll
            )
        );
        let (e0, e1) = rows.band(&(7..7));
        assert_eq!(
            (e0, e1),
            (
                (7.0 * line_h).round() - scroll,
                (7.0 * line_h).round() - scroll + 2.0
            )
        );
        // The glyphs ride on the first row of their change.
        let model = MergeModel::compute(Some("a\nbase\nc\n"), "a\nours\nc\n", "a\ntheirs\nc\n");
        let conflict = model
            .regions
            .iter()
            .find(|r| r.is_unresolved_conflict())
            .expect("a conflict");
        for (_, rect) in pane_action_rects(GutterSide::Left, conflict, 300.0, rows) {
            assert_eq!(rect.y, rows.y(conflict.ours_range.start));
        }
    }

    #[test]
    fn a_row_of_a_side_is_drawn_on_the_device_pixels_of_the_result_row_it_is_aligned_with() {
        // `Ours` added two lines that the `Result` takes, so `Theirs` is two rows behind both.
        let base: String = (0..40).map(|i| format!("line {i}\n")).collect();
        let ours = format!("x\ny\n{base}");
        let model = MergeModel::compute(Some(&base), &ours, &base);
        let (line_h, scale) = (15.84, 2.0);
        for step in 0..80 {
            let scroll = 40.0 + step as f32 * 0.13;
            let rows = MergeRows::new(&model, scroll, line_h, scale);
            // The `Result` is drawn at its scroll rounded to a whole device pixel, as its `Scrollable` draws it.
            assert_eq!(
                rows.result.y(10),
                10.0 * line_h - snap_to_device(scroll, scale)
            );
            for line in 5..20 {
                let result = rows.result.y(line + 2);
                assert!(
                    (rows.ours.y(line + 2) - result).abs() < 1e-3,
                    "Ours row {} at {scroll}",
                    line + 2
                );
                assert!(
                    (rows.theirs.y(line) - result).abs() < 1e-3,
                    "Theirs row {line} at {scroll}"
                );
            }
        }
    }

    #[test]
    fn the_chip_under_the_glyphs_is_an_opaque_stronger_shade_of_its_band() {
        let theme = CodeTheme::dark();
        let colors = MergeColors::for_theme(ThemeMode::Dark, &theme);
        let model = MergeModel::compute(Some("a\nbase\nc\n"), "a\nours\nc\n", "a\ntheirs\nc\n");
        let channels = |color: Color| color.to_rgba();
        for region in &model.regions {
            let Some(line) = colors.line_bg(region) else {
                assert_eq!(
                    colors.chip_bg(region, theme.editor),
                    None,
                    "an unchanged run has no chip"
                );
                continue;
            };
            let chip = colors
                .chip_bg(region, theme.editor)
                .expect("a change has a chip");
            let (r, g, b, a) = channels(chip);
            assert_eq!(a, 255, "opaque, so the code under it does not show through");
            // The band as it is seen: its tint over the editor.
            let (er, eg, eb, _) = channels(theme.editor);
            let (lr, lg, lb, la) = channels(line);
            let seen = |e: u8, l: u8| e as f32 + (l as f32 - e as f32) * la as f32 / 255.0;
            let distance = |x: (f32, f32, f32)| {
                (x.0 - er as f32).abs() + (x.1 - eg as f32).abs() + (x.2 - eb as f32).abs()
            };
            let band = (seen(er, lr), seen(eg, lg), seen(eb, lb));
            assert!(
                distance((r as f32, g as f32, b as f32)) > distance(band),
                "a step stronger than the band, so the chip is seen on it"
            );
        }
        // An open conflict is red: the chip keeps the band's hue.
        let conflict = model
            .regions
            .iter()
            .find(|r| r.is_unresolved_conflict())
            .expect("a conflict");
        let (r, g, b, _) = channels(
            colors
                .chip_bg(conflict, theme.editor)
                .expect("a chip"),
        );
        assert!(r > g && r > b, "red, as its band: {r} {g} {b}");
    }

    #[test]
    fn each_glyph_says_what_it_takes_from_its_own_side() {
        assert_eq!(
            GutterAction::Accept.tooltip(GutterSide::Left),
            "Accept Ours"
        );
        assert_eq!(
            GutterAction::Accept.tooltip(GutterSide::Right),
            "Accept Theirs"
        );
        assert_eq!(
            GutterAction::AcceptBoth.tooltip(GutterSide::Left),
            "Accept Both, Ours First"
        );
        assert_eq!(
            GutterAction::AcceptBoth.tooltip(GutterSide::Right),
            "Accept Both, Theirs First"
        );
        assert_eq!(
            GutterAction::Revert.tooltip(GutterSide::Right),
            "Revert to Base"
        );
    }

    #[test]
    fn a_glyph_tooltip_sits_above_its_glyph_and_stays_inside_the_pane() {
        let glyph = Rect::new(256.0, 100.0, 18.0, 20.0);
        let above = GlyphTooltip::place(glyph, 120.0, 300.0);
        assert_eq!(
            (above.x, above.y),
            (154.0, 74.0),
            "right edge on the glyph's, 4 above it"
        );
        assert_eq!((above.width, above.height), (120.0, GlyphTooltip::HEIGHT));

        let at_top = GlyphTooltip::place(Rect::new(256.0, 10.0, 18.0, 20.0), 120.0, 300.0);
        assert_eq!(at_top.y, 34.0, "no room above the first line: below it");

        let narrow = GlyphTooltip::place(Rect::new(60.0, 100.0, 18.0, 20.0), 120.0, 100.0);
        assert_eq!(
            narrow.x, 4.0,
            "wider than the room before the glyph: from the pane's left edge"
        );
    }
}
