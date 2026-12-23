//! Virtualized, ultra-lightweight commit row widget for `Column::new().list(...).item_extent(COMMIT_ROW_HEIGHT)`
//! in [`super::git_log_panel::GitLogPanel`].
//!
//! Each row is a single `GestureDetector` wrapping a single `CustomPaint` (`CommitRowPainter`)
//! instead of a deep nested `Button`/`Row`/`Text` tree, cutting per-row element count by ~10x
//! while `CustomPaint` caches recorded commands across scroll frames.

use std::rc::Rc;
use std::sync::Arc;

use aimer::canvas::{Canvas, FontStyle, Rect, TextHorizontalAlign, TextOverflowMode};
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::svg::SvgDocument;
use aimer::{CanvasPainter, Color, CustomPaint, Dimension, ResolvedSize, Vec2d, Widget};

use crate::fonts;
use crate::theme::CodeTheme;
use refractor_git::log::{LogCommit, RefKind};
use refractor_git::log_graph::GraphRow;

/// Fixed height of one commit row in logical pixels (declared via `FlexList::item_extent`).
pub const COMMIT_ROW_HEIGHT: f32 = 26.0;
const LANE_STEP: f32 = 14.0;
const GRAPH_LEFT_PAD: f32 = 14.0;
const AUTHOR_COL_WIDTH: f32 = 108.0;
const DATE_COL_WIDTH: f32 = 114.0;

/// 6-color branch lane palette inspired by JetBrains Git Log.
const LANE_PALETTE: [Color; 6] = [
    Color::Rgb(118, 196, 128), // green (main)
    Color::Rgb(92, 168, 240),  // blue
    Color::Rgb(236, 174, 86),  // amber
    Color::Rgb(198, 126, 232), // purple
    Color::Rgb(86, 206, 212),  // cyan
    Color::Rgb(244, 114, 152), // rose
];

#[inline]
fn lane_color(idx: usize) -> Color {
    LANE_PALETTE[idx % LANE_PALETTE.len()]
}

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

/// Pre-computed data for a single row in `Column::new().list(...)`, shared in an `Rc<Vec<_>>` so
/// rebuilds never copy commit strings or recompute dates/graphs.
#[derive(Clone, Debug)]
pub struct CommitListItem {
    pub commit: LogCommit,
    pub graph: GraphRow,
    pub formatted_date: String,
}

impl CommitListItem {
    pub fn graph_width_for(max_lanes: usize) -> f32 {
        (GRAPH_LEFT_PAD * 2.0 + (max_lanes.clamp(1, 8) as f32) * LANE_STEP).min(144.0)
    }
}

/// Builds one virtualized commit row (just 2 elements: `GestureDetector` + `CustomPaint`). `graph_width` is that of the
/// whole list, so that the subjects line up.
pub fn commit_list_row(
    item: &Rc<CommitListItem>,
    graph_width: f32,
    selected: bool,
    theme: CodeTheme,
    on_select: Rc<dyn Fn(String)>,
) -> impl Widget + use<> {
    let commit_id = item.commit.id.clone();
    let painter = CommitRowPainter {
        item: Rc::clone(item),
        graph_width,
        selected,
        theme,
    };

    GestureDetector::new()
        .on_gesture(move |event: GestureEvent| {
            if let GestureEvent::Tap { pointer } = event
                && pointer.button == PointerButton::Primary
            {
                on_select(commit_id.clone());
            }
        })
        .child(
            CustomPaint::new()
                .width(Dimension::Percent(100.0))
                .height(COMMIT_ROW_HEIGHT)
                .painter(painter),
        )
}

/// Single-row canvas painter: draws selection fill, multi-lane graph cell (GPU rects/circles +
/// SVG only for curved branch/merge edges), subject, inline ref badges, author, and date.
///
/// `CustomPaint` records these commands once per row and replays them while scrolling.
struct CommitRowPainter {
    item: Rc<CommitListItem>,
    graph_width: f32,
    selected: bool,
    theme: CodeTheme,
}

