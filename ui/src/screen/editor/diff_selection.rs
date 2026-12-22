//! Text selection, hit-testing, clipboard copy, and pointer drag handling for [`super::diff_view::DiffView`].

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use aimer::events::element::ElementEvent;
use aimer::events::pointer::{PointerButton, PointerSource};
use aimer::time::Instant;
use aimer::{
    AnyElement, BuildContext, Dimension, Drawable, Element, EventElement, EventResult,
    EventTreeRole, InteractionBounds, InteractionDisagreement, InteractionSource, LayoutElement,
    PointerKey, Rebuildable, ResolvedSize, Size, SizedBox, Vec2d, VisitorElement, Widget,
};

use crate::screen::editor::diff_canvas::{
    CODE_PAD_LEFT, DiffRenderData, MONO_ADVANCE_RATIO, SIDE_GUTTER_WIDTH, UNIFIED_GUTTER_WIDTH,
};
use refractor_text::diff::{PaneRow, UnifiedRow};
use refractor_workspace::workspace::diff::DiffViewMode;

/// Which code column a [`DiffSelection`] belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSide {
    Left,
    Right,
    Unified,
}

/// A position within a display pane: 0-based display `row` and UTF-8 `byte` offset in that row's
/// line text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiffPos {
    pub row: usize,
    pub byte: usize,
}

/// Active text selection in the diff viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSelection {
    pub side: DiffSide,
    pub anchor: DiffPos,
    pub focus: DiffPos,
}

impl DiffSelection {
    /// Returns `(start, end)` ordered so `start <= end`.
    pub fn ordered(self) -> (DiffPos, DiffPos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// Whether the selection has zero length (a collapsed caret).
    pub fn is_empty(self) -> bool {
        self.anchor == self.focus
    }

    /// Extracts the selected UTF-8 text from `data`, joining lines with `\n`.
    pub fn extract_text(self, data: &DiffRenderData) -> String {
        self.text_of(pane_row_count(data, self.side), |row| {
            row_text(data, self.side, row)
        })
    }

    /// Extracts the selected text of a pane of `row_count` rows whose row `row` reads
    /// `row_text(row)` (`None` for a row with no text, which is skipped), joining lines with `\n`.
    /// Only the selected rows are read.
    pub fn text_of<'a>(
        self,
        row_count: usize,
        row_text: impl Fn(usize) -> Option<&'a str>,
    ) -> String {
        if self.is_empty() {
            return String::new();
        }
        let (start, end) = self.ordered();
        if row_count == 0 || start.row >= row_count {
            return String::new();
        }
        let last_row = end.row.min(row_count - 1);
        let mut out = String::new();
        let mut first_emitted = true;

        for row in start.row..=last_row {
            let Some(line) = row_text(row) else {
                continue;
            };
            if !first_emitted {
                out.push('\n');
            }
            first_emitted = false;
            let s = if row == start.row {
                clamp_char_boundary(line, start.byte)
            } else {
                0
            };
            let e = if row == last_row {
                clamp_char_boundary(line, end.byte)
            } else {
                line.len()
            };
            if s <= e {
                out.push_str(&line[s..e]);
            }
        }
        out
    }

    /// Creates a selection spanning the entire active pane.
    pub fn select_all(side: DiffSide, data: &DiffRenderData) -> Option<Self> {
        let count = pane_row_count(data, side);
        let last_len = count
            .checked_sub(1)
            .and_then(|last| row_text(data, side, last))
            .map_or(0, str::len);
        Self::all_of(side, count, last_len)
    }

    /// A selection of the whole of a pane of `row_count` rows whose last is `last_len` bytes long,
    /// or `None` for a pane with no rows.
    pub fn all_of(side: DiffSide, row_count: usize, last_len: usize) -> Option<Self> {
        let last_row = row_count.checked_sub(1)?;
        Some(Self {
            side,
            anchor: DiffPos { row: 0, byte: 0 },
            focus: DiffPos {
                row: last_row,
                byte: last_len,
            },
        })
    }
}

