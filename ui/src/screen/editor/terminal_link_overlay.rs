//! Transparent overlay placed above `TerminalView` that decorates clickable file paths (e.g.
//! `src/main.rs:100:10`) with link color and underline, and supports `Cmd+Click` (or `Ctrl+Click`)
//! and macOS Force Click to navigate straight to that file and location in the editor.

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
use aimer::events::element::{ElementEvent, Modifiers, PressureStage};
use aimer::events::pointer::PointerButton;
use aimer::{
    AnyElement, BuildContext, Color, Dimension, Drawable, Element, EventElement, EventResult,
    EventTreeRole, InteractionBounds, InteractionDisagreement, InteractionSource, LayoutElement,
    Rebuildable, ResolvedSize, Size, SizedBox, Vec2d, VisitorElement, Widget,
};
use saltty::pty::TerminalSession;

use super::terminal_link::{TerminalFileLink, VisibleTerminalLink, links_in_row, parse_osc7_cwd};

/// Transparent overlay over `TerminalView` that decorates visible file paths with link color and
/// underline and invokes `on_navigate` on `Cmd+Click`/`Ctrl+Click` or macOS Force Click.
pub(super) struct TerminalLinkOverlay {
    session: Arc<TerminalSession>,
    workspace_root: PathBuf,
    font_family: FontFamily,
    font_size: f32,
    padding: f32,
    bg_color: Color,
    link_color: Color,
    link_hover_color: Color,
    on_navigate: Rc<dyn Fn(TerminalFileLink)>,
}

impl TerminalLinkOverlay {
    const MEASURE_SAMPLE_100: &'static str = "MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        session: Arc<TerminalSession>,
        workspace_root: PathBuf,
        font_family: FontFamily,
        font_size: f32,
        padding: f32,
        bg_color: Color,
        link_color: Color,
        link_hover_color: Color,
        on_navigate: impl Fn(TerminalFileLink) + 'static,
    ) -> Self {
        Self {
            session,
            workspace_root,
            font_family,
            font_size: font_size.max(6.0),
            padding: padding.max(0.0),
            bg_color,
            link_color,
            link_hover_color,
            on_navigate: Rc::new(on_navigate),
        }
    }
}

impl Widget for TerminalLinkOverlay {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .to_element(ctx);
        AnyElement::new(RawTerminalLinkOverlay {
            session: self.session,
            workspace_root: self.workspace_root,
            font_family: self.font_family,
            font_size: self.font_size,
            padding: self.padding,
            bg_color: self.bg_color,
            link_color: self.link_color,
            link_hover_color: self.link_hover_color,
            on_navigate: self.on_navigate,
            child,
            bounds: InteractionBounds::new(),
            cell_metrics: Cell::new((0.0, 0.0, 0.0)),
            pointer_pos: Cell::new(None),
            last_cell: Cell::new(None),
            hovered_span: Cell::new(None),
            painted_state: Cell::new(None),
            scanned_gen: Cell::new(u64::MAX),
            visible_links: RefCell::new(Vec::new()),
            path_cache: RefCell::new(HashMap::new()),
            owns_cursor: Cell::new(false),
            force_stage: Cell::new(PressureStage::None),
            consumed_click: Cell::new(false),
        })
    }
}

/// Visual span of a hovered file link: `(visible_row, col_start, col_end)`.
type LinkSpan = (usize, usize, usize);

