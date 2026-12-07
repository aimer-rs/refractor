//! The Diff editor tab view: toolbar, revision sub-header, synchronized side-by-side /
//! unified diff viewport, text selection, and clipboard copy.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use aimer::animation::{AnimatedPaint, AnimationController, PaintPresentation, curves};
use aimer::style::{LayoutSpacing, TextAlign, Theme};
use aimer::time::Duration;
use aimer::{
    AnyWidget, BuildContext, Column, Container, ContextMenu, ContextMenuItem, ContextMenuShape,
    CustomPaint, Dimension, Expanded, FocusNode, Focusable, ProviderContext, ProviderHandle, Row,
    ScrollAxis, ScrollBehavior, ScrollController, Scrollable, Shortcuts, SizedBox, Stack, State,
    StateUpdater, StateView, StatefulWidget, Text, Vec2d, Widget, ZeroSizedBox, list,
};

use super::context_menu;

use refractor_text::syntax::SyntaxPalette;
use refractor_workspace::workspace::diff::{DiffViewMode, LoadedDiff};
use refractor_workspace::workspace::{Workspace, notifier};
use refractor_base::settings::{Settings, ThemeMode};
use crate::fonts;
use crate::screen::editor::conflict_view::ConflictView;
use crate::screen::editor::diff_canvas::{
    DiffCanvasPainter, DiffColors, DiffPulsePainter, DiffRenderData, SIDE_GUTTER_WIDTH,
    UNIFIED_GUTTER_WIDTH,
};
use crate::screen::editor::diff_highlight::highlight_lines;
use crate::screen::editor::diff_selection::{
    DiffPointerAction, DiffPointerLayer, DiffPointerState, DiffPos, DiffSelection, DiffSide,
    HitContext, row_text, word_range_at,
};
use crate::screen::editor::diff_toolbar::{
    DiffToolbarActions, ToolbarButtonId, diff_subheader, diff_toolbar, diff_toolbar_tooltip,
};
use crate::theme::CodeTheme;

/// Line height multiplier relative to the editor font size.
const LINE_HEIGHT_RATIO: f32 = 1.55;
/// Extra blank rows below the last line so the bottom of the file breathes.
const BOTTOM_PAD_ROWS: f32 = 6.0;
/// Duration of the pink highlight pulse when jumping to the next or previous difference.
const HUNK_PULSE_DURATION: Duration = Duration::from_millis(520);

/// Smooth pulse curve for difference navigation: fast ramp up, ease-out fade to 0.
pub(crate) fn pulse_intensity(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 || t >= 1.0 {
        return 0.0;
    }
    const PEAK: f32 = 0.18;
    if t < PEAK {
        let u = t / PEAK;
        u * (2.0 - u)
    } else {
        let u = 1.0 - (t - PEAK) / (1.0 - PEAK);
        u * u
    }
}

#[derive(Clone)]
struct CacheKey {
    revision: u64,
    theme_mode: ThemeMode,
    collapse_unchanged: bool,
    expand_gen: u64,
}

impl PartialEq for CacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.theme_mode == other.theme_mode
            && self.collapse_unchanged == other.collapse_unchanged
            && self.expand_gen == other.expand_gen
    }
}

enum CachedPayload {
    Text {
        rel_path: PathBuf,
        abs_path: PathBuf,
        left_label: String,
        right_label: String,
        render: Rc<DiffRenderData>,
    },
    Conflict {
        rel_path: PathBuf,
        abs_path: PathBuf,
        ours_label: String,
        theirs_label: String,
        model: refractor_text::merge::MergeModel,
    },
    Binary {
        rel_path: PathBuf,
        abs_path: PathBuf,
        left_label: String,
        right_label: String,
    },
    Error {
        rel_path: PathBuf,
        message: String,
    },
    Empty,
}

struct DiffCache {
    key: Option<CacheKey>,
    payload: CachedPayload,
}

/// The read-only Diff viewer shown inside the editor area when [`Workspace::DIFF_TAB`] is active.
#[derive(Clone, StatefulWidget)]
pub struct DiffView;

struct DiffViewState {
    focus: FocusNode,
    pointer_state: Rc<DiffPointerState>,
    scroll: ScrollController,
    scroll_left_x: ScrollController,
    scroll_right_x: ScrollController,
    /// Guard against re-entrant horizontal scroll synchronization between left and right panes.
    syncing_x: Rc<Cell<bool>>,
    scroll_y: f32,
    scroll_x: f32,
    current_hunk: Option<usize>,
    pulse_controller: AnimationController,
    hovered_tool: Option<ToolbarButtonId>,
    selection: Option<DiffSelection>,
    last_revision: u64,
    last_collapse: bool,
    last_mode: DiffViewMode,
    expanded_blocks: HashSet<usize>,
    expand_gen: u64,
    cache: Rc<RefCell<DiffCache>>,
}

