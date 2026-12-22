//! 3-pane IntelliJ-style merge conflict resolver (`Ours | Result | Theirs`).
//!
//! Rendered inside [`super::diff_view::DiffView`] whenever the active file is a merge conflict.
//! The outer panes are read-only syntax-highlighted views; the center pane is a live editable
//! [`TextArea`]; the two bridge gutters render smooth cubic bezier bands and clickable per-region
//! accept / append / revert buttons.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use aimer::animation::{AnimatedPaint, AnimationController, PaintPresentation, curves};
use aimer::canvas::FontStyle;
use aimer::input::input::TextHighlighter;
use aimer::input::{ControllerListener, TextEditingController, TextEditingValue};
use aimer::style::Theme;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BuildContext, Column, Container, ContextMenu, ContextMenuItem, ContextMenuShape,
    CustomPaint, Dimension, Expanded, FocusNode, Focusable, ProviderContext, ProviderHandle, Row,
    ScrollAxis, ScrollController, Shortcuts, SizedBox, Stack, State, StateUpdater, StateView,
    StatefulWidget, Vec2d, Widget, ZeroSizedBox,
};

use crate::components::frame_watch::{Frame, FrameWatch, Scale};
use crate::components::pad::pad;
use crate::fonts;
use crate::screen::editor::conflict_canvas::{
    GutterAction, GutterSide, MERGE_LEFT_GUTTER_WIDTH, MERGE_RIGHT_GUTTER_WIDTH, MergeColors,
    MergeGutterPainter, MergePulsePainter,
};
use crate::screen::editor::conflict_feed::{Follow, Follower, Metrics, ViewFeed};
use crate::screen::editor::conflict_panes::{
    PaneSelecting, ResultPane, build_interactive_side_pane, build_result_pane, edit_as_text_item,
    vertical_scroll_layer,
};
use crate::screen::editor::conflict_scroll::attach_scroll_sync;
use crate::screen::editor::conflict_selection::{diff_side, pane_lines, select_all, selected_text};
use crate::screen::editor::conflict_toolbar::{
    ConflictToolbarActions, conflict_subheader, conflict_toolbar,
};
use crate::screen::editor::context_menu;
use crate::screen::editor::diff_canvas::{DiffRenderData, MONO_ADVANCE_RATIO};
use crate::screen::editor::diff_highlight::{LineToken, highlight_lines};
use crate::screen::editor::diff_paint::CodeMetrics;
use crate::screen::editor::diff_selection::{
    DiffPointerAction, DiffPointerState, DiffSelection, DiffSide,
};
use crate::screen::editor::diff_toolbar::{TOOLBAR_HEIGHT, tooltip_pill};
use crate::screen::editor::diff_view::pulse_intensity;
use crate::theme::CodeTheme;
use refractor_base::language::Language;
use refractor_base::settings::{Settings, ThemeMode};
use refractor_git as git;
use refractor_text::merge::MergeModel;
use refractor_text::syntax::{SyntaxHighlighter, SyntaxPalette};
use refractor_workspace::workspace::{Workspace, notifier, open_git_commit, refresh_status};

/// Line height multiplier of JetBrains Mono, used until [`LineHeightProbe`] has measured the real one.
const MERGE_LINE_HEIGHT_RATIO: f32 = 1.32;
/// Duration of the pink highlight pulse when jumping between conflicts, matching `DiffView`.
const CONFLICT_PULSE_DURATION: Duration = Duration::from_millis(520);

/// 3-pane interactive merge conflict resolver widget.
#[derive(Clone, StatefulWidget)]
pub struct ConflictView {
    pub revision: u64,
    pub file_index: usize,
    pub file_count: usize,
    pub rel_path: PathBuf,
    pub abs_path: PathBuf,
    pub ours_label: String,
    pub theirs_label: String,
    pub initial_model: MergeModel,
}