struct RawTerminalLinkOverlay {
    session: Arc<TerminalSession>,
    workspace_root: PathBuf,
    font_family: FontFamily,
    font_size: f32,
    padding: f32,
    bg_color: Color,
    link_color: Color,
    link_hover_color: Color,
    on_navigate: Rc<dyn Fn(TerminalFileLink)>,
    child: AnyElement,
    bounds: InteractionBounds,
    /// Cached `(cell_w, cell_h, baseline)` matching `saltty::widget::TerminalView`.
    cell_metrics: Cell<(f32, f32, f32)>,
    pointer_pos: Cell<Option<Vec2d>>,
    last_cell: Cell<Option<(usize, usize)>>,
    hovered_span: Cell<Option<LinkSpan>>,
    /// `(session_generation, hovered_span)` that was last painted.
    painted_state: Cell<Option<(u64, Option<LinkSpan>)>>,
    /// `session.generation()` when `visible_links` was last scanned.
    scanned_gen: Cell<u64>,
    visible_links: RefCell<Vec<VisibleTerminalLink>>,
    path_cache: RefCell<HashMap<(Option<PathBuf>, String), Option<PathBuf>>>,
    owns_cursor: Cell<bool>,
    force_stage: Cell<PressureStage>,
    consumed_click: Cell<bool>,
}

impl RawTerminalLinkOverlay {
    /// Matches `saltty::widget::TerminalView::resolve_cell_metrics` so cell hit-testing and
    /// recolored text align 1:1 with the rendered terminal grid.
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
            TerminalLinkOverlay::MEASURE_SAMPLE_100,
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
            metrics.ascent
        } else {
            self.font_size * 0.82
        };
        self.cell_metrics
            .set((cell_w, cell_h, baseline));
        (cell_w, cell_h, baseline)
    }

    /// Refreshes `visible_links` when the terminal session generation has advanced.
    fn sync_visible_links(&self) {
        let generation = self.session.generation();
        if self.scanned_gen.get() == generation {
            return;
        }
        self.scanned_gen.set(generation);
        let mut cache = self.path_cache.borrow_mut();
        let workspace_root = &self.workspace_root;
        let scanned = self.session.with_terminal(|term| {
            let cwd = term.cwd().and_then(parse_osc7_cwd);
            let rows = term.rows();
            let live_cursor =
                (term.viewport_offset() == 0 && term.modes().cursor_visible).then(|| term.cursor());
            let mut found = Vec::new();
            for vis_row in 0..rows {
                let Some(row) = term.visible_row(vis_row) else {
                    continue;
                };
                for mut item in
                    links_in_row(row, vis_row, cwd.as_deref(), workspace_root, &mut cache)
                {
                    if let Some(cursor) = live_cursor {
                        if cursor.row == vis_row
                            && cursor.col >= item.link.col_start
                            && cursor.col < item.link.col_end
                        {
                            // Keep the live terminal cursor visible when editing a path at the prompt.
                            item.default_bg = false;
                        }
                    }
                    found.push(item);
                }
            }
            found
        });
        *self.visible_links.borrow_mut() = scanned;
    }

    fn point_to_cell(&self, pos: Vec2d) -> Option<(usize, usize)> {
        let (cell_w, cell_h, _) = self.cell_metrics.get();
        if cell_w <= 0.0 || cell_h <= 0.0 {
            return None;
        }
        let bounds = self.bounds.get_bounds()?;
        if !self.bounds.is_inside(pos.x, pos.y) {
            return None;
        }
        let local_x = pos.x - bounds.x - self.padding;
        let local_y = pos.y - bounds.y - self.padding;
        if local_x < 0.0 || local_y < 0.0 {
            return None;
        }
        let col = (local_x / cell_w).floor() as usize;
        let row = (local_y / cell_h).floor() as usize;
        let (rows, cols) = self
            .session
            .with_terminal(|t| (t.rows(), t.cols()));
        (row < rows && col < cols).then_some((row, col))
    }

    fn resolve_link_at_cell(&self, vis_row: usize, col: usize) -> Option<TerminalFileLink> {
        self.sync_visible_links();
        self.visible_links
            .borrow()
            .iter()
            .find(|item| {
                item.vis_row == vis_row && col >= item.link.col_start && col < item.link.col_end
            })
            .map(|item| item.link.clone())
    }

    fn resolve_link_at(&self, pos: Vec2d) -> Option<TerminalFileLink> {
        let (vis_row, col) = self.point_to_cell(pos)?;
        self.resolve_link_at_cell(vis_row, col)
    }

    fn clear_hover(&self) -> bool {
        self.last_cell.set(None);
        if self.owns_cursor.replace(false) {
            reset_cursor();
        }
        self.hovered_span.replace(None).is_some()
    }

    /// Re-evaluates the hovered file link for `pos` while the command modifier is held.
    /// Returns `(changed, is_over_link)`.
    fn update_hover(&self, pos: Vec2d, cmd_held: bool) -> (bool, bool) {
        if !cmd_held {
            return (self.clear_hover(), false);
        }
        let Some((vis_row, col)) = self.point_to_cell(pos) else {
            return (self.clear_hover(), false);
        };
        if self.last_cell.get() == Some((vis_row, col))
            && self.scanned_gen.get() == self.session.generation()
        {
            let over = self.hovered_span.get().is_some();
            if over {
                set_cursor(CursorIcon::Pointer);
                self.owns_cursor.set(true);
            }
            return (false, over);
        }
        self.last_cell.set(Some((vis_row, col)));
        let next = self
            .resolve_link_at_cell(vis_row, col)
            .map(|link| (vis_row, link.col_start, link.col_end));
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
}