impl State<DiffView> for DiffViewState {
    fn create(_widget: DiffView) -> Self {
        Self {
            focus: FocusNode::new(),
            pointer_state: Rc::default(),
            scroll: ScrollController::new(),
            scroll_left_x: ScrollController::new(),
            scroll_right_x: ScrollController::new(),
            syncing_x: Rc::new(Cell::new(false)),
            scroll_y: 0.0,
            scroll_x: 0.0,
            current_hunk: None,
            pulse_controller: AnimationController::new(HUNK_PULSE_DURATION, curves::LINEAR),
            hovered_tool: None,
            selection: None,
            last_revision: 0,
            last_collapse: false,
            last_mode: DiffViewMode::SideBySide,
            expanded_blocks: HashSet::new(),
            expand_gen: 0,
            cache: Rc::new(RefCell::new(DiffCache {
                key: None,
                payload: CachedPayload::Empty,
            })),
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.focus.request_focus();
        let up_v = updater.clone();
        self.scroll.on_scroll(move |offset: Vec2d| {
            let y = offset.y.max(0.0);
            up_v.set_state(move |state| {
                if (state.scroll_y - y).abs() >= 0.25 {
                    state.scroll_y = y;
                }
            });
        });

        // Synchronized horizontal scrolling: scrolling either pane horizontally drives both panes
        // together in lockstep.
        let up_lx = updater.clone();
        let sync_l = Rc::clone(&self.syncing_x);
        let peer_r = self.scroll_right_x.clone();
        self.scroll_left_x.on_scroll(move |offset: Vec2d| {
            if sync_l.get() {
                return;
            }
            let x = offset.x.max(0.0);
            sync_l.set(true);
            peer_r.jump_to(Vec2d { x, y: 0.0 });
            sync_l.set(false);
            up_lx.set_state(move |state| {
                if (state.scroll_x - x).abs() >= 0.25 {
                    state.scroll_x = x;
                }
            });
        });

        let up_rx = updater;
        let sync_r = Rc::clone(&self.syncing_x);
        let peer_l = self.scroll_left_x.clone();
        self.scroll_right_x.on_scroll(move |offset: Vec2d| {
            if sync_r.get() {
                return;
            }
            let x = offset.x.max(0.0);
            sync_r.set(true);
            peer_l.jump_to(Vec2d { x, y: 0.0 });
            sync_r.set(false);
            up_rx.set_state(move |state| {
                if (state.scroll_x - x).abs() >= 0.25 {
                    state.scroll_x = x;
                }
            });
        });
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let settings =
            ctx.select::<Settings, (ThemeMode, f32)>(|s| (s.theme(), s.font_size() as f32));
        let (theme_mode, font_size) = settings;
        let line_height = (font_size * LINE_HEIGHT_RATIO).round().max(18.0);

        let session_meta = ctx.select::<Workspace, Option<(u64, usize, usize, DiffViewMode, bool)>>(
            |space| {
                space.diff_session.as_ref().map(|s| {
                    (
                        s.revision,
                        s.current_file,
                        s.files.len(),
                        s.mode,
                        s.collapse_unchanged,
                    )
                })
            },
        );

        let Some((revision, file_index, file_count, mode, collapse_unchanged)) = session_meta
        else {
            return Container::new()
                .color(theme.editor)
                .child(empty_notice("No diff open", theme))
                .boxed();
        };

        // Reset per-file scroll/hunk/selection/expanded state when switching files or sources.
        let mut expanded_blocks = this.expanded_blocks.clone();
        let mut expand_gen = this.expand_gen;
        let mut current_hunk = this.current_hunk;
        let mut selection = this.selection;
        let mut effective_scroll_y = this.scroll_y;
        let mut effective_scroll_x = this.scroll_x;
        if this.last_revision != revision {
            this.focus.request_focus();
            this.pulse_controller.reset();
            expanded_blocks.clear();
            expand_gen = expand_gen.wrapping_add(1);
            current_hunk = None;
            selection = None;
            effective_scroll_y = 0.0;
            effective_scroll_x = 0.0;
            this.scroll.jump_to(Vec2d::ZERO);
            this.syncing_x.set(true);
            this.scroll_left_x.jump_to(Vec2d::ZERO);
            this.scroll_right_x.jump_to(Vec2d::ZERO);
            this.syncing_x.set(false);
            this.set_state(move |state| {
                state.last_revision = revision;
                state.last_collapse = collapse_unchanged;
                state.last_mode = mode;
                state.scroll_y = 0.0;
                state.scroll_x = 0.0;
                state.current_hunk = None;
                state.selection = None;
                state.expanded_blocks.clear();
                state.expand_gen = expand_gen;
            });
        } else if this.last_collapse != collapse_unchanged || this.last_mode != mode {
            effective_scroll_y = 0.0;
            effective_scroll_x = 0.0;
            selection = None;
            this.scroll.jump_to(Vec2d::ZERO);
            this.syncing_x.set(true);
            this.scroll_left_x.jump_to(Vec2d::ZERO);
            this.scroll_right_x.jump_to(Vec2d::ZERO);
            this.syncing_x.set(false);
            this.set_state(move |state| {
                state.last_collapse = collapse_unchanged;
                state.last_mode = mode;
                state.scroll_y = 0.0;
                state.scroll_x = 0.0;
                state.selection = None;
            });
        }

        // Refresh cached diff + syntax tokens only when key changes.
        let key = CacheKey {
            revision,
            theme_mode,
            collapse_unchanged,
            expand_gen,
        };
        {
            let mut cache = this.cache.borrow_mut();
            if cache.key.as_ref() != Some(&key) {
                let loaded = store.read().load_active_diff();
                cache.payload = match loaded {
                    LoadedDiff::Text {
                        rel_path,
                        abs_path,
                        left_label,
                        right_label,
                        diff,
                    } => {
                        let palette = SyntaxPalette::for_mode(theme_mode);
                        let left_tokens =
                            highlight_lines(&diff.left_lines, &rel_path, palette, theme.code);
                        let right_tokens =
                            highlight_lines(&diff.right_lines, &rel_path, palette, theme.code);
                        let side_by_side =
                            diff.side_by_side_layout(collapse_unchanged, &expanded_blocks);
                        let unified = diff.unified_layout(collapse_unchanged, &expanded_blocks);
                        let max_left_cols = DiffRenderData::compute_max_cols(&diff.left_lines);
                        let max_right_cols = DiffRenderData::compute_max_cols(&diff.right_lines);
                        CachedPayload::Text {
                            rel_path,
                            abs_path,
                            left_label,
                            right_label,
                            render: Rc::new(DiffRenderData {
                                diff,
                                left_tokens,
                                right_tokens,
                                side_by_side,
                                unified,
                                max_left_cols,
                                max_right_cols,
                            }),
                        }
                    }
                    LoadedDiff::Conflict {
                        rel_path,
                        abs_path,
                        ours_label,
                        theirs_label,
                        model,
                    } => CachedPayload::Conflict {
                        rel_path,
                        abs_path,
                        ours_label,
                        theirs_label,
                        model,
                    },
                    LoadedDiff::Binary {
                        rel_path,
                        abs_path,
                        left_label,
                        right_label,
                    } => CachedPayload::Binary {
                        rel_path,
                        abs_path,
                        left_label,
                        right_label,
                    },
                    LoadedDiff::Error { rel_path, message } => {
                        CachedPayload::Error { rel_path, message }
                    }
                    LoadedDiff::Empty => CachedPayload::Empty,
                };
                cache.key = Some(key);
            }
        }

        let cache_ref = this.cache.borrow();
        if let CachedPayload::Conflict {
            rel_path,
            abs_path,
            ours_label,
            theirs_label,
            model,
        } = &cache_ref.payload
        {
            let view = ConflictView {
                revision,
                file_index,
                file_count,
                rel_path: rel_path.clone(),
                abs_path: abs_path.clone(),
                ours_label: ours_label.clone(),
                theirs_label: theirs_label.clone(),
                initial_model: model.clone(),
            };
            drop(cache_ref);
            return view.boxed();
        }
        let (diff_count, abs_path_opt, subheader_info, render_opt, notice_opt) =
            match &cache_ref.payload {
                CachedPayload::Conflict { .. } => unreachable!(),
                CachedPayload::Text {
                    rel_path,
                    abs_path,
                    left_label,
                    right_label,
                    render,
                } => (
                    render.diff.difference_count(),
                    Some(abs_path.clone()),
                    Some((rel_path.clone(), left_label.clone(), right_label.clone())),
                    Some(Rc::clone(render)),
                    None,
                ),
                CachedPayload::Binary {
                    rel_path,
                    abs_path,
                    left_label,
                    right_label,
                } => (
                    0,
                    Some(abs_path.clone()),
                    Some((rel_path.clone(), left_label.clone(), right_label.clone())),
                    None,
                    Some("Binary file cannot be displayed in text diff".to_string()),
                ),
                CachedPayload::Error { rel_path, message } => (
                    0,
                    None,
                    Some((rel_path.clone(), "Error".to_string(), String::new())),
                    None,
                    Some(message.clone()),
                ),
                CachedPayload::Empty => (
                    0,
                    None,
                    None,
                    None,
                    Some("No changed files in this diff".to_string()),
                ),
            };
        drop(cache_ref);

        // Hunk navigation callbacks with smooth highlight pulse.
        let make_step_hunk = |delta: isize| {
            let render = render_opt.clone();
            let scroll = this.scroll.clone();
            let pulse_controller = this.pulse_controller.clone();
            Rc::new(move || {
                let Some(render) = render.as_ref() else {
                    return;
                };
                let count = render.diff.hunks.len();
                if count == 0 {
                    return;
                }
                let next = match current_hunk {
                    Some(cur) => (cur as isize + delta).rem_euclid(count as isize) as usize,
                    None if delta >= 0 => 0,
                    None => count - 1,
                };
                let target_row = match mode {
                    DiffViewMode::SideBySide => {
                        render.side_by_side.hunk_master_row(next).unwrap_or(0.0)
                    }
                    DiffViewMode::Unified => {
                        render.unified.hunk_starts.get(next).copied().unwrap_or(0) as f32
                    }
                };
                let target_y = ((target_row - 3.0).max(0.0)) * line_height;
                scroll.jump_to(Vec2d { x: 0.0, y: target_y });

                pulse_controller.reset();
                pulse_controller.forward_from_first_tick();
                this.set_state(move |state| {
                    state.current_hunk = Some(next);
                    state.scroll_y = target_y;
                });
            }) as Rc<dyn Fn()>
        };

        let on_jump_to_source: Rc<dyn Fn()> = {
            let store = store.clone();
            let abs_path = abs_path_opt.clone();
            let render = render_opt.clone();
            Rc::new(move || {
                let Some(path) = abs_path.as_ref() else {
                    return;
                };
                if !path.is_file() {
                    return;
                }
                let target_line = render.as_ref().and_then(|r| {
                    let idx = current_hunk.unwrap_or(0);
                    r.diff.hunks.get(idx).map(|h| h.right_range.start + 1)
                });
                let notify = notifier(&store);
                store.update(|space| {
                    if let Some(line) = target_line {
                        let _ = space.go_to_line(path, line.saturating_sub(1), 0, 0, notify);
                    } else {
                        let _ = space.open(path, notify);
                    }
                });
            })
        };

        // Copy & Select All actions shared by keyboard shortcuts and right-click context menu.
        let copy_selection: Rc<dyn Fn()> = {
            let render = render_opt.clone();
            Rc::new(move || {
                let (Some(render), Some(sel)) = (render.as_ref(), selection) else {
                    return;
                };
                if sel.is_empty() {
                    return;
                }
                let text = sel.extract_text(render);
                if !text.is_empty() {
                    let _ = aimer::native::clipboard::set_text(&text);
                }
            })
        };

        let select_all_action: Rc<dyn Fn()> = {
            let render = render_opt.clone();
            let focus = this.focus.clone();
            Rc::new(move || {
                let Some(render) = render.as_ref() else {
                    return;
                };
                focus.request_focus();
                let side = selection.map(|s| s.side).unwrap_or(match mode {
                    DiffViewMode::SideBySide => DiffSide::Right,
                    DiffViewMode::Unified => DiffSide::Unified,
                });
                if let Some(all) = DiffSelection::select_all(side, render) {
                    this.set_state(move |state| {
                        state.selection = Some(all);
                    });
                }
            })
        };

        let prev_hunk = make_step_hunk(-1);
        let next_hunk = make_step_hunk(1);

        let toolbar = diff_toolbar(
            theme,
            store.clone(),
            file_index,
            file_count,
            diff_count,
            current_hunk,
            mode,
            collapse_unchanged,
            DiffToolbarActions {
                on_prev_hunk: Rc::clone(&prev_hunk),
                on_next_hunk: Rc::clone(&next_hunk),
                on_jump_to_source: Rc::clone(&on_jump_to_source),
                on_hover: Rc::new(move |hovered| {
                    this.set_state(move |state| {
                        if state.hovered_tool != hovered {
                            state.hovered_tool = hovered;
                        }
                    });
                }),
            },
        );

        let mut rows: Vec<AnyWidget> = vec![toolbar.boxed()];
        if let Some((rel_path, left_label, right_label)) = subheader_info {
            rows.push(diff_subheader(theme, mode, &rel_path, &left_label, &right_label).boxed());
        }

        let body: AnyWidget = if let Some(render) = render_opt {
            let total_rows = match mode {
                DiffViewMode::SideBySide => render.side_by_side.master_rows,
                DiffViewMode::Unified => render.unified.rows.len() as f32,
            };
            let content_height = ((total_rows + BOTTOM_PAD_ROWS) * line_height).max(line_height);
            let colors = DiffColors::for_theme(theme_mode, &theme);

            let painter = DiffCanvasPainter {
                data: Rc::clone(&render),
                mode,
                theme,
                colors,
                font_size,
                line_height,
                scroll_y: effective_scroll_y,
                left_scroll_x: effective_scroll_x,
                right_scroll_x: effective_scroll_x,
                selection,
            };

            let char_w = font_size * 0.6;
            let max_cols = render.max_left_cols.max(render.max_right_cols);
            let shared_content_w = (max_cols as f32 * char_w + 48.0).max(1.0);

            let h_scroll_layer: AnyWidget = SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .box_child(match mode {
                    DiffViewMode::SideBySide => Row::new()
                        .children(list![
                            Expanded::new().child(
                                Scrollable::new()
                                    .controller(this.scroll_left_x.clone())
                                    .axis(ScrollAxis::Horizontal)
                                    .scroll_behavior(ScrollBehavior::no_bounce())
                                    .child(
                                        SizedBox::new()
                                            .width(shared_content_w)
                                            .height(Dimension::Percent(100.0)),
                                    ),
                            ),
                            SizedBox::new()
                                .width(SIDE_GUTTER_WIDTH)
                                .height(Dimension::Percent(100.0)),
                            Expanded::new().child(
                                Scrollable::new()
                                    .controller(this.scroll_right_x.clone())
                                    .axis(ScrollAxis::Horizontal)
                                    .scroll_behavior(ScrollBehavior::no_bounce())
                                    .child(
                                        SizedBox::new()
                                            .width(shared_content_w)
                                            .height(Dimension::Percent(100.0)),
                                    ),
                            ),
                        ])
                        .boxed(),
                    DiffViewMode::Unified => Row::new()
                        .children(list![
                            SizedBox::new()
                                .width(UNIFIED_GUTTER_WIDTH)
                                .height(Dimension::Percent(100.0)),
                            Expanded::new().child(
                                Scrollable::new()
                                    .controller(this.scroll_left_x.clone())
                                    .axis(ScrollAxis::Horizontal)
                                    .scroll_behavior(ScrollBehavior::no_bounce())
                                    .child(
                                        SizedBox::new()
                                            .width(shared_content_w)
                                            .height(Dimension::Percent(100.0)),
                                    ),
                            ),
                        ])
                        .boxed(),
                })
                .boxed();

            let scroll_layer = Scrollable::new()
                .controller(this.scroll.clone())
                .axis(ScrollAxis::Vertical)
                .scroll_behavior(ScrollBehavior::no_bounce())
                .child(
                    SizedBox::new()
                        .width(Dimension::Percent(100.0))
                        .height(content_height),
                );

            let hit_ctx = Rc::new(HitContext {
                data: Rc::clone(&render),
                mode,
                font_size,
                line_height,
                scroll_y: effective_scroll_y,
                left_scroll_x: effective_scroll_x,
                right_scroll_x: effective_scroll_x,
            });

            let focus_node = this.focus.clone();
            let action_render = Rc::clone(&render);
            let menu_copy = Rc::clone(&copy_selection);
            let menu_select_all = Rc::clone(&select_all_action);
            let menu_jump = Rc::clone(&on_jump_to_source);
            let has_selection = selection.is_some_and(|s| !s.is_empty());

            let pointer_layer = DiffPointerLayer::new(
                hit_ctx,
                Rc::clone(&this.pointer_state),
                move |action| match action {
                DiffPointerAction::Press {
                    side,
                    pos,
                    click_count,
                    shift,
                } => {
                    focus_node.request_focus();
                    let next_sel = match click_count {
                        2 => {
                            let line = row_text(&action_render, side, pos.row).unwrap_or("");
                            let range = word_range_at(line, pos.byte);
                            DiffSelection {
                                side,
                                anchor: DiffPos {
                                    row: pos.row,
                                    byte: range.start,
                                },
                                focus: DiffPos {
                                    row: pos.row,
                                    byte: range.end,
                                },
                            }
                        }
                        3 => {
                            let line = row_text(&action_render, side, pos.row).unwrap_or("");
                            DiffSelection {
                                side,
                                anchor: DiffPos {
                                    row: pos.row,
                                    byte: 0,
                                },
                                focus: DiffPos {
                                    row: pos.row,
                                    byte: line.len(),
                                },
                            }
                        }
                        _ if shift => {
                            if let Some(prev) = selection
                                && prev.side == side
                            {
                                DiffSelection {
                                    side,
                                    anchor: prev.anchor,
                                    focus: pos,
                                }
                            } else {
                                DiffSelection {
                                    side,
                                    anchor: pos,
                                    focus: pos,
                                }
                            }
                        }
                        _ => DiffSelection {
                            side,
                            anchor: pos,
                            focus: pos,
                        },
                    };
                    this.set_state(move |state| {
                        state.selection = Some(next_sel);
                    });
                }
                DiffPointerAction::Drag { side, pos } => {
                    this.set_state(move |state| {
                        if let Some(cur) = state.selection
                            && cur.side == side
                        {
                            state.selection = Some(DiffSelection {
                                side,
                                anchor: cur.anchor,
                                focus: pos,
                            });
                        }
                    });
                }
                DiffPointerAction::ExpandBlock(block_idx) => {
                    this.set_state(move |state| {
                        state.expanded_blocks.insert(block_idx);
                        state.expand_gen = state.expand_gen.wrapping_add(1);
                    });
                }
                DiffPointerAction::Clear => {
                    this.set_state(|state| {
                        state.selection = None;
                    });
                }
                DiffPointerAction::ContextMenu(pos) => {
                    focus_node.request_focus();
                    let copy_cb = Rc::clone(&menu_copy);
                    let all_cb = Rc::clone(&menu_select_all);
                    let jump_cb = Rc::clone(&menu_jump);
                    let items = vec![
                        ContextMenuItem::new("Copy")
                            .enabled(has_selection)
                            .hint(if cfg!(target_os = "macos") { "⌘C" } else { "Ctrl+C" })
                            .on_select(move || copy_cb()),
                        ContextMenuItem::new("Select All")
                            .hint(if cfg!(target_os = "macos") { "⌘A" } else { "Ctrl+A" })
                            .on_select(move || all_cb()),
                        ContextMenuItem::new("Jump to Source")
                            .separated()
                            .on_select(move || jump_cb()),
                    ];
                    let _ = ContextMenu::new()
                        .shape(ContextMenuShape::List)
                        .style(context_menu::style(theme))
                        .at(pos)
                        .items(items)
                        .show();
                }
            });

            let canvas_layer = CustomPaint::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .painter(painter)
                .boxed();
            let pulse_layer = current_hunk.map(|hunk_idx| {
                AnimatedPaint::new(
                    this.pulse_controller.clone(),
                    CustomPaint::new()
                        .width(Dimension::Percent(100.0))
                        .height(Dimension::Percent(100.0))
                        .painter(DiffPulsePainter {
                            data: Rc::clone(&render),
                            mode,
                            theme,
                            line_height,
                            scroll_y: effective_scroll_y,
                            hunk_idx,
                        }),
                )
                .inert()
                .effect(|progress| PaintPresentation {
                    opacity: pulse_intensity(progress),
                    ..PaintPresentation::IDENTITY_OPAQUE
                })
                .boxed()
            });
            layer_diff_viewport(
                canvas_layer,
                pulse_layer,
                scroll_layer.boxed(),
                h_scroll_layer,
                pointer_layer.boxed(),
            )
            .boxed()
        } else {
            empty_notice(notice_opt.as_deref().unwrap_or("No diff available"), theme).boxed()
        };

        rows.push(Expanded::new().child(body).boxed());

        // Keep `Focusable` as a zero-sized sibling beside the `Scrollable`s (not wrapping them),
        // matching `FileTree`, so `Scrollable::on_key_press` never swallows arrow-key shortcuts
        // (`Alt+Up/Down/Left/Right`, `CmdOrCtrl+Down`) before `Shortcuts` handles them.
        let mut root_stack = Stack::new()
            .add_child(
                Focusable::new()
                    .node(this.focus.clone())
                    .child(ZeroSizedBox::new()),
            )
            .add_child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
                    .color(theme.editor)
                    .child(Column::new().children(rows)),
            );
        if let Some(button) = this.hovered_tool {
            root_stack = root_stack.add_child(diff_toolbar_tooltip(button, collapse_unchanged, theme));
        }

        let copy_cmd = Rc::clone(&copy_selection);
        let all_cmd = Rc::clone(&select_all_action);
        let prev_hunk_key = Rc::clone(&prev_hunk);
        let prev_hunk_f7 = prev_hunk;
        let next_hunk_key = Rc::clone(&next_hunk);
        let next_hunk_f7 = next_hunk;
        let jump_key = Rc::clone(&on_jump_to_source);
        let jump_f4 = on_jump_to_source;
        let prev_file_store = store.clone();
        let next_file_store = store.clone();
        let collapse_store = store.clone();
        let side_store = store.clone();
        let unified_store = store;

        let shortcuts = Shortcuts::new()
            .bind_str("CmdOrCtrl+C", move || copy_cmd())
            .bind_str("CmdOrCtrl+A", move || all_cmd())
            .bind_str("Escape", move || {
                this.set_state(|state| {
                    state.selection = None;
                });
            })
            .bind_str(ToolbarButtonId::PrevHunk.shortcut_chord(), move || {
                prev_hunk_key();
            })
            .bind_str("Shift+F7", move || prev_hunk_f7())
            .bind_str(ToolbarButtonId::NextHunk.shortcut_chord(), move || {
                next_hunk_key();
            })
            .bind_str("F7", move || next_hunk_f7())
            .bind_str(ToolbarButtonId::JumpToSource.shortcut_chord(), move || {
                jump_key();
            })
            .bind_str("F4", move || jump_f4())
            .bind_str(ToolbarButtonId::PrevFile.shortcut_chord(), move || {
                prev_file_store.update(|space| space.diff_step_file(-1));
            })
            .bind_str(ToolbarButtonId::NextFile.shortcut_chord(), move || {
                next_file_store.update(|space| space.diff_step_file(1));
            })
            .bind_str(ToolbarButtonId::ToggleCollapse.shortcut_chord(), move || {
                collapse_store.update(|space| space.diff_toggle_collapse());
            })
            .bind_str(ToolbarButtonId::SideBySide.shortcut_chord(), move || {
                side_store.update(|space| space.diff_set_mode(DiffViewMode::SideBySide));
            })
            .bind_str(ToolbarButtonId::Unified.shortcut_chord(), move || {
                unified_store.update(|space| space.diff_set_mode(DiffViewMode::Unified));
            })
            .child(root_stack);

        shortcuts.boxed()
    }
}

