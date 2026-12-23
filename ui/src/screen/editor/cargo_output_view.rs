//! Read-only terminal viewport for integrated Cargo commands (e.g. `cargo check` via
//! `rust-analyzer`). Renders `CargoOutput`'s `saltty::terminal::Terminal` grid with full ANSI
//! colors, scrollback, text selection + copy, and clickable `path:line:col` file links.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use aimer::canvas::{
    Canvas, FontFamily, FontStyle, Rect, RenderColor, TextHorizontalAlign, TextOverflowMode,
};
use aimer::console::cursor::{CursorIcon, reset_cursor, set_cursor};
use aimer::cupid::utilities::Vec2d as CupidVec2d;
use aimer::events::element::{ElementEvent, KeyAction, Modifiers, NamedKey, PressureStage};
use aimer::events::pointer::PointerButton;
use aimer::{
    AnyElement, BuildContext, Color, Dimension, Drawable, Element, EventElement, EventResult,
    EventTreeRole, InteractionBounds, InteractionDisagreement, InteractionSource, LayoutElement,
    PointerKey, Rebuildable, ResolvedSize, Size, SizedBox, Vec2d, VisitorElement, Widget,
};
use refractor_workspace::cargo_output::CargoOutput;
use saltty::terminal::{CellFlags, GridPos, Selection, SelectionMode, TermColor};
use saltty::widget::TerminalTheme;

use super::terminal_link::{TerminalFileLink, VisibleTerminalLink, links_in_row};

/// Visual span of a hovered file link: `(visible_row, col_start, col_end)`.
type LinkSpan = (usize, usize, usize);

/// Selection endpoints in `(abs_row, col)` grid coordinates.
type GridSelection = ((usize, usize), (usize, usize));

/// Read-only terminal viewport widget backed by [`CargoOutput`].
pub(super) struct CargoOutputView {
    output: CargoOutput,
    workspace_root: PathBuf,
    font_family: FontFamily,
    font_size: f32,
    padding: f32,
    theme: TerminalTheme,
    link_color: Color,
    link_hover_color: Color,
    on_navigate: Rc<dyn Fn(TerminalFileLink)>,
}

impl CargoOutputView {
    const MEASURE_SAMPLE_100: &'static str = "MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        output: CargoOutput,
        workspace_root: PathBuf,
        font_family: FontFamily,
        font_size: f32,
        padding: f32,
        theme: TerminalTheme,
        link_color: Color,
        link_hover_color: Color,
        on_navigate: impl Fn(TerminalFileLink) + 'static,
    ) -> Self {
        Self {
            output,
            workspace_root,
            font_family,
            font_size: font_size.max(6.0),
            padding: padding.max(0.0),
            theme,
            link_color,
            link_hover_color,
            on_navigate: Rc::new(on_navigate),
        }
    }
}

impl Widget for CargoOutputView {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .to_element(ctx);
        AnyElement::new(RawCargoOutputView {
            output: self.output,
            workspace_root: self.workspace_root,
            font_family: self.font_family,
            font_size: self.font_size,
            padding: self.padding,
            theme: self.theme,
            link_color: self.link_color,
            link_hover_color: self.link_hover_color,
            on_navigate: self.on_navigate,
            child,
            bounds: InteractionBounds::new(),
            cell_metrics: Cell::new((0.0, 0.0, 0.0)),
            pointer_pos: Cell::new(None),
            hovered_span: Cell::new(None),
            selection: Cell::new(None),
            dragging: Cell::new(false),
            scroll_remainder_px: Cell::new(0.0),
            painted_state: Cell::new(None),
            scanned_gen: Cell::new(u64::MAX),
            visible_links: RefCell::new(Vec::new()),
            path_cache: RefCell::new(HashMap::new()),
            owns_cursor: Cell::new(false),
            force_stage: Cell::new(PressureStage::None),
        })
    }
}