impl DiffSelection {
    /// The selection a press at `pos` of `side` makes, `click_count` times in a row: a caret for one
    /// (or, with `shift`, `prev` stretched to `pos` when it is on the same side), the word at `pos`
    /// for two, and the whole of the row for three. `line` is the text of the pressed row.
    pub fn pressed(
        side: DiffSide,
        pos: DiffPos,
        click_count: u8,
        shift: bool,
        prev: Option<Self>,
        line: &str,
    ) -> Self {
        let on_row = |range: Range<usize>| Self {
            side,
            anchor: DiffPos {
                row: pos.row,
                byte: range.start,
            },
            focus: DiffPos {
                row: pos.row,
                byte: range.end,
            },
        };
        match click_count {
            2 => on_row(word_range_at(line, pos.byte)),
            3 => on_row(0..line.len()),
            _ => match prev {
                Some(prev) if shift && prev.side == side => Self {
                    side,
                    anchor: prev.anchor,
                    focus: pos,
                },
                _ => Self {
                    side,
                    anchor: pos,
                    focus: pos,
                },
            },
        }
    }

    /// The selection a drag to `pos` of `side` makes of this one, or `None` when the drag is on the
    /// other side (it started in another pane).
    pub fn dragged(self, side: DiffSide, pos: DiffPos) -> Option<Self> {
        (self.side == side).then_some(Self {
            side,
            anchor: self.anchor,
            focus: pos,
        })
    }
}

/// What a [`DiffPointerLayer`] asks of the pane under it: what is at a point.
pub trait PointerHit {
    /// Hit-tests viewport-local `local` in a viewport `viewport` large. When `constrain_side` is
    /// `Some(side)`, the point is taken in that side's code (used while drag-selecting).
    fn hit_test(
        &self,
        local: Vec2d,
        viewport: ResolvedSize,
        constrain_side: Option<DiffSide>,
    ) -> HitTarget;
}

impl PointerHit for HitContext {
    fn hit_test(
        &self,
        local: Vec2d,
        viewport: ResolvedSize,
        constrain_side: Option<DiffSide>,
    ) -> HitTarget {
        HitContext::hit_test(self, local, viewport, constrain_side)
    }
}

/// Result of hit-testing a viewport-local point in the diff canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    Code { side: DiffSide, pos: DiffPos },
    Collapsed(usize),
    Gutter,
}

/// Geometry snapshot needed for hit-testing pointer events against the diff canvas.
#[derive(Clone)]
pub struct HitContext {
    pub data: Rc<DiffRenderData>,
    pub mode: DiffViewMode,
    pub font_size: f32,
    pub line_height: f32,
    pub scroll_y: f32,
    pub left_scroll_x: f32,
    pub right_scroll_x: f32,
}