impl VisitorElement for RawTerminalLinkOverlay {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }
}

impl Element for RawTerminalLinkOverlay {
    fn name(&self) -> &'static str {
        "TerminalLinkOverlay"
    }
}

impl EventElement for RawTerminalLinkOverlay {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn occludes_pointer_at(&self, _pos: Vec2d) -> bool {
        false
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::PointerMove(info) => {
                let inside = self.bounds.is_inside(info.pos.x, info.pos.y);
                self.pointer_pos.set(inside.then_some(info.pos));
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
                    // Consume so the framework keeps the pointer cursor up over the file link.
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
                if info.button == PointerButton::Primary
                    && Modifiers::current().command()
                    && self.bounds.is_inside(info.pos.x, info.pos.y)
                {
                    if let Some(link) = self.resolve_link_at(info.pos) {
                        self.consumed_click.set(true);
                        self.clear_hover();
                        (self.on_navigate)(link);
                        return EventResult::consumed().with_redraw();
                    }
                }
                EventResult::ignored()
            }
            ElementEvent::PointerUp(_) => {
                if self.consumed_click.replace(false) {
                    return EventResult::consumed();
                }
                EventResult::ignored()
            }
            ElementEvent::Pressure { pos, stage, .. } => {
                let before = self.force_stage.replace(*stage);
                if *stage == PressureStage::Force
                    && before != PressureStage::Force
                    && PressureStage::previous() != PressureStage::Force
                    && self.bounds.is_inside(pos.x, pos.y)
                {
                    if let Some(link) = self.resolve_link_at(*pos) {
                        self.clear_hover();
                        (self.on_navigate)(link);
                        return EventResult::consumed().with_redraw();
                    }
                }
                EventResult::ignored()
            }
            _ => EventResult::ignored(),
        }
    }
}