struct ConflictViewState {
    revision: u64,
    file_index: usize,
    file_count: usize,
    rel_path: PathBuf,
    abs_path: PathBuf,
    ours_label: String,
    theirs_label: String,
    model: Rc<RefCell<MergeModel>>,
    result_controller: TextEditingController,
    result_focus: FocusNode,
    result_listener: Option<ControllerListener>,
    programmatic_edit: Rc<Cell<bool>>,
    scroll_y: ScrollController,
    scroll_left_y: ScrollController,
    scroll_right_y: ScrollController,
    /// Wheel input over the bridge gutters, which carry no content of their own.
    scroll_left_gutter_y: ScrollController,
    scroll_right_gutter_y: ScrollController,
    scroll_left_x: ScrollController,
    scroll_center_x: ScrollController,
    scroll_right_x: ScrollController,
    /// What the parts of the view follow: a scroll, a pointer over a glyph, an edit or the focus
    /// rebuilds the parts that paint from it, and not the view.
    feed: Rc<ViewFeed>,
    pulse_controller: AnimationController,
    left_ptr: Rc<Cell<Vec2d>>,
    left_frame: Rc<Cell<(Vec2d, Vec2d)>>,
    /// The drag and click memory of the selection in `Ours` and in `Theirs`, kept across rebuilds.
    left_pointer: Rc<DiffPointerState>,
    right_pointer: Rc<DiffPointerState>,
    /// The display's scale, the feed's, recorded as the view is drawn: the panes draw their rows on
    /// whole device pixels of it, as the `Result` text is drawn.
    scale: Scale,
    /// The focus of the `Ours` and `Theirs` panes, which their Copy and Select All keys follow: a
    /// press in either takes it from the `Result` text.
    panes_focus: FocusNode,
    right_ptr: Rc<Cell<Vec2d>>,
    right_frame: Rc<Cell<(Vec2d, Vec2d)>>,
    ours_tokens: Rc<Vec<Vec<LineToken>>>,
    theirs_tokens: Rc<Vec<Vec<LineToken>>>,
    tokens_key: Option<(u64, ThemeMode)>,
    /// Widest `Ours` / `Theirs` line in columns, for the `revision` it was measured at. They never
    /// change within a revision, so a scroll frame must not walk both files again.
    side_cols: Cell<Option<(u64, usize, usize)>>,
    /// The highlighter of the `Result` text area, for the language and theme it was made for. The
    /// area keys what it laid out by the identity of its highlighter, and a highlighter made again
    /// on every build, as one is on every scroll frame, has a new one each time: the area then lays
    /// its window out and styles it again every frame. Clones of one keep the identity.
    result_highlighter: RefCell<Option<((PathBuf, ThemeMode), Option<TextHighlighter>)>>,
}

impl State<ConflictView> for ConflictViewState {
    fn create(widget: ConflictView) -> Self {
        let initial_text = widget.initial_model.result_text();
        let result_controller = TextEditingController::with_str(&initial_text);
        // The caret starts at the top: at the end of the text, where a new controller puts it, the
        // area would mark the empty last line as the current one.
        result_controller.select_bytes(0, 0);
        let first_conflict = widget
            .initial_model
            .conflict_region_ids()
            .first()
            .copied();
        let feed = ViewFeed::new();
        let scale = feed.scale();
        feed.begin_file(&widget.initial_model, first_conflict);
        Self {
            revision: widget.revision,
            file_index: widget.file_index,
            file_count: widget.file_count,
            rel_path: widget.rel_path,
            abs_path: widget.abs_path,
            ours_label: widget.ours_label,
            theirs_label: widget.theirs_label,
            model: Rc::new(RefCell::new(widget.initial_model)),
            result_controller,
            result_focus: FocusNode::new(),
            result_listener: None,
            programmatic_edit: Rc::new(Cell::new(false)),
            scroll_y: ScrollController::new(),
            scroll_left_y: ScrollController::new(),
            scroll_right_y: ScrollController::new(),
            scroll_left_gutter_y: ScrollController::new(),
            scroll_right_gutter_y: ScrollController::new(),
            scroll_left_x: ScrollController::new(),
            scroll_center_x: ScrollController::new(),
            scroll_right_x: ScrollController::new(),
            feed,
            pulse_controller: AnimationController::new(CONFLICT_PULSE_DURATION, curves::LINEAR),
            left_ptr: Rc::new(Cell::new(Vec2d::ZERO)),
            left_frame: Rc::new(Cell::new((Vec2d::ZERO, Vec2d::ZERO))),
            left_pointer: Rc::default(),
            right_pointer: Rc::default(),
            scale,
            panes_focus: FocusNode::new(),
            right_ptr: Rc::new(Cell::new(Vec2d::ZERO)),
            right_frame: Rc::new(Cell::new((Vec2d::ZERO, Vec2d::ZERO))),
            ours_tokens: Rc::new(Vec::new()),
            theirs_tokens: Rc::new(Vec::new()),
            tokens_key: None,
            side_cols: Cell::new(None),
            result_highlighter: RefCell::new(None),
        }
    }