impl HitContext {
    /// Hit-tests viewport-local `pos` against code panes, collapsed banners, and gutters.
    /// When `constrain_side` is `Some(side)`, clamps X into that side (used while drag-selecting).
    pub fn hit_test(
        &self,
        local: Vec2d,
        viewport: ResolvedSize,
        constrain_side: Option<DiffSide>,
    ) -> HitTarget {
        let char_w = self.font_size * MONO_ADVANCE_RATIO;
        let line_h = self.line_height;

        match self.mode {
            DiffViewMode::SideBySide => {
                let pane_w = ((viewport.width - SIDE_GUTTER_WIDTH) * 0.5).max(1.0);
                let right_x = pane_w + SIDE_GUTTER_WIDTH;

                let side = match constrain_side {
                    Some(s) => s,
                    None if local.x < pane_w => DiffSide::Left,
                    None if local.x >= right_x => DiffSide::Right,
                    None => return HitTarget::Gutter,
                };

                let (left_top, right_top) = self
                    .data
                    .side_by_side
                    .map_scroll((self.scroll_y / line_h).max(0.0));
                let (rows, top_row, pane_x, scroll_x) = match side {
                    DiffSide::Left => (
                        &self.data.side_by_side.left_rows,
                        left_top,
                        0.0,
                        self.left_scroll_x,
                    ),
                    DiffSide::Right | DiffSide::Unified => (
                        &self.data.side_by_side.right_rows,
                        right_top,
                        right_x,
                        self.right_scroll_x,
                    ),
                };
                if rows.is_empty() {
                    return HitTarget::Gutter;
                }
                let raw_row = (top_row + local.y / line_h).floor();
                let row_idx = (raw_row as isize).clamp(0, rows.len() as isize - 1) as usize;
                match rows[row_idx] {
                    PaneRow::Collapsed { block_idx, .. } if constrain_side.is_none() => {
                        HitTarget::Collapsed(block_idx)
                    }
                    PaneRow::Collapsed { .. } => HitTarget::Code {
                        side,
                        pos: DiffPos {
                            row: row_idx,
                            byte: 0,
                        },
                    },
                    PaneRow::Line(_) => {
                        let line = row_text(&self.data, side, row_idx).unwrap_or("");
                        let rel_x = local.x - (pane_x + CODE_PAD_LEFT - scroll_x);
                        let byte = byte_at_x(line, rel_x, char_w);
                        HitTarget::Code {
                            side,
                            pos: DiffPos { row: row_idx, byte },
                        }
                    }
                }
            }
            DiffViewMode::Unified => {
                if constrain_side.is_none() && local.x < UNIFIED_GUTTER_WIDTH {
                    return HitTarget::Gutter;
                }
                let rows = &self.data.unified.rows;
                if rows.is_empty() {
                    return HitTarget::Gutter;
                }
                let top_row = (self.scroll_y / line_h).max(0.0);
                let raw_row = (top_row + local.y / line_h).floor();
                let row_idx = (raw_row as isize).clamp(0, rows.len() as isize - 1) as usize;
                match rows[row_idx] {
                    UnifiedRow::Collapsed { block_idx, .. } if constrain_side.is_none() => {
                        HitTarget::Collapsed(block_idx)
                    }
                    UnifiedRow::Collapsed { .. } => HitTarget::Code {
                        side: DiffSide::Unified,
                        pos: DiffPos {
                            row: row_idx,
                            byte: 0,
                        },
                    },
                    _ => {
                        let line = row_text(&self.data, DiffSide::Unified, row_idx).unwrap_or("");
                        let rel_x =
                            local.x - (UNIFIED_GUTTER_WIDTH + CODE_PAD_LEFT - self.left_scroll_x);
                        let byte = byte_at_x(line, rel_x, char_w);
                        HitTarget::Code {
                            side: DiffSide::Unified,
                            pos: DiffPos { row: row_idx, byte },
                        }
                    }
                }
            }
        }
    }
}

/// Returns the text of display `row` on `side`, or `None` for collapsed banners.
pub fn row_text(data: &DiffRenderData, side: DiffSide, row: usize) -> Option<&str> {
    match side {
        DiffSide::Left => match *data.side_by_side.left_rows.get(row)? {
            PaneRow::Line(idx) => data
                .diff
                .left_lines
                .get(idx)
                .map(String::as_str),
            PaneRow::Collapsed { .. } => None,
        },
        DiffSide::Right => match *data.side_by_side.right_rows.get(row)? {
            PaneRow::Line(idx) => data
                .diff
                .right_lines
                .get(idx)
                .map(String::as_str),
            PaneRow::Collapsed { .. } => None,
        },
        DiffSide::Unified => match *data.unified.rows.get(row)? {
            UnifiedRow::Context { right_line, .. } | UnifiedRow::Added { right_line, .. } => data
                .diff
                .right_lines
                .get(right_line)
                .map(String::as_str),
            UnifiedRow::Deleted { left_line, .. } => data
                .diff
                .left_lines
                .get(left_line)
                .map(String::as_str),
            UnifiedRow::Collapsed { .. } => None,
        },
    }
}