fn layer_diff_viewport(
    canvas_layer: AnyWidget,
    pulse_layer: Option<AnyWidget>,
    scroll_layer: AnyWidget,
    h_scroll_layer: AnyWidget,
    pointer_layer: AnyWidget,
) -> impl Widget {
    let mut stack = Stack::new().add_child(canvas_layer);
    if let Some(pulse) = pulse_layer {
        stack = stack.add_child(pulse);
    }
    // Place `pointer_layer` below the `Scrollable` layers so clicking or dragging the vertical or
    // horizontal scrollbars reaches the `Scrollable` first, while non-scrollbar clicks pass
    // through to `DiffPointerLayer` for text selection and collapsed-block expansion.
    stack
        .add_child(pointer_layer)
        .add_child(h_scroll_layer)
        .add_child(scroll_layer)
}

fn empty_notice(message: &str, theme: CodeTheme) -> impl Widget + use<> {
    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(Dimension::Percent(100.0))
        .box_child(
            Container::new()
                .padding(LayoutSpacing::all(40))
                .child(
                    Text::new(message.to_string())
                        .text_align(TextAlign::MidCenter)
                        .text_style(fonts::ui().font_size(14).color(theme.muted)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_intensity_starts_and_ends_at_zero_and_peaks_smoothly() {
        assert_eq!(pulse_intensity(0.0), 0.0);
        assert_eq!(pulse_intensity(1.0), 0.0);
        assert!((pulse_intensity(0.18) - 1.0).abs() < 1e-4);
        assert!(pulse_intensity(0.09) > 0.5 && pulse_intensity(0.09) < 1.0);
        assert!(pulse_intensity(0.5) > 0.0 && pulse_intensity(0.5) < 1.0);
    }

    #[test]
    fn scrollbar_drag_scrolls_viewport_while_code_drag_selects_text() {
        use std::cell::Cell;
        use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
        use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
        use aimer::{AimerApp, HeadlessOptions};
        use refractor_text::diff::FileDiff;

        let text = (0..120)
            .map(|i| format!("let value_{i} = \"a fairly long line of rust code for testing\";"))
            .collect::<Vec<_>>()
            .join("\n");
        let diff = FileDiff::compute(&text, &text);
        let side_by_side = diff.side_by_side_layout(false, &HashSet::new());
        let unified = diff.unified_layout(false, &HashSet::new());
        let render = Rc::new(DiffRenderData {
            left_tokens: vec![Vec::new(); diff.left_lines.len()],
            right_tokens: vec![Vec::new(); diff.right_lines.len()],
            max_left_cols: DiffRenderData::compute_max_cols(&diff.left_lines),
            max_right_cols: DiffRenderData::compute_max_cols(&diff.right_lines),
            diff,
            side_by_side,
            unified,
        });

        let scroll_v = ScrollController::new();
        let scroll_lx = ScrollController::new();
        let scroll_rx = ScrollController::new();
        let scrolled_y = Rc::new(Cell::new(0.0_f32));
        let scrolled_y_cb = Rc::clone(&scrolled_y);
        scroll_v.on_scroll(move |offset: Vec2d| {
            scrolled_y_cb.set(offset.y);
        });
        let scrolled_x = Rc::new(Cell::new(0.0_f32));
        let scrolled_x_cb = Rc::clone(&scrolled_x);
        scroll_lx.on_scroll(move |offset: Vec2d| {
            scrolled_x_cb.set(offset.x);
        });

        let selected_count = Rc::new(Cell::new(0usize));
        let selected_cb = Rc::clone(&selected_count);

        let hit_ctx = Rc::new(HitContext {
            data: Rc::clone(&render),
            mode: DiffViewMode::SideBySide,
            font_size: 13.0,
            line_height: 20.0,
            scroll_y: 0.0,
            left_scroll_x: 0.0,
            right_scroll_x: 0.0,
        });
        let pointer_state = Rc::new(DiffPointerState::default());
        let pointer_layer = DiffPointerLayer::new(hit_ctx, pointer_state, move |action| {
            if matches!(action, DiffPointerAction::Press { .. }) {
                selected_cb.set(selected_cb.get() + 1);
            }
        });

        let scroll_layer = Scrollable::new()
            .controller(scroll_v)
            .axis(ScrollAxis::Vertical)
            .scroll_behavior(ScrollBehavior::no_bounce())
            .child(SizedBox::new().width(Dimension::Percent(100.0)).height(2520.0));

        let h_scroll_layer = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(Row::new().children(list![
                Expanded::new().child(
                    Scrollable::new()
                        .controller(scroll_lx)
                        .axis(ScrollAxis::Horizontal)
                        .scroll_behavior(ScrollBehavior::no_bounce())
                        .child(SizedBox::new().width(900.0).height(Dimension::Percent(100.0))),
                ),
                SizedBox::new()
                    .width(SIDE_GUTTER_WIDTH)
                    .height(Dimension::Percent(100.0)),
                Expanded::new().child(
                    Scrollable::new()
                        .controller(scroll_rx)
                        .axis(ScrollAxis::Horizontal)
                        .scroll_behavior(ScrollBehavior::no_bounce())
                        .child(SizedBox::new().width(900.0).height(Dimension::Percent(100.0))),
                ),
            ]))
            .boxed();

        let root = layer_diff_viewport(
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .boxed(),
            None,
            scroll_layer.boxed(),
            h_scroll_layer,
            pointer_layer.boxed(),
        );

        let mut app = AimerApp::start_headless_with(
            root,
            HeadlessOptions {
                size: PhysicalSize::new(600, 300),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);

        let device_id = DeviceId::dummy();
        // Drag the vertical scrollbar thumb along the right edge (x = 594, y = 16 -> 30 -> 180).
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(594.0, 16.0),
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(594.0, 30.0),
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(594.0, 180.0),
        });
        app.pump_frames(2);
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Released,
            button: MouseButton::Left,
        });
        app.pump_frames(1);

        assert!(
            scrolled_y.get() > 100.0,
            "dragging the vertical scrollbar should scroll the diff viewport, got scroll_y={}",
            scrolled_y.get()
        );
        assert_eq!(
            selected_count.get(),
            0,
            "dragging the vertical scrollbar must not start text selection"
        );

        // Drag the left pane's horizontal scrollbar thumb along the bottom edge (y = 294).
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(20.0, 294.0),
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(36.0, 294.0),
        });
        app.pump_frames(1);
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(140.0, 294.0),
        });
        app.pump_frames(2);
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Released,
            button: MouseButton::Left,
        });
        app.pump_frames(1);

        assert!(
            scrolled_x.get() > 50.0,
            "dragging the horizontal scrollbar should scroll horizontally, got scroll_x={}",
            scrolled_x.get()
        );
        assert_eq!(
            selected_count.get(),
            0,
            "dragging the horizontal scrollbar must not start text selection"
        );

        // Clicking inside the left code pane still triggers text selection.
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(80.0, 60.0),
        });
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state: ElementState::Released,
            button: MouseButton::Left,
        });
        app.pump_frames(1);
        assert_eq!(
            selected_count.get(),
            1,
            "clicking inside code pane should still reach DiffPointerLayer"
        );
    }
}