    fn on_mount(&mut self, _updater: StateUpdater<Self>) {
        // Synchronized scrolling: wheel-scrolling over any pane or bridge drives the others, both
        // down and sideways. The panes share one content size, so none clamps another's offset.
        let feed = Rc::clone(&self.feed);
        attach_scroll_sync(&self.vertical_scrollers(), ScrollAxis::Vertical, move |y| {
            feed.set_y(y);
        });
        let feed = Rc::clone(&self.feed);
        attach_scroll_sync(
            &self.horizontal_scrollers(),
            ScrollAxis::Horizontal,
            move |x| {
                feed.set_x(x);
            },
        );

        self.attach_result_listener();
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.file_index = new.file_index;
        self.file_count = new.file_count;
        if self.revision != new.revision {
            self.revision = new.revision;
            self.rel_path = new.rel_path;
            self.abs_path = new.abs_path;
            self.ours_label = new.ours_label;
            self.theirs_label = new.theirs_label;
            let new_model = new.model.borrow().clone();
            let new_text = new_model.result_text();
            *self.model.borrow_mut() = new_model;
            self.set_controller_text(&new_text);
            let first_conflict = self
                .model
                .borrow()
                .conflict_region_ids()
                .first()
                .copied();
            self.feed
                .begin_file(&self.model.borrow(), first_conflict);
            self.pulse_controller.reset();
            for scroller in self.vertical_scrollers() {
                scroller.jump_to(Vec2d::ZERO);
            }
            for scroller in self.horizontal_scrollers() {
                scroller.jump_to(Vec2d::ZERO);
            }
            self.tokens_key = None;
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (theme_mode, font_size, tab_spaces) =
            ctx.select::<Settings, (ThemeMode, f32, usize)>(|s| {
                (s.theme(), s.font_size() as f32, s.tab_spaces() as usize)
            });
        let code_metrics = Self::code_metrics(ctx, font_size);
        let line_height = code_metrics.line_height;
        let colors = MergeColors::for_theme(theme_mode, &theme);

        // Refresh syntax tokens for Ours / Theirs only when revision or theme mode changes.
        let tok_key = (this.revision, theme_mode);
        let (ours_tokens, theirs_tokens) = if this.tokens_key == Some(tok_key) {
            (Rc::clone(&this.ours_tokens), Rc::clone(&this.theirs_tokens))
        } else {
            let palette = SyntaxPalette::for_mode(theme_mode);
            let model_ref = this.model.borrow();
            let o_tok = Rc::new(highlight_lines(
                &model_ref.ours_lines,
                &this.rel_path,
                palette,
                theme.code,
            ));
            let t_tok = Rc::new(highlight_lines(
                &model_ref.theirs_lines,
                &this.rel_path,
                palette,
                theme.code,
            ));
            drop(model_ref);
            let o_set = Rc::clone(&o_tok);
            let t_set = Rc::clone(&t_tok);
            this.set_state(move |state| {
                state.ours_tokens = o_set;
                state.theirs_tokens = t_set;
                state.tokens_key = Some(tok_key);
            });
            (o_tok, t_tok)
        };

        // Syntax highlighter for the editable center TextArea; see `result_highlighter`.
        let syn_key = (this.rel_path.clone(), theme_mode);
        let syntax = {
            let mut slot = this.result_highlighter.borrow_mut();
            match slot.as_ref() {
                Some((key, highlighter)) if *key == syn_key => highlighter.clone(),
                _ => {
                    let lang = Language::of_path(&this.rel_path);
                    let highlighter =
                        SyntaxHighlighter::for_language(lang, SyntaxPalette::for_mode(theme_mode))
                            .map(|syntax| syntax.highlighter());
                    *slot = Some((syn_key, highlighter.clone()));
                    highlighter
                }
            }
        };

        let (ours_cols, theirs_cols) = match this.side_cols.get() {
            Some((revision, ours, theirs)) if revision == this.revision => (ours, theirs),
            _ => {
                let m = this.model.borrow();
                let ours = DiffRenderData::compute_max_cols(&m.ours_lines);
                let theirs = DiffRenderData::compute_max_cols(&m.theirs_lines);
                this.side_cols
                    .set(Some((this.revision, ours, theirs)));
                (ours, theirs)
            }
        };
        // One width for the three panes, so a sideways offset means the same columns in each.
        let feed = Rc::clone(&this.feed);
        feed.set_metrics(
            Metrics {
                line_height,
                char_width: font_size * MONO_ADVANCE_RATIO,
                side_cols: ours_cols.max(theirs_cols),
            },
            &this.model.borrow(),
        );

        // Helper to apply a mutation to `MergeModel` and sync it into `result_controller`.
        let apply_model_edit: Rc<dyn Fn(Box<dyn FnOnce(&mut MergeModel) -> bool>)> = {
            let model = Rc::clone(&this.model);
            let controller = this.result_controller.clone();
            let prog = Rc::clone(&this.programmatic_edit);
            let feed = Rc::clone(&feed);
            Rc::new(move |mutate: Box<dyn FnOnce(&mut MergeModel) -> bool>| {
                let changed = {
                    let mut m = model.borrow_mut();
                    mutate(&mut m)
                };
                if changed {
                    let new_text = model.borrow().result_text();
                    replace_all_text(&controller, &prog, &new_text);
                    // Which lines an accept changed is not asked of the text, so all are read.
                    feed.text_changed(&model.borrow(), None, true);
                }
            })
        };

        // Jump to previous / next conflict region with the same pink highlight pulse as `DiffView`.
        let make_step_conflict = |delta: isize| {
            let model = Rc::clone(&this.model);
            let scroll = this.scroll_y.clone();
            let pulse_controller = this.pulse_controller.clone();
            let feed = Rc::clone(&feed);
            Rc::new(move || {
                let cur = feed.view().current;
                let ids = model.borrow().conflict_region_ids();
                if ids.is_empty() {
                    return;
                }
                let next_idx = match cur.and_then(|id| ids.iter().position(|&x| x == id)) {
                    Some(i) => (i as isize + delta).rem_euclid(ids.len() as isize) as usize,
                    None if delta >= 0 => 0,
                    None => ids.len() - 1,
                };
                let region_id = ids[next_idx];
                let target_row = model
                    .borrow()
                    .regions
                    .get(region_id)
                    .map(|r| r.result_range.start as f32)
                    .unwrap_or(0.0);
                let target_y = ((target_row - 3.0).max(0.0)) * line_height;
                scroll.jump_to(Vec2d {
                    x: 0.0,
                    y: target_y,
                });
                pulse_controller.reset();
                pulse_controller.forward_from_first_tick();
                feed.set_current(Some(region_id));
            }) as Rc<dyn Fn()>
        };

        let on_prev_conflict = make_step_conflict(-1);
        let on_next_conflict = make_step_conflict(1);

        let on_accept_non_conflicting: Rc<dyn Fn()> = {
            let apply = Rc::clone(&apply_model_edit);
            Rc::new(move || {
                apply(Box::new(|m| {
                    m.accept_all_non_conflicting();
                    true
                }));
            })
        };
        let on_accept_all_left: Rc<dyn Fn()> = {
            let apply = Rc::clone(&apply_model_edit);
            Rc::new(move || {
                apply(Box::new(|m| {
                    m.accept_all_left();
                    true
                }));
            })
        };
        let on_accept_all_right: Rc<dyn Fn()> = {
            let apply = Rc::clone(&apply_model_edit);
            Rc::new(move || {
                apply(Box::new(|m| {
                    m.accept_all_right();
                    true
                }));
            })
        };

        let on_jump_to_source: Rc<dyn Fn()> = {
            let store = store;
            let abs_path = this.abs_path.clone();
            Rc::new(move || {
                if !abs_path.is_file() {
                    return;
                }
                let notify = notifier(&store);
                store.update(|space| {
                    let _ = space.open(&abs_path, notify);
                });
            })
        };

        let on_apply: Rc<dyn Fn()> = {
            let store = store;
            let model = Rc::clone(&this.model);
            let controller = this.result_controller.clone();
            let rel_path = this.rel_path.clone();
            let abs_path = this.abs_path.clone();
            let scroll = this.scroll_y.clone();
            let pulse_controller = this.pulse_controller.clone();
            let feed = Rc::clone(&feed);
            Rc::new(move || {
                let unresolved = model.borrow().unresolved_conflict_count();
                if unresolved > 0 {
                    // Jump to the first unresolved conflict with a pink pulse and inform the user.
                    if let Some(first_unresolved) = model
                        .borrow()
                        .regions
                        .iter()
                        .find(|r| r.is_unresolved_conflict())
                        .map(|r| (r.id, r.result_range.start as f32))
                    {
                        let target_y = ((first_unresolved.1 - 3.0).max(0.0)) * line_height;
                        scroll.jump_to(Vec2d {
                            x: 0.0,
                            y: target_y,
                        });
                        pulse_controller.reset();
                        pulse_controller.forward_from_first_tick();
                        feed.set_current(Some(first_unresolved.0));
                    }
                    store.update(|space| {
                        space.notify_warning(format!(
                            "Resolve {unresolved} remaining conflict{} before applying",
                            if unresolved == 1 { "" } else { "s" }
                        ));
                    });
                    return;
                }

                let final_text = controller.snapshot().to_string();
                let mut res = Ok(());
                store.update(|space| {
                    res = space.apply_conflict_resolution(&rel_path, &abs_path, &final_text);
                });
                match res {
                    Ok(()) => {
                        refresh_status(&store);
                        // The last conflict of a merge is staged: what is left is its commit, in the Git panel.
                        let root = store.read().root.clone();
                        if git::merge_in_progress(&root).is_some_and(|merge| merge.unresolved == 0)
                        {
                            open_git_commit(&store);
                        }
                    }
                    Err(err) => {
                        store.update(|space| space.notify_error(err));
                    }
                }
            })
        };

        // The toolbar shows how many conflicts are left, so it follows the counts (not every key), and
        // words itself by its width.
        let toolbar = {
            let step_file = |delta: isize| -> Rc<dyn Fn()> {
                let store = store;
                Rc::new(move || store.update(|space| space.diff_step_file(delta)))
            };
            let actions = ConflictToolbarActions {
                on_prev_conflict: Rc::clone(&on_prev_conflict),
                on_next_conflict: Rc::clone(&on_next_conflict),
                on_accept_non_conflicting,
                on_accept_all_left,
                on_accept_all_right,
                on_jump_to_source: Rc::clone(&on_jump_to_source),
                on_prev_file: step_file(-1),
                on_next_file: step_file(1),
                on_apply,
                on_width: {
                    let feed = Rc::clone(&feed);
                    Rc::new(move |width| feed.set_toolbar_width(width))
                },
                on_hover: {
                    let feed = Rc::clone(&feed);
                    Rc::new(move |tool, x| feed.hover_tool(tool, x))
                },
            };
            let (file_index, file_count) = (this.file_index, this.file_count);
            Follower::new(&feed, Follow::COUNTS | Follow::LABELS, move |view| {
                let (unresolved, total) = view.counts;
                conflict_toolbar(
                    theme,
                    file_index,
                    file_count,
                    unresolved,
                    total,
                    view.labels,
                    actions.clone(),
                )
                .boxed()
            })
        };

        let subheader =
            conflict_subheader(theme, &this.rel_path, &this.ours_label, &this.theirs_label).boxed();

        // Every pointer move asks; only a change of the glyph under the pointer wakes the side panes.
        let set_hovered: Rc<dyn Fn(Option<(GutterSide, usize, GutterAction)>)> = {
            let feed = Rc::clone(&feed);
            Rc::new(move |next| feed.set_hovered(next))
        };

        // The side panes and the bridges paint from the scroll offset, the regions and the glyph
        // under the pointer, so each follows those: a scroll or a key rebuilds them, and not the
        // `Result` text area beside them.
        //
        // Left pane (Ours - read-only CustomPaint with V+H scroll, and floating inline action
        // glyphs that brighten to full opacity on hover) and right pane (Theirs).
        // The text of `Ours` and `Theirs` is selected as in the diff view, one pane at a time; Copy,
        // Select All and Edit as Text are in its menu, and Copy and Select All on its keys.
        let copy_selection: Rc<dyn Fn()> = {
            let (feed, model) = (Rc::clone(&feed), Rc::clone(&this.model));
            Rc::new(move || {
                let Some(selection) = feed.view().selection else {
                    return;
                };
                let text = selected_text(selection, &model.borrow());
                if !text.is_empty() {
                    let _ = aimer::clipboard::clipboard::set_text(&text);
                }
            })
        };
        let select_all_in: Rc<dyn Fn(GutterSide)> = {
            let (feed, model, focus) = (
                Rc::clone(&feed),
                Rc::clone(&this.model),
                this.panes_focus.clone(),
            );
            Rc::new(move |side| {
                focus.request_focus();
                feed.set_selection(select_all(side, &model.borrow()));
            })
        };
        let show_menu: Rc<dyn Fn(GutterSide, Vec2d)> = {
            let feed = Rc::clone(&feed);
            let focus = this.panes_focus.clone();
            let (copy, all, edit) = (
                Rc::clone(&copy_selection),
                Rc::clone(&select_all_in),
                Rc::clone(&on_jump_to_source),
            );
            Rc::new(move |side, pos| {
                focus.request_focus();
                let has_selection = feed.view().selection.is_some_and(|selection| {
                    !selection.is_empty() && selection.side == diff_side(side)
                });
                let (copy, all) = (Rc::clone(&copy), Rc::clone(&all));
                let items = vec![
                    ContextMenuItem::new("Copy")
                        .enabled(has_selection)
                        .hint(if cfg!(target_os = "macos") {
                            "\u{2318}C"
                        } else {
                            "Ctrl+C"
                        })
                        .on_select(move || copy()),
                    ContextMenuItem::new("Select All")
                        .hint(if cfg!(target_os = "macos") {
                            "\u{2318}A"
                        } else {
                            "Ctrl+A"
                        })
                        .on_select(move || all(side)),
                    edit_as_text_item(&edit),
                ];
                let _ = ContextMenu::new()
                    .shape(ContextMenuShape::List)
                    .style(context_menu::style(theme))
                    .at(pos)
                    .items(items)
                    .show();
            })
        };
        let on_pane_action: Rc<dyn Fn(GutterSide, DiffPointerAction)> = {
            let (feed, model, focus) = (
                Rc::clone(&feed),
                Rc::clone(&this.model),
                this.panes_focus.clone(),
            );
            Rc::new(move |pane, action| match action {
                DiffPointerAction::Press {
                    side,
                    pos,
                    click_count,
                    shift,
                } => {
                    focus.request_focus();
                    let selection = {
                        let model = model.borrow();
                        let line = pane_lines(&model, pane)
                            .get(pos.row)
                            .map_or("", String::as_str);
                        DiffSelection::pressed(
                            side,
                            pos,
                            click_count,
                            shift,
                            feed.view().selection,
                            line,
                        )
                    };
                    feed.set_selection(Some(selection));
                }
                DiffPointerAction::Drag { side, pos } => {
                    if let Some(dragged) = feed
                        .view()
                        .selection
                        .and_then(|cur| cur.dragged(side, pos))
                    {
                        feed.set_selection(Some(dragged));
                    }
                }
                DiffPointerAction::ContextMenu(pos) => show_menu(pane, pos),
                // A press on a glyph is the glyph's, and keeps the selection; there is nothing folded.
                DiffPointerAction::Clear | DiffPointerAction::ExpandBlock(_) => {}
            })
        };

        let side_pane = |side: GutterSide,
                         tokens: Rc<Vec<Vec<LineToken>>>,
                         scroll_y: ScrollController,
                         scroll_x: ScrollController,
                         ptr: Rc<Cell<Vec2d>>,
                         frame: Rc<Cell<(Vec2d, Vec2d)>>| {
            let model = Rc::clone(&this.model);
            let live_y = this.scroll_y.clone();
            let live_x = this.scroll_center_x.clone();
            let set_hovered = Rc::clone(&set_hovered);
            let apply_model_edit = Rc::clone(&apply_model_edit);
            let on_action = Rc::clone(&on_pane_action);
            let scale = Rc::clone(&this.scale);
            let pointer = Rc::clone(match side {
                GutterSide::Left => &this.left_pointer,
                GutterSide::Right => &this.right_pointer,
            });
            let follow = Follow::SCROLL | Follow::hover(side) | Follow::LAYOUT | Follow::SELECTION;
            Follower::new(&feed, follow, move |view| {
                build_interactive_side_pane(
                    side,
                    Rc::clone(&model),
                    Rc::clone(&tokens),
                    theme,
                    colors,
                    font_size,
                    line_height,
                    view.offset.y,
                    view.offset.x,
                    live_y.clone(),
                    live_x.clone(),
                    view.hovered,
                    view.size.y,
                    view.size.x,
                    scroll_y.clone(),
                    scroll_x.clone(),
                    Rc::clone(&ptr),
                    Rc::clone(&frame),
                    Rc::clone(&set_hovered),
                    Rc::clone(&apply_model_edit),
                    PaneSelecting {
                        selection: view.selection,
                        pointer: Rc::clone(&pointer),
                        on_action: Rc::clone(&on_action),
                    },
                    Rc::clone(&scale),
                    code_metrics.baseline,
                )
            })
        };
        let left_pane = side_pane(
            GutterSide::Left,
            ours_tokens,
            this.scroll_left_y.clone(),
            this.scroll_left_x.clone(),
            Rc::clone(&this.left_ptr),
            Rc::clone(&this.left_frame),
        );
        let right_pane = side_pane(
            GutterSide::Right,
            theirs_tokens,
            this.scroll_right_y.clone(),
            this.scroll_right_x.clone(),
            Rc::clone(&this.right_ptr),
            Rc::clone(&this.right_frame),
        );

        // Unified Left bridge (`104px`: Ours line# + 24px bezier + Result line#) and Right bridge
        // (`64px`: 24px bezier + Theirs line#), matching the Diff View gutter identically.
        let bridge = |side: GutterSide, width: f32, scroll: ScrollController| {
            let model = Rc::clone(&this.model);
            let live_y = this.scroll_y.clone();
            let scale = Rc::clone(&this.scale);
            Follower::new(&feed, Follow::SCROLL | Follow::LAYOUT, move |view| {
                SizedBox::new()
                    .width(width)
                    .height(Dimension::Percent(100.0))
                    .box_child(
                        Stack::new()
                            .add_child(
                                CustomPaint::new()
                                    .width(width)
                                    .height(Dimension::Percent(100.0))
                                    .painter(MergeGutterPainter {
                                        model: Rc::clone(&model),
                                        side,
                                        theme,
                                        colors,
                                        font_size,
                                        line_height,
                                        scroll_live: live_y.clone(),
                                        scroll_result_y: view.offset.y,
                                        scale: Rc::clone(&scale),
                                    }),
                            )
                            .add_child(vertical_scroll_layer(scroll.clone(), view.size.y)),
                    )
                    .boxed()
            })
        };
        let left_gutter = bridge(
            GutterSide::Left,
            MERGE_LEFT_GUTTER_WIDTH,
            this.scroll_left_gutter_y.clone(),
        )
        .boxed();
        let right_gutter = bridge(
            GutterSide::Right,
            MERGE_RIGHT_GUTTER_WIDTH,
            this.scroll_right_gutter_y.clone(),
        )
        .boxed();

        // Center pane (Editable Result TextArea over conflict background bands with V+H scroll;
        // its line numbers live inside `left_gutter` so they stay sticky during horizontal scroll).
        //
        // It follows the size of the content and the focus, and nothing else: the text area lays out
        // its window again each time it is rebuilt, and an edit already has it do that once.
        let center_pane = {
            let model = Rc::clone(&this.model);
            let controller = this.result_controller.clone();
            let focus = this.result_focus.clone();
            let scroll_x = this.scroll_center_x.clone();
            let scroll_y = this.scroll_y.clone();
            let feed_for_focus = Rc::clone(&feed);
            let follow_feed = Rc::clone(&feed);
            let edit_as_text = Rc::clone(&on_jump_to_source);
            Follower::new(&feed, Follow::SIZE | Follow::FOCUS, move |view| {
                build_result_pane(
                    &ResultPane {
                        model: Rc::clone(&model),
                        controller: controller.clone(),
                        focus: focus.clone(),
                        syntax: syntax.clone(),
                        feed: Rc::clone(&feed_for_focus),
                        scroll_x: scroll_x.clone(),
                        scroll_y: scroll_y.clone(),
                        theme,
                        colors,
                        font_size,
                        tab_spaces,
                        line_height,
                        edit_as_text: Rc::clone(&edit_as_text),
                    },
                    &follow_feed,
                    view,
                )
            })
        };

        let panes_row = Row::new().children([
            Expanded::new().child(left_pane).boxed(),
            left_gutter,
            Expanded::new().child(center_pane).boxed(),
            right_gutter,
            Expanded::new().child(right_pane).boxed(),
        ]);

        // The pulse follows the conflict that was stepped to, and the scroll it is painted over.
        let pulse_layer = {
            let pulse_controller = this.pulse_controller.clone();
            let model = Rc::clone(&this.model);
            let live_y = this.scroll_y.clone();
            let scale = Rc::clone(&this.scale);
            let follow = Follow::SCROLL | Follow::LAYOUT | Follow::CONFLICT;
            Follower::new(&feed, follow, move |view| {
                let Some(region_id) = view.current else {
                    return SizedBox::new().width(0.0).height(0.0).boxed();
                };
                AnimatedPaint::new(
                    pulse_controller.clone(),
                    CustomPaint::new()
                        .width(Dimension::Percent(100.0))
                        .height(Dimension::Percent(100.0))
                        .painter(MergePulsePainter {
                            model: Rc::clone(&model),
                            theme,
                            line_height,
                            scroll_live: live_y.clone(),
                            scroll_result_y: view.offset.y,
                            region_id,
                            scale: Rc::clone(&scale),
                        }),
                )
                .inert()
                .effect(|progress| PaintPresentation {
                    opacity: pulse_intensity(progress),
                    ..PaintPresentation::IDENTITY_OPAQUE
                })
                .boxed()
            })
        };
        let body: AnyWidget = Stack::new()
            .add_child(panes_row)
            .add_child(pulse_layer)
            .boxed();

        // Copy and Select All of `Ours` and `Theirs`, while they have the focus: bound beside the
        // `Result` text and not around it, which has its own.
        let pane_keys = {
            let (feed, copy, all) = (
                Rc::clone(&feed),
                Rc::clone(&copy_selection),
                Rc::clone(&select_all_in),
            );
            Shortcuts::new()
                .bind_str("CmdOrCtrl+C", move || copy())
                .bind_str("CmdOrCtrl+A", move || {
                    let side = match feed
                        .view()
                        .selection
                        .map(|selection| selection.side)
                    {
                        Some(DiffSide::Right) => GutterSide::Right,
                        _ => GutterSide::Left,
                    };
                    all(side)
                })
                .child(
                    Focusable::new()
                        .node(this.panes_focus.clone())
                        .child(ZeroSizedBox::new()),
                )
        };
        // Zero-sized, at the top of the column: laid over the view, the focusable took every press
        // and the `Result` text could not be focused.
        let pane_keys = SizedBox::new()
            .width(0.0)
            .height(0.0)
            .box_child(pane_keys);

        // The hovered toolbar icon's tooltip, under it: the icon says where it is in the window, and
        // the view where it is, so the tooltip lines up however wide the status before the icon is.
        let view_frame: Frame = Rc::default();
        let tooltip = {
            let view_frame = Rc::clone(&view_frame);
            Follower::new(&feed, Follow::TOOL, move |view| {
                let Some((tool, icon_x)) = view.tool else {
                    return ZeroSizedBox::new().boxed();
                };
                let left = view_frame
                    .get()
                    .map_or(icon_x, |(start, _)| icon_x - start.x);
                // Padding and not `Positioned`: the follower is the stack's child, and a
                // `Positioned` below it is not placed by the stack.
                Container::new()
                    .padding(pad(TOOLBAR_HEIGHT + 4, 0, 0, left.max(4.0).round() as u32))
                    .child(tooltip_pill(tool.tooltip(), tool.shortcut_hint(), theme))
                    .boxed()
            })
        };

        let prev_file_store = store;
        let next_file_store = store;
        // F4 is the diff view's Jump to source key too. It is not CmdOrCtrl+Down, as the diff view
        // also has: that moves the caret to the end of the file in the Result pane.
        let edit_as_text = Rc::clone(&on_jump_to_source);
        Shortcuts::new()
            .bind_str("F4", move || edit_as_text())
            .bind_str("Alt+Up", move || on_prev_conflict())
            .bind_str("Alt+Down", move || on_next_conflict())
            .bind_str("Alt+Left", move || {
                prev_file_store.update(|s| s.diff_step_file(-1));
            })
            .bind_str("Alt+Right", move || {
                next_file_store.update(|s| s.diff_step_file(1));
            })
            .child(
                FrameWatch::new(
                    view_frame,
                    Stack::new()
                        .add_child(Container::new().color(theme.editor).child(
                            Column::new().children([
                                pane_keys.boxed(),
                                toolbar.boxed(),
                                subheader,
                                Expanded::new().child(body).boxed(),
                            ]),
                        ))
                        .add_child(tooltip),
                )
                .scale(Rc::clone(&this.scale)),
            )
    }
}

impl ConflictViewState {
    /// The height of a line of the `Result` text area, which the bands, the bridges and the side
    /// panes must share to stay aligned with its text.
    ///
    /// The area takes it from the metrics of its font, at the scale of the window, and no ratio of
    /// the font size guesses that to the last digit: a line off by a tenth of a pixel is a screenful
    /// off after a few hundred lines, and a text taller than its box makes the area scroll inside
    /// itself. So the canvas is asked the question the area asks it.
    /// The height of a row of code, and where its baseline is, as the `Result` text area sets them.
    fn code_metrics(ctx: &BuildContext, font_size: f32) -> CodeMetrics {
        let scale = ctx.scale.max(1.0);
        let metrics = ctx.canvas.measure_text_metrics_styled(
            "",
            // The area is given the size whole, as `TextStyle` holds it.
            (font_size as u32) as f32 * scale,
            0.0,
            fonts::code_family(),
            FontStyle::Normal,
            400,
        );
        CodeMetrics::from_font(metrics.ascent, metrics.descent, metrics.line_height, scale)
            .filter(|code| code.line_height >= 1.0)
            .unwrap_or_else(|| {
                CodeMetrics::estimate((font_size * MERGE_LINE_HEIGHT_RATIO).max(12.0), font_size)
            })
    }