fn pane_row_count(data: &DiffRenderData, side: DiffSide) -> usize {
    match side {
        DiffSide::Left => data.side_by_side.left_rows.len(),
        DiffSide::Right => data.side_by_side.right_rows.len(),
        DiffSide::Unified => data.unified.rows.len(),
    }
}

/// Maps a horizontal pixel offset `rel_x` (relative to the start of `line`) to the nearest UTF-8
/// character byte boundary in `line`.
pub fn byte_at_x(line: &str, rel_x: f32, char_w: f32) -> usize {
    if rel_x <= 0.0 || line.is_empty() || char_w <= 0.0 {
        return 0;
    }
    let mut x = 0.0f32;
    for (byte_idx, ch) in line.char_indices() {
        let w = char_advance(ch, char_w);
        if rel_x < x + w * 0.5 {
            return byte_idx;
        }
        x += w;
    }
    line.len()
}

fn char_advance(ch: char, char_w: f32) -> f32 {
    match ch {
        '\t' => 4.0 * char_w,
        '\u{1100}'..='\u{115F}'
        | '\u{2E80}'..='\u{A4CF}'
        | '\u{AC00}'..='\u{D7A3}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE10}'..='\u{FE6F}'
        | '\u{FF00}'..='\u{FF60}'
        | '\u{20000}'..='\u{3FFFD}' => 2.0 * char_w,
        _ => char_w,
    }
}

/// Returns the UTF-8 byte range of the word / whitespace run / punctuation char at `byte`.
pub fn word_range_at(line: &str, byte: usize) -> Range<usize> {
    if line.is_empty() {
        return 0..0;
    }
    let clamped = clamp_char_boundary(line, byte);
    let target_byte = if clamped == line.len() {
        line.char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    } else {
        clamped
    };
    let Some(ch) = line[target_byte..].chars().next() else {
        return 0..0;
    };
    let class = word_class(ch);
    let mut start = target_byte;
    for (idx, c) in line[..target_byte].char_indices().rev() {
        if word_class(c) == class {
            start = idx;
        } else {
            break;
        }
    }
    let mut end = target_byte + ch.len_utf8();
    for (rel, c) in line[end..].char_indices() {
        if word_class(c) == class {
            end = target_byte + ch.len_utf8() + rel + c.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Ident,
    Space,
    Punct,
}

fn word_class(ch: char) -> WordClass {
    if ch.is_alphanumeric() || ch == '_' {
        WordClass::Ident
    } else if ch.is_whitespace() {
        WordClass::Space
    } else {
        WordClass::Punct
    }
}

fn clamp_char_boundary(line: &str, byte: usize) -> usize {
    let mut idx = byte.min(line.len());
    while idx > 0 && !line.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Pointer interaction events emitted by [`DiffPointerLayer`].
#[derive(Clone, Copy, Debug)]
pub enum DiffPointerAction {
    /// Start a new selection (click_count: 1 = caret/drag, 2 = word, 3 = line).
    Press {
        side: DiffSide,
        pos: DiffPos,
        click_count: u8,
        shift: bool,
    },
    /// Extend the active drag selection to `pos`.
    Drag { side: DiffSide, pos: DiffPos },
    /// Expand collapsed unchanged block `block_idx`.
    ExpandBlock(usize),
    /// Clear selection (e.g. clicked gutter).
    Clear,
    /// Secondary (right) click at window position `pos`.
    ContextMenu(Vec2d),
}

/// Shared pointer-drag and multi-click state owned by [`super::diff_view::DiffView`] so it
/// survives widget rebuilds during an active drag selection.
#[derive(Default)]
pub struct DiffPointerState {
    dragging_side: Cell<Option<DiffSide>>,
    shift_held: Cell<bool>,
    last_click: RefCell<Option<ClickMemory>>,
    /// Last known logical viewport rectangle `(x, y, width, height)`, preserved across rebuilds
    /// so drag `PointerMove` events never drop before the next paint pass.
    viewport_rect: Cell<Option<(f32, f32, f32, f32)>>,
}

/// Transparent full-viewport interaction layer that handles click-drag selection, double-click
/// word selection, triple-click line selection, collapsed-banner expansion, and right-click
/// context menu — while letting all scroll events pass through untouched.
pub struct DiffPointerLayer {
    hit: Rc<dyn PointerHit>,
    state: Rc<DiffPointerState>,
    on_action: Rc<dyn Fn(DiffPointerAction)>,
}

impl DiffPointerLayer {
    pub fn new(
        hit: Rc<dyn PointerHit>,
        state: Rc<DiffPointerState>,
        on_action: impl Fn(DiffPointerAction) + 'static,
    ) -> Self {
        Self {
            hit,
            state,
            on_action: Rc::new(on_action),
        }
    }
}

impl Widget for DiffPointerLayer {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .to_element(ctx);
        AnyElement::new(RawDiffPointerLayer {
            hit: self.hit,
            state: self.state,
            on_action: self.on_action,
            child,
            bounds: InteractionBounds::new(),
        })
    }
}

struct ClickMemory {
    at: Instant,
    pos: Vec2d,
    count: u8,
}

struct RawDiffPointerLayer {
    hit: Rc<dyn PointerHit>,
    state: Rc<DiffPointerState>,
    on_action: Rc<dyn Fn(DiffPointerAction)>,
    child: AnyElement,
    bounds: InteractionBounds,
}

impl VisitorElement for RawDiffPointerLayer {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }
}

impl Element for RawDiffPointerLayer {
    fn name(&self) -> &'static str {
        "DiffPointerLayer"
    }
}