impl CanvasPainter for CommitRowPainter {
    fn paint(&self, canvas: &Canvas, size: ResolvedSize) {
        let w = size.width;
        let h = size.height;
        if w <= 1.0 || h <= 1.0 {
            return;
        }

        // 1. Selected row background.
        if self.selected {
            canvas.fill_color_rect(pt(0.0, 0.0), sz(w, h), self.theme.marker.with_alpha(0.18));
        }

        // 2. Multi-lane graph cell (clipped to `graph_w` so dense graphs never bleed into text).
        let graph_w = self.graph_width.min(w * 0.35);
        canvas.push_clip(Rect::new(0.0, 0.0, graph_w, h), [0.0; 4]);
        self.paint_graph_cell(canvas, graph_w, h);
        canvas.pop_clip();

        // 3. Columns: Subject + inline ref badges | Author | Date.
        let ui_family = fonts::ui_family();
        let show_meta = w >= 340.0;
        let date_x = if show_meta {
            (w - DATE_COL_WIDTH - 8.0).max(graph_w + 80.0)
        } else {
            w
        };
        let author_x = if show_meta {
            (date_x - AUTHOR_COL_WIDTH - 8.0).max(graph_w + 80.0)
        } else {
            w
        };
        let subject_right = if show_meta { author_x - 8.0 } else { w - 8.0 };
        let font_size = 12.0;
        let text_y = (h + font_size * 0.72) * 0.5;
        let commit = &self.item.commit;

        // Compute inline ref badge widths.
        let mut badges_w = 0.0f32;
        let mut badge_widths: [f32; 2] = [0.0; 2];
        let badge_count = commit.refs.len().min(2);
        for (i, badge) in commit.refs.iter().take(badge_count).enumerate() {
            let bw = (badge.label.chars().count() as f32 * 6.2 + 12.0).min(126.0);
            badge_widths[i] = bw;
            badges_w += bw + 4.0;
        }

        let subject_x = graph_w + 2.0;
        let subject_w = (subject_right - subject_x - badges_w).max(24.0);
        let subject_text = truncate_to_width(&commit.subject, subject_w, 6.6);

        canvas.draw_text_styled(
            subject_text,
            tpt(subject_x, text_y),
            font_size,
            if self.selected {
                self.theme.text.into()
            } else {
                self.theme.text.with_alpha(0.92).into()
            },
            None,
            Some(h),
            TextOverflowMode::Clip,
            TextHorizontalAlign::Left,
            ui_family,
            FontStyle::Normal,
            if commit.is_head { 600 } else { 400 },
            None,
            true,
        );

        // Inline ref badges right-aligned inside subject column.
        let mut bx = subject_right;
        for i in (0..badge_count).rev() {
            let badge = &commit.refs[i];
            let bw = badge_widths[i];
            bx -= bw;
            if bx < subject_x + 30.0 {
                break;
            }
            let (bg, border, fg) = match &badge.kind {
                RefKind::LocalBranch if badge.is_head => (
                    self.theme.marker.with_alpha(0.22),
                    self.theme.marker.with_alpha(0.75),
                    self.theme.text,
                ),
                RefKind::LocalBranch => (
                    self.theme.accent.with_alpha(0.16),
                    self.theme.accent.with_alpha(0.55),
                    self.theme.text,
                ),
                RefKind::RemoteBranch { .. } => (
                    self.theme.divider.with_alpha(0.45),
                    self.theme.divider,
                    self.theme.text.with_alpha(0.9),
                ),
                RefKind::Tag => (
                    self.theme.caution.with_alpha(0.18),
                    self.theme.caution.with_alpha(0.6),
                    self.theme.caution,
                ),
            };
            let pill_h = 18.0;
            let pill_y = (h - pill_h) * 0.5;
            canvas.fill_rect_styled(
                Rect::new(bx, pill_y, bw, pill_h),
                bg.into(),
                [4.0; 4],
                [1.0; 4],
                border.into(),
                [0.0; 4],
                Color::Transparent.into(),
            );
            let badge_text = truncate_to_width(&badge.label, (bw - 10.0).max(8.0), 6.0);
            canvas.draw_text_styled(
                badge_text,
                tpt(bx + 5.0, (h + 10.5 * 0.72) * 0.5),
                10.5,
                fg.into(),
                Some((bw - 10.0).max(8.0)),
                Some(pill_h),
                TextOverflowMode::Clip,
                TextHorizontalAlign::Center,
                ui_family,
                FontStyle::Normal,
                500,
                None,
                true,
            );
            bx -= 4.0;
        }

        if show_meta {
            let author_text = truncate_to_width(&commit.author_name, AUTHOR_COL_WIDTH, 6.4);
            canvas.draw_text_styled(
                author_text,
                tpt(author_x, text_y),
                11.5,
                self.theme.text.with_alpha(0.78).into(),
                None,
                Some(h),
                TextOverflowMode::Clip,
                TextHorizontalAlign::Left,
                ui_family,
                FontStyle::Normal,
                400,
                None,
                true,
            );
            canvas.draw_text_styled(
                self.item.formatted_date.clone(),
                tpt(date_x, text_y),
                11.5,
                self.theme.muted.into(),
                Some(DATE_COL_WIDTH),
                Some(h),
                TextOverflowMode::Clip,
                TextHorizontalAlign::Right,
                ui_family,
                FontStyle::Normal,
                400,
                None,
                true,
            );
        }
    }
}