    /// Every horizontal scroller of the view: `Ours`, `Result` and `Theirs`.
    fn horizontal_scrollers(&self) -> [ScrollController; 3] {
        [
            self.scroll_left_x.clone(),
            self.scroll_center_x.clone(),
            self.scroll_right_x.clone(),
        ]
    }

    /// Every vertical scroller of the view: the `Result` pane first, then what follows it.
    fn vertical_scrollers(&self) -> [ScrollController; 5] {
        [
            self.scroll_y.clone(),
            self.scroll_left_y.clone(),
            self.scroll_right_y.clone(),
            self.scroll_left_gutter_y.clone(),
            self.scroll_right_gutter_y.clone(),
        ]
    }

    fn attach_result_listener(&mut self) {
        let model = Rc::clone(&self.model);
        let prog = Rc::clone(&self.programmatic_edit);
        let feed = Rc::clone(&self.feed);
        // The text the model was last given. The controller also speaks when only the caret or the
        // selection moved, and the model would then read the whole file for nothing.
        let seen: RefCell<Option<TextEditingValue>> = RefCell::new(None);
        let listener = self.result_controller.listen(move |value| {
            let unchanged = seen
                .borrow()
                .as_ref()
                .is_some_and(|seen| seen.same_text(value));
            // Remembered for a programmatic edit too, or undoing it back to the text before it
            // would be taken for no change.
            *seen.borrow_mut() = Some(value.clone());
            if prog.get() || unchanged {
                return;
            }
            let edit = model
                .borrow_mut()
                .sync_result_text(&value.text());
            if let Some(edit) = edit {
                feed.text_changed(&model.borrow(), Some(edit.lines), edit.layout_changed);
            }
        });
        self.result_listener = Some(listener);
    }

    fn set_controller_text(&self, text: &str) {
        replace_all_text(&self.result_controller, &self.programmatic_edit, text);
        self.result_controller.select_bytes(0, 0);
    }
}

fn replace_all_text(controller: &TextEditingController, programmatic: &Cell<bool>, new_text: &str) {
    let old_len = controller.snapshot().len();
    programmatic.set(true);
    controller.replace_range(0..old_len, new_text);
    programmatic.set(false);
}