impl EventElement for RawDiffPointerLayer {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::ModifiersChanged(mods) => {
                self.state.shift_held.set(mods.shift);
                EventResult::ignored()
            }
            ElementEvent::PointerDown(info) => {
                let Some((rx, ry, rw, rh)) = self
                    .bounds
                    .get_bounds()
                    .map(|b| (b.x, b.y, b.width, b.height))
                    .or_else(|| self.state.viewport_rect.get())
                else {
                    return EventResult::ignored();
                };
                if info.pos.x < rx
                    || info.pos.x > rx + rw
                    || info.pos.y < ry
                    || info.pos.y > ry + rh
                {
                    return EventResult::ignored();
                }
                if info.button == PointerButton::Secondary {
                    (self.on_action)(DiffPointerAction::ContextMenu(info.pos));
                    return EventResult::consumed();
                }
                if info.button != PointerButton::Primary {
                    return EventResult::ignored();
                }

                let local = Vec2d {
                    x: info.pos.x - rx,
                    y: info.pos.y - ry,
                };
                let viewport = ResolvedSize {
                    width: rw,
                    height: rh,
                };
                let now = Instant::now();
                let click_count = {
                    let mut mem = self.state.last_click.borrow_mut();
                    let next = match mem.as_ref() {
                        Some(prev)
                            if now.duration_since(prev.at).as_millis() <= 420
                                && (prev.pos.x - info.pos.x).abs() <= 6.0
                                && (prev.pos.y - info.pos.y).abs() <= 6.0 =>
                        {
                            (prev.count % 3) + 1
                        }
                        _ => 1,
                    };
                    *mem = Some(ClickMemory {
                        at: now,
                        pos: info.pos,
                        count: next,
                    });
                    next
                };

                match self.hit.hit_test(local, viewport, None) {
                    HitTarget::Collapsed(block_idx) => {
                        self.state.dragging_side.set(None);
                        (self.on_action)(DiffPointerAction::ExpandBlock(block_idx));
                        EventResult::consumed()
                    }
                    HitTarget::Code { side, pos } => {
                        let shift = self.state.shift_held.get();
                        if click_count == 1 {
                            self.state.dragging_side.set(Some(side));
                        } else {
                            self.state.dragging_side.set(None);
                        }
                        (self.on_action)(DiffPointerAction::Press {
                            side,
                            pos,
                            click_count,
                            shift,
                        });
                        if info.source == PointerSource::Mouse {
                            EventResult::consumed()
                                .with_pointer_capture(PointerKey::new(info.source, info.id))
                        } else {
                            EventResult::consumed()
                        }
                    }
                    HitTarget::Gutter => {
                        self.state.dragging_side.set(None);
                        (self.on_action)(DiffPointerAction::Clear);
                        EventResult::ignored()
                    }
                }
            }
            ElementEvent::PointerMove(info) => {
                let Some(side) = self.state.dragging_side.get() else {
                    return EventResult::ignored();
                };
                let Some((rx, ry, rw, rh)) = self
                    .bounds
                    .get_bounds()
                    .map(|b| (b.x, b.y, b.width, b.height))
                    .or_else(|| self.state.viewport_rect.get())
                else {
                    return EventResult::ignored();
                };
                let local = Vec2d {
                    x: info.pos.x - rx,
                    y: info.pos.y - ry,
                };
                let viewport = ResolvedSize {
                    width: rw,
                    height: rh,
                };
                if let HitTarget::Code { pos, .. } = self.hit.hit_test(local, viewport, Some(side))
                {
                    (self.on_action)(DiffPointerAction::Drag { side, pos });
                }
                EventResult::consumed()
            }
            ElementEvent::PointerUp(info) => {
                if self.state.dragging_side.take().is_some() {
                    return EventResult::consumed()
                        .with_pointer_release(PointerKey::new(info.source, info.id));
                }
                EventResult::ignored()
            }
            ElementEvent::Cancel => {
                self.state.dragging_side.set(None);
                EventResult::ignored()
            }
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for RawDiffPointerLayer {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        self.bounds
            .measure(&ctx.canvas, ctx.scale, size.width, size.height);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for RawDiffPointerLayer {
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<InteractionDisagreement> {
        self.bounds.disagreement("DiffPointerLayer")
    }

    fn update(&self, ctx: &BuildContext) {
        let size = self.child.computed_size(ctx);
        self.bounds
            .measure(&ctx.canvas, ctx.scale, size.width, size.height);
        self.child.update(ctx);
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let size = self.child.computed_size(ctx);
        self.bounds
            .measure(&ctx.canvas, ctx.scale, size.width, size.height);
        if let Some(b) = self.bounds.get_bounds() {
            self.state
                .viewport_rect
                .set(Some((b.x, b.y, b.width, b.height)));
        }
        self.child.sync_paint_geometry(ctx);
        true
    }

    fn child_context<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
    ) -> Option<BuildContext<'a>> {
        std::ptr::eq(child, self.child.as_ref()).then(|| ctx.clone())
    }
}