impl CommitRowPainter {
    fn paint_graph_cell(&self, canvas: &Canvas, w: f32, h: f32) {
        let row = &self.item.graph;
        let y_mid = h * 0.5;
        let lane_x = |lane: usize| GRAPH_LEFT_PAD + lane as f32 * LANE_STEP;
        let stroke_w = 1.8;
        let half_s = stroke_w * 0.5;

        for &(l, c_idx) in &row.pass_through {
            let x = lane_x(l);
            canvas.fill_color_rect(pt(x - half_s, 0.0), sz(stroke_w, h), lane_color(c_idx));
        }

        let cx = lane_x(row.lane);
        let mut curves = String::new();
        let hex = |c: Color| {
            let (r, g, b, _) = c.to_rgba();
            format!("#{r:02x}{g:02x}{b:02x}")
        };

        for &(from_lane, c_idx) in &row.edges_in {
            if from_lane == row.lane {
                canvas.fill_color_rect(
                    pt(cx - half_s, 0.0),
                    sz(stroke_w, y_mid),
                    lane_color(c_idx),
                );
            } else {
                let fx = lane_x(from_lane);
                let col = hex(lane_color(c_idx));
                curves.push_str(&format!(
                    "<path d=\"M {fx:.1},0 C {fx:.1},{y_mid:.1} {cx:.1},0 {cx:.1},{y_mid:.1}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.8\"/>"
                ));
            }
        }

        for edge in &row.edges_out {
            if edge.from_lane == edge.to_lane {
                let fx = lane_x(edge.from_lane);
                canvas.fill_color_rect(
                    pt(fx - half_s, y_mid),
                    sz(stroke_w, h - y_mid),
                    lane_color(edge.color_idx),
                );
            } else {
                let fx = lane_x(edge.from_lane);
                let tx = lane_x(edge.to_lane);
                let col = hex(lane_color(edge.color_idx));
                curves.push_str(&format!(
                    "<path d=\"M {fx:.1},{y_mid:.1} C {fx:.1},{h:.1} {tx:.1},{y_mid:.1} {tx:.1},{h:.1}\" fill=\"none\" stroke=\"{col}\" stroke-width=\"1.8\"/>"
                ));
            }
        }

        if !curves.is_empty() {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" preserveAspectRatio=\"none\">{curves}</svg>"
            );
            if let Ok(doc) = SvgDocument::from_svg(svg.as_bytes()) {
                canvas.draw_svg(
                    Arc::clone(doc.scene()),
                    Rect::new(0.0, 0.0, w, h),
                    Arc::from([]),
                );
            }
        }

        if row.is_head {
            let r = 5.4;
            canvas.fill_rect_styled(
                Rect::new(cx - r, y_mid - r, r * 2.0, r * 2.0),
                self.theme.editor.into(),
                [r; 4],
                [2.0; 4],
                self.theme.accent.into(),
                [0.0; 4],
                Color::Transparent.into(),
            );
            let ir = 2.0;
            canvas.fill_rect_styled(
                Rect::new(cx - ir, y_mid - ir, ir * 2.0, ir * 2.0),
                self.theme.accent.into(),
                [ir; 4],
                [0.0; 4],
                Color::Transparent.into(),
                [0.0; 4],
                Color::Transparent.into(),
            );
        } else {
            let r = 3.6;
            canvas.fill_rect_styled(
                Rect::new(cx - r, y_mid - r, r * 2.0, r * 2.0),
                lane_color(row.color_idx).into(),
                [r; 4],
                [0.0; 4],
                Color::Transparent.into(),
                [0.0; 4],
                Color::Transparent.into(),
            );
        }
    }
}

fn truncate_to_width(s: &str, max_px: f32, avg_char_px: f32) -> String {
    let max_chars = ((max_px / avg_char_px).floor() as usize).max(2);
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    out.push('\u{2026}');
    out
}