struct RawCargoOutputView {
    output: CargoOutput,
    workspace_root: PathBuf,
    font_family: FontFamily,
    font_size: f32,
    padding: f32,
    theme: TerminalTheme,
    link_color: Color,
    link_hover_color: Color,
    on_navigate: Rc<dyn Fn(TerminalFileLink)>,
    child: AnyElement,
    bounds: InteractionBounds,
    cell_metrics: Cell<(f32, f32, f32)>,
    pointer_pos: Cell<Option<Vec2d>>,
    hovered_span: Cell<Option<LinkSpan>>,
    selection: Cell<Option<GridSelection>>,
    dragging: Cell<bool>,
    scroll_remainder_px: Cell<f32>,
    painted_state: Cell<Option<(u64, Option<LinkSpan>, Option<GridSelection>)>>,
    scanned_gen: Cell<u64>,
    visible_links: RefCell<Vec<VisibleTerminalLink>>,
    path_cache: RefCell<HashMap<(Option<PathBuf>, String), Option<PathBuf>>>,
    owns_cursor: Cell<bool>,
    force_stage: Cell<PressureStage>,
}

impl RawCargoOutputView {
    fn resolve_cell_metrics(&self, ctx: &BuildContext) -> (f32, f32, f32) {
        let cached = self.cell_metrics.get();
        if cached.0 > 0.0 && cached.1 > 0.0 {
            return cached;
        }
        let metrics = ctx.canvas.measure_text_metrics_styled(
            "M",
            self.font_size,
            1000.0,
            self.font_family,
            FontStyle::Normal,
            400,
        );
        let run_w = ctx.canvas.measure_text_styled(
            CargoOutputView::MEASURE_SAMPLE_100,
            self.font_size,
            self.font_family,
            FontStyle::Normal,
            400,
        );
        let cell_w = if run_w > 100.0 {
            run_w / 100.0
        } else if metrics.width > 1.0 {
            metrics.width
        } else {
            (self.font_size * 0.6).max(6.0)
        };
        let cell_h = if metrics.line_height > self.font_size * 0.8 {
            metrics.line_height.ceil()
        } else {
            (self.font_size * 1.35).ceil().max(10.0)
        };
        let baseline = if metrics.ascent > 1.0 {
            metrics.ascent + ((cell_h - metrics.line_height) * 0.5).max(0.0)
        } else {
            cell_h * 0.8
        };
        let resolved = (cell_w, cell_h, baseline);
        self.cell_metrics.set(resolved);
        resolved
    }

    fn sync_grid_size(&self, ctx: &BuildContext, size: ResolvedSize) {
        let (cell_w, cell_h, _) = self.resolve_cell_metrics(ctx);
        if cell_w > 0.0 && cell_h > 0.0 {
            let inner_w = (size.width - self.padding * 2.0).max(cell_w);
            let inner_h = (size.height - self.padding * 2.0).max(cell_h);
            let cols = (inner_w / cell_w).floor().max(1.0) as usize;
            let rows = (inner_h / cell_h).floor().max(1.0) as usize;
            self.output.resize(rows, cols);
        }
    }

    fn point_to_cell(&self, pos: Vec2d) -> Option<(usize, usize)> {
        let (cell_w, cell_h, _) = self.cell_metrics.get();
        if cell_w <= 0.0 || cell_h <= 0.0 {
            return None;
        }
        let bounds = self.bounds.get_bounds()?;
        let local_x = pos.x - bounds.x - self.padding;
        let local_y = pos.y - bounds.y - self.padding;
        if local_x < 0.0 || local_y < 0.0 {
            return None;
        }
        Some((
            (local_y / cell_h).floor() as usize,
            (local_x / cell_w).floor() as usize,
        ))
    }

    fn point_to_clamped_abs_cell(&self, pos: Vec2d) -> Option<(usize, usize)> {
        let (cell_w, cell_h, _) = self.cell_metrics.get();
        if cell_w <= 0.0 || cell_h <= 0.0 {
            return None;
        }
        let bounds = self.bounds.get_bounds()?;
        let local_x = (pos.x - bounds.x - self.padding).max(0.0);
        let local_y = (pos.y - bounds.y - self.padding).max(0.0);
        let vis_row = (local_y / cell_h).floor() as usize;
        let col = (local_x / cell_w).floor() as usize;
        self.output.with_terminal(|term| {
            let max_row = term.rows().saturating_sub(1);
            let max_col = term.cols().saturating_sub(1);
            let clamped_row = vis_row.min(max_row);
            let clamped_col = col.min(max_col);
            let abs_row = term.visible_to_abs_row(clamped_row);
            Some((abs_row, clamped_col))
        })
    }