impl Rebuildable for RawDiffPointerLayer {}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_text::diff::FileDiff;
    use std::collections::HashSet;

    fn at(row: usize, byte: usize) -> DiffPos {
        DiffPos { row, byte }
    }

    #[test]
    fn a_press_makes_a_caret_a_word_or_a_row_and_shift_stretches_on_its_own_side() {
        let line = "let value_25 = compute(25);";
        let caret = DiffSelection::pressed(DiffSide::Left, at(3, 6), 1, false, None, line);
        assert_eq!((caret.anchor, caret.focus), (at(3, 6), at(3, 6)));

        let word = DiffSelection::pressed(DiffSide::Left, at(3, 6), 2, false, None, line);
        assert_eq!((word.anchor, word.focus), (at(3, 4), at(3, 12)), "value_25");

        let row = DiffSelection::pressed(DiffSide::Left, at(3, 6), 3, false, None, line);
        assert_eq!((row.anchor, row.focus), (at(3, 0), at(3, line.len())));

        let stretched = DiffSelection::pressed(DiffSide::Left, at(5, 2), 1, true, Some(caret), "x");
        assert_eq!((stretched.anchor, stretched.focus), (at(3, 6), at(5, 2)));

        let elsewhere =
            DiffSelection::pressed(DiffSide::Right, at(5, 2), 1, true, Some(caret), "x");
        assert_eq!(
            (elsewhere.anchor, elsewhere.focus),
            (at(5, 2), at(5, 2)),
            "shift on the other side starts anew"
        );
    }

    #[test]
    fn a_drag_moves_the_focus_on_its_own_side_only() {
        let caret = DiffSelection::pressed(DiffSide::Left, at(1, 2), 1, false, None, "abcd");
        let dragged = caret
            .dragged(DiffSide::Left, at(4, 0))
            .expect("same side");
        assert_eq!((dragged.anchor, dragged.focus), (at(1, 2), at(4, 0)));
        assert_eq!(caret.dragged(DiffSide::Right, at(4, 0)), None);
    }

    #[test]
    fn the_text_of_a_selection_reads_only_its_rows_and_skips_those_with_none() {
        let rows = ["zero", "one", "two", "three"];
        let read = std::cell::RefCell::new(Vec::new());
        let row_text = |row: usize| {
            read.borrow_mut().push(row);
            (row != 2).then(|| rows[row])
        };
        let sel = DiffSelection {
            side: DiffSide::Left,
            anchor: at(3, 3),
            focus: at(1, 1),
        };
        assert_eq!(sel.text_of(rows.len(), row_text), "ne\nthr");
        assert_eq!(*read.borrow(), vec![1, 2, 3]);
        assert_eq!(DiffSelection::all_of(DiffSide::Left, 0, 0), None);
        let all = DiffSelection::all_of(DiffSide::Right, 4, 5).expect("rows");
        assert_eq!((all.anchor, all.focus), (at(0, 0), at(3, 5)));
    }

    fn sample_render() -> DiffRenderData {
        let diff = FileDiff::compute(
            "fn alpha() {\n    let x = 1;\n}\n",
            "fn beta() {\n    let x = 2;\n}\n",
        );
        let side_by_side = diff.side_by_side_layout(false, &HashSet::new());
        let unified = diff.unified_layout(false, &HashSet::new());
        DiffRenderData {
            left_tokens: vec![Vec::new(); diff.left_lines.len()],
            right_tokens: vec![Vec::new(); diff.right_lines.len()],
            max_left_cols: DiffRenderData::compute_max_cols(&diff.left_lines),
            max_right_cols: DiffRenderData::compute_max_cols(&diff.right_lines),
            diff,
            side_by_side,
            unified,
        }
    }

    #[test]
    fn extracts_single_and_multiline_selection_both_directions() {
        let data = sample_render();
        // Forward selection across lines 0 and 1 on the left side.
        let sel = DiffSelection {
            side: DiffSide::Left,
            anchor: DiffPos { row: 0, byte: 3 },
            focus: DiffPos { row: 1, byte: 10 },
        };
        assert_eq!(sel.extract_text(&data), "alpha() {\n    let x ");

        // Backward selection produces identical text.
        let rev = DiffSelection {
            side: DiffSide::Left,
            anchor: sel.focus,
            focus: sel.anchor,
        };
        assert_eq!(rev.extract_text(&data), "alpha() {\n    let x ");
    }

    #[test]
    fn word_range_selects_identifier_or_multibyte_word() {
        let line = "use aimer::range::Slider;";
        assert_eq!(&line[word_range_at(line, 19)], "Slider");
        assert_eq!(&line[word_range_at(line, 5)], "aimer");

        let utf8 = "let greeting = \"世界你好\";";
        let idx = utf8.find('世').expect("found");
        assert_eq!(&utf8[word_range_at(utf8, idx)], "世界你好");
    }

    #[test]
    fn byte_at_x_handles_tabs_and_bounds() {
        let line = "\tlet x = 1;";
        let char_w = 8.0;
        assert_eq!(byte_at_x(line, 0.0, char_w), 0);
        // Tab is 4 cells = 32px; midpoint is 16px, so x=33px lands at 'l' (byte 1).
        assert_eq!(byte_at_x(line, 33.0, char_w), 1);
        assert_eq!(byte_at_x(line, 500.0, char_w), line.len());
    }
}