impl LayoutElement for RawTerminalLinkOverlay {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for RawTerminalLinkOverlay {
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    fn update(&self, ctx: &BuildContext) {
        let _ = self.resolve_cell_metrics(ctx);
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
        self.child.update(ctx);
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let _ = self.resolve_cell_metrics(ctx);
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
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
        let current = (self.session.generation(), self.hovered_span.get());
        self.painted_state.get() != Some(current)
    }

    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint(&self, ctx: &BuildContext) {
        self.sync_visible_links();
        let hovered = self.hovered_span.get();
        // The generation that was scanned, not the current one: output that arrived
        // since the scan has to be scanned and painted too.
        self.painted_state
            .set(Some((self.scanned_gen.get(), hovered)));

        let links = self.visible_links.borrow();
        let (cell_w, cell_h, baseline) = self.resolve_cell_metrics(ctx);

        let (bg_r, bg_g, bg_b, bg_a) = self.bg_color.to_rgba();
        let bg = [bg_r, bg_g, bg_b, bg_a];
        // Committed even with no link to draw: a paint that commits nothing keeps
        // the previous list on screen.
        let canvas = Canvas::of(ctx);

        for item in links.iter() {
            let span = (item.vis_row, item.link.col_start, item.link.col_end);
            if item.link.col_end <= item.link.col_start {
                continue;
            }
            let is_hovered = hovered == Some(span);
            let color = if is_hovered {
                self.link_hover_color
            } else {
                self.link_color
            };
            let (r, g, b, a) = color.to_rgba();
            let fg = [r, g, b, a];

            let x = self.padding + item.link.col_start as f32 * cell_w;
            let y = self.padding + item.vis_row as f32 * cell_h;
            let width = (item.link.col_end - item.link.col_start) as f32 * cell_w;

            if item.default_bg {
                canvas.fill_rect(Rect::new(x, y, width, cell_h), bg);
                canvas.draw_text_styled(
                    Arc::<str>::from(item.text.as_str()),
                    CupidVec2d::new(x, y + baseline),
                    self.font_size,
                    RenderColor::rgba8(r, g, b, a),
                    None,
                    None,
                    TextOverflowMode::Clip,
                    TextHorizontalAlign::Left,
                    self.font_family,
                    FontStyle::Normal,
                    400,
                    None,
                    true,
                );
            }

            let underline_h = if is_hovered { 1.5 } else { 1.0 };
            let underline_y = (y + cell_h - 2.0).max(y + baseline + 1.0);
            canvas.fill_rect(Rect::new(x, underline_y, width, underline_h), fg);
        }

        canvas.finish();
    }

    fn adopt_interaction_source(&self, source: InteractionSource) {
        self.bounds.adopt(source);
    }

    fn interaction_disagreement(&self) -> Option<InteractionDisagreement> {
        self.bounds.disagreement("TerminalLinkOverlay")
    }
}

impl Rebuildable for RawTerminalLinkOverlay {}

#[cfg(all(test, unix))]
mod tests {
    use aimer::AimerApp;
    use aimer::cupid::draw_cmd::{DrawCommand, RenderOp};
    use refractor_base::scratch::Scratch;
    use saltty::pty::PtyConfig;

    use super::*;

    /// How many pieces of text the whole frame draws.
    fn drawn_texts<W: Widget + 'static>(app: &aimer::quiver::HeadlessAimerApp<W>) -> usize {
        app.render_ops()
            .iter()
            .filter_map(|op| match op {
                RenderOp::Draw(item) => Some(item.snapshot()),
                _ => None,
            })
            .flat_map(|list| list.commands.to_vec())
            .filter(|command| matches!(command, DrawCommand::DrawText { .. }))
            .count()
    }

    #[test]
    fn erases_the_decoration_once_the_last_link_scrolls_away() {
        let root = Scratch::new("terminal-link-overlay");
        std::fs::write(root.0.join("notes.txt"), "notes\n").expect("write notes.txt");
        // A shell that prints nothing, so only the test feeds the terminal.
        let mut config = PtyConfig::new(5, 40);
        config.program = Some("/bin/sh".to_string());
        config.args = vec!["-c".to_string(), "true".to_string()];
        let session = Arc::new(TerminalSession::spawn(config, None).expect("spawn /bin/sh"));

        let mut app = AimerApp::start_headless(TerminalLinkOverlay::new(
            Arc::clone(&session),
            root.0.clone(),
            FontFamily::MONOSPACE,
            14.0,
            8.0,
            Color::BLACK,
            Color::RED,
            Color::BLUE,
            |_| {},
        ));
        let mut show = |output: &str| {
            session.with_terminal_mut(|term| term.feed(output.as_bytes()));
            session.mark_dirty();
            app.render_frame();
            drawn_texts(&app)
        };

        let cwd = format!("\x1b]7;{}\x07", root.0.display());
        assert_eq!(
            show(&format!("{cwd}notes.txt\r\n")),
            1,
            "the link is decorated"
        );
        assert_eq!(show("\x1b[2J\x1b[H"), 0, "no link is left to decorate");
    }
}