    fn sync_visible_links(&self) {
        let current_gen = self.output.generation();
        if self.scanned_gen.get() == current_gen {
            return;
        }
        self.scanned_gen.set(current_gen);
        let mut links = self.visible_links.borrow_mut();
        links.clear();
        let mut cache = self.path_cache.borrow_mut();
        self.output.with_terminal(|term| {
            for vis_row in 0..term.rows() {
                let Some(row) = term.visible_row(vis_row) else {
                    continue;
                };
                links.extend(links_in_row(
                    row,
                    vis_row,
                    None,
                    &self.workspace_root,
                    &mut cache,
                ));
            }
        });
    }

    fn link_at_cell(&self, vis_row: usize, col: usize) -> Option<VisibleTerminalLink> {
        self.sync_visible_links();
        self.visible_links
            .borrow()
            .iter()
            .find(|item| {
                item.vis_row == vis_row && col >= item.link.col_start && col < item.link.col_end
            })
            .cloned()
    }

    fn clear_hover(&self) -> bool {
        let changed = self.hovered_span.replace(None).is_some();
        if self.owns_cursor.replace(false) {
            reset_cursor();
        }
        changed
    }

    fn update_hover(&self, pos: Vec2d, command_held: bool) -> (bool, bool) {
        if !command_held {
            return (self.clear_hover(), false);
        }
        let Some((vis_row, col)) = self.point_to_cell(pos) else {
            return (self.clear_hover(), false);
        };
        let next = self
            .link_at_cell(vis_row, col)
            .map(|item| (item.vis_row, item.link.col_start, item.link.col_end));
        let changed = self.hovered_span.replace(next) != next;
        if next.is_some() {
            set_cursor(CursorIcon::Pointer);
            self.owns_cursor.set(true);
            (changed, true)
        } else {
            if self.owns_cursor.replace(false) {
                reset_cursor();
            }
            (changed, false)
        }
    }

    fn resolve_fg(&self, color: TermColor, bold: bool, dim: bool) -> [u8; 4] {
        let mut rgba = match color {
            TermColor::Default => self.theme.foreground,
            TermColor::Indexed(idx) => {
                let idx = if bold && idx < 8 { idx + 8 } else { idx };
                indexed_color(&self.theme.ansi, idx)
            }
            TermColor::Rgb { r, g, b } => [r, g, b, 255],
        };
        if dim {
            rgba[3] = ((rgba[3] as f32) * 0.6) as u8;
        }
        rgba
    }

    fn resolve_bg(&self, color: TermColor) -> Option<[u8; 4]> {
        match color {
            TermColor::Default => None,
            TermColor::Indexed(idx) => Some(indexed_color(&self.theme.ansi, idx)),
            TermColor::Rgb { r, g, b } => Some([r, g, b, 255]),
        }
    }

    fn copy_selection(&self) -> bool {
        let Some((start, end)) = self.selection.get() else {
            return false;
        };
        let (start, end) = normalize_selection((start, end));
        let sel = Selection {
            anchor: GridPos {
                abs_row: start.0,
                col: start.1,
            },
            end: GridPos {
                abs_row: end.0,
                col: end.1,
            },
            mode: SelectionMode::Char,
        };
        let text = self
            .output
            .with_terminal(|term| term.extract_selection(&sel));
        if text.is_empty() {
            return false;
        }
        let _ = aimer::clipboard::clipboard::set_text(&text);
        true
    }
}

impl VisitorElement for RawCargoOutputView {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }
}

impl Element for RawCargoOutputView {
    fn name(&self) -> &'static str {
        "CargoOutputView"
    }
}

impl EventElement for RawCargoOutputView {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::PointerMove(info) => {
                let inside = self.bounds.is_inside(info.pos.x, info.pos.y);
                self.pointer_pos.set(inside.then_some(info.pos));
                if self.dragging.get()
                    && let Some((anchor, _)) = self.selection.get()
                    && let Some(head) = self.point_to_clamped_abs_cell(info.pos)
                {
                    self.selection.set(Some((anchor, head)));
                    return EventResult::consumed().with_redraw();
                }
                if !inside {
                    let changed = self.clear_hover();
                    return if changed {
                        EventResult::ignored().with_redraw()
                    } else {
                        EventResult::ignored()
                    };
                }
                let (changed, over_link) =
                    self.update_hover(info.pos, Modifiers::current().command());
                if over_link {
                    if changed {
                        EventResult::consumed().with_redraw()
                    } else {
                        EventResult::consumed()
                    }
                } else if changed {
                    EventResult::ignored().with_redraw()
                } else {
                    EventResult::ignored()
                }
            }
            ElementEvent::ModifiersChanged(mods) => {
                let changed = if let Some(pos) = self.pointer_pos.get() {
                    self.update_hover(pos, mods.command()).0
                } else {
                    self.clear_hover()
                };
                if changed {
                    aimer::events::window::request_animation_frame();
                }
                EventResult::ignored()
            }
            ElementEvent::PointerExited(_, _) => {
                self.pointer_pos.set(None);
                if self.clear_hover() {
                    EventResult::ignored().with_redraw()
                } else {
                    EventResult::ignored()
                }
            }
            ElementEvent::PointerDown(info) => {
                if !self.bounds.is_inside(info.pos.x, info.pos.y)
                    || info.button != PointerButton::Primary
                {
                    return EventResult::ignored();
                }
                self.pointer_pos.set(Some(info.pos));
                if Modifiers::current().command()
                    && let Some((vis_row, col)) = self.point_to_cell(info.pos)
                    && let Some(hit) = self.link_at_cell(vis_row, col)
                {
                    self.clear_hover();
                    (self.on_navigate)(hit.link);
                    return EventResult::consumed().with_redraw();
                }
                if let Some(cell) = self.point_to_clamped_abs_cell(info.pos) {
                    self.selection.set(Some((cell, cell)));
                    self.dragging.set(true);
                    return EventResult::consumed()
                        .with_redraw()
                        .with_pointer_capture(PointerKey::new(info.source, info.id));
                }
                EventResult::ignored()
            }
            ElementEvent::PointerUp(info) => {
                if self.dragging.replace(false) {
                    if let Some((a, b)) = self.selection.get()
                        && a == b
                    {
                        self.selection.set(None);
                    }
                    return EventResult::consumed()
                        .with_redraw()
                        .with_pointer_release(PointerKey::new(info.source, info.id));
                }
                EventResult::ignored()
            }
            ElementEvent::Pressure { pos, stage, .. } => {
                let before = self.force_stage.replace(*stage);
                if *stage == PressureStage::Force
                    && before != PressureStage::Force
                    && PressureStage::previous() != PressureStage::Force
                    && self.bounds.is_inside(pos.x, pos.y)
                    && let Some((vis_row, col)) = self.point_to_cell(*pos)
                    && let Some(hit) = self.link_at_cell(vis_row, col)
                {
                    self.clear_hover();
                    (self.on_navigate)(hit.link);
                    return EventResult::consumed().with_redraw();
                }
                EventResult::ignored()
            }
            ElementEvent::Scroll { delta, .. } => {
                let cell_h = self.cell_metrics.get().1.max(12.0);
                let mut rem = self.scroll_remainder_px.get();
                if (delta.y > 0.0 && rem < 0.0) || (delta.y < 0.0 && rem > 0.0) {
                    rem = 0.0;
                }
                rem += delta.y;
                let lines = (rem / cell_h).trunc() as isize;
                rem -= (lines as f32) * cell_h;
                self.scroll_remainder_px.set(rem);
                if lines != 0 {
                    self.output.with_terminal_mut(|term| {
                        term.scroll_viewport(lines);
                    });
                    self.output.mark_dirty();
                    return EventResult::consumed().with_redraw();
                }
                EventResult::consumed()
            }
            ElementEvent::KeyInput {
                key,
                action,
                modifiers,
            } => {
                if !matches!(action, KeyAction::Pressed | KeyAction::Repeat) {
                    return EventResult::ignored();
                }
                let is_copy = if cfg!(target_os = "macos") {
                    modifiers.command() && !modifiers.alt && !modifiers.ctrl
                } else {
                    modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.meta
                };
                if is_copy
                    && matches!(key, NamedKey::Other(name) if name.eq_ignore_ascii_case("c"))
                    && self.copy_selection()
                {
                    return EventResult::consumed();
                }
                EventResult::ignored()
            }
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for RawCargoOutputView {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        self.bounds
            .save(abs_x, abs_y, size.width, size.height);
        self.sync_grid_size(ctx, size);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for RawCargoOutputView {
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    fn update(&self, ctx: &BuildContext) {
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(abs_x, abs_y, size.width, size.height);
        self.sync_grid_size(ctx, size);
        self.child.update(ctx);
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(abs_x, abs_y, size.width, size.height);
        self.sync_grid_size(ctx, size);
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

    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        let current = (
            self.output.generation(),
            self.hovered_span.get(),
            self.selection.get(),
        );
        self.painted_state.get() != Some(current)
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        self.sync_visible_links();
        let hovered = self.hovered_span.get();
        let raw_selection = self.selection.get();
        self.painted_state
            .set(Some((self.output.generation(), hovered, raw_selection)));

        let size = self.child.computed_size(ctx);
        let canvas = Canvas::of(ctx);
        canvas.fill_rect(
            Rect::new(0.0, 0.0, size.width, size.height),
            self.theme.background,
        );

        let (cell_w, cell_h, baseline) = self.resolve_cell_metrics(ctx);
        if cell_w <= 0.0 || cell_h <= 0.0 {
            canvas.finish();
            return;
        }

        let links = self.visible_links.borrow();
        let selection = raw_selection.map(normalize_selection);
        let (lr, lg, lb, la) = self.link_color.to_rgba();
        let link_rgba = [lr, lg, lb, la];
        let (hr, hg, hb, ha) = self.link_hover_color.to_rgba();
        let link_hover_rgba = [hr, hg, hb, ha];

        self.output.with_terminal(|term| {
            let rows = term.rows();
            let cols = term.cols();

            for vis_row in 0..rows {
                let Some(row) = term.visible_row(vis_row) else {
                    continue;
                };
                let y = self.padding + (vis_row as f32) * cell_h;
                if y > size.height {
                    break;
                }
                let abs_row = term.visible_to_abs_row(vis_row);
                let cells = row.cells();
                let limit = cells.len().min(cols);

                // 1. Cell backgrounds and selection highlights.
                for (col_idx, cell) in cells.iter().enumerate().take(limit) {
                    let x = self.padding + (col_idx as f32) * cell_w;
                    let selected =
                        selection.is_some_and(|(s, e)| cell_in_selection(abs_row, col_idx, s, e));
                    if selected {
                        canvas.fill_rect(Rect::new(x, y, cell_w, cell_h), self.theme.selection);
                    } else {
                        let bg = if cell.style.flags.contains(CellFlags::INVERSE) {
                            Some(self.resolve_fg(cell.style.fg, false, false))
                        } else {
                            self.resolve_bg(cell.style.bg)
                        };
                        if let Some(bg) = bg {
                            canvas.fill_rect(Rect::new(x, y, cell_w, cell_h), bg);
                        }
                    }
                }

                // 2. Coalesced styled text runs.
                let mut col = 0;
                while col < limit {
                    let cell = &cells[col];
                    if cell.style.flags.is_wide_spacer() || cell.c == '\0' || cell.c == ' ' {
                        col += 1;
                        continue;
                    }
                    let link_hit = links.iter().find(|item| {
                        item.vis_row == vis_row
                            && col >= item.link.col_start
                            && col < item.link.col_end
                    });
                    let is_hovered = link_hit.is_some_and(|item| {
                        hovered == Some((item.vis_row, item.link.col_start, item.link.col_end))
                    });
                    let bold = cell.style.flags.contains(CellFlags::BOLD);
                    let italic = cell.style.flags.contains(CellFlags::ITALIC);
                    let dim = cell.style.flags.contains(CellFlags::DIM);
                    let fg = if link_hit.is_some() {
                        if is_hovered {
                            link_hover_rgba
                        } else {
                            link_rgba
                        }
                    } else if cell.style.flags.contains(CellFlags::INVERSE) {
                        self.theme.background
                    } else {
                        self.resolve_fg(cell.style.fg, bold, dim)
                    };

                    let start_col = col;
                    let mut run = String::new();
                    while col < limit {
                        let next = &cells[col];
                        if next.style.flags.is_wide_spacer() || next.c == '\0' {
                            break;
                        }
                        let next_link = links.iter().find(|item| {
                            item.vis_row == vis_row
                                && col >= item.link.col_start
                                && col < item.link.col_end
                        });
                        let next_hovered = next_link.is_some_and(|item| {
                            hovered == Some((item.vis_row, item.link.col_start, item.link.col_end))
                        });
                        let next_bold = next.style.flags.contains(CellFlags::BOLD);
                        let next_italic = next.style.flags.contains(CellFlags::ITALIC);
                        let next_dim = next.style.flags.contains(CellFlags::DIM);
                        let next_fg = if next_link.is_some() {
                            if next_hovered {
                                link_hover_rgba
                            } else {
                                link_rgba
                            }
                        } else if next.style.flags.contains(CellFlags::INVERSE) {
                            self.theme.background
                        } else {
                            self.resolve_fg(next.style.fg, next_bold, next_dim)
                        };
                        if next_fg != fg || next_bold != bold || next_italic != italic {
                            break;
                        }
                        run.push(next.c);
                        col += 1;
                    }

                    let trimmed_end = run.trim_end_matches(' ');
                    if !trimmed_end.is_empty() {
                        let x = self.padding + (start_col as f32) * cell_w;
                        let font_style = if italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        };
                        let weight = if bold { 700 } else { 400 };
                        canvas.draw_text_styled(
                            Arc::<str>::from(trimmed_end),
                            CupidVec2d::new(x, y + baseline),
                            self.font_size,
                            RenderColor::rgba8(fg[0], fg[1], fg[2], fg[3]),
                            None,
                            None,
                            TextOverflowMode::Clip,
                            TextHorizontalAlign::Left,
                            self.font_family,
                            font_style,
                            weight,
                            None,
                            true,
                        );
                    }
                }

                // 3. Underlines for clickable file links on this row.
                for item in links
                    .iter()
                    .filter(|item| item.vis_row == vis_row)
                {
                    if item.link.col_end <= item.link.col_start {
                        continue;
                    }
                    let is_hovered =
                        hovered == Some((item.vis_row, item.link.col_start, item.link.col_end));
                    let color = if is_hovered {
                        link_hover_rgba
                    } else {
                        link_rgba
                    };
                    let x = self.padding + (item.link.col_start as f32) * cell_w;
                    let w = ((item.link.col_end - item.link.col_start) as f32) * cell_w;
                    let underline_h = if is_hovered { 1.5 } else { 1.0 };
                    let underline_y = (y + cell_h - 2.0).max(y + baseline + 1.0);
                    canvas.fill_rect(Rect::new(x, underline_y, w, underline_h), color);
                }
            }
        });

        canvas.finish();
    }

    fn adopt_interaction_source(&self, source: InteractionSource) {
        self.bounds.adopt(source);
    }

    fn interaction_disagreement(&self) -> Option<InteractionDisagreement> {
        self.bounds.disagreement("CargoOutputView")
    }
}

impl Rebuildable for RawCargoOutputView {}

impl Drop for RawCargoOutputView {
    fn drop(&mut self) {
        if self.owns_cursor.replace(false) {
            reset_cursor();
        }
    }
}

fn normalize_selection((a, b): GridSelection) -> GridSelection {
    if a <= b { (a, b) } else { (b, a) }
}

fn cell_in_selection(row: usize, col: usize, start: (usize, usize), end: (usize, usize)) -> bool {
    (row, col) >= start && (row, col) <= end
}

fn indexed_color(ansi: &[[u8; 4]; 16], idx: u8) -> [u8; 4] {
    match idx {
        0..=15 => ansi[idx as usize],
        16..=231 => {
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let to_u8 = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [to_u8(r), to_u8(g), to_u8(b), 255]
        }
        232..=255 => {
            let gray = 8 + (idx - 232) * 10;
            [gray, gray, gray, 255]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::AimerApp;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::PhysicalSize;

    #[test]
    fn the_grid_fits_the_view_on_a_display_of_any_scale() {
        let grid = |scale: f64| {
            let output = CargoOutput::new();
            let view = CargoOutputView::new(
                output.clone(),
                PathBuf::new(),
                FontFamily::SANS_SERIF,
                13.0,
                8.0,
                TerminalTheme::default(),
                Color::WHITE,
                Color::WHITE,
                |_| {},
            );
            let mut app = AimerApp::start_headless_with(
                view,
                HeadlessOptions {
                    size: PhysicalSize::new((800.0 * scale) as u32, (400.0 * scale) as u32),
                    scale_factor: scale,
                },
            );
            app.pump_frames(3);
            output.with_terminal_mut(|term| (term.rows(), term.cols()))
        };
        let at_one = grid(1.0);
        assert!(at_one.0 > 5 && at_one.1 > 20, "{at_one:?}");
        assert_eq!(grid(2.0), at_one);
    }
}
