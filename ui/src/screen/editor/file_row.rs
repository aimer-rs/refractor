use super::context_menu::show_tree_menu;
use super::tree_drag::{
    AutoExpandTimer, DraggedEntries, TreeRowInteraction, accept_drop, accept_files, drag_feedback,
};
use super::tree_view::{
    AnimatedCollapse, FolderAnimation, ROW_HEIGHT, chevron, chevron_spacer, row_shell,
};
use crate::components::icon::material;
use crate::components::popup::Popup;
use crate::file_icons::{file_icon, folder_icon};
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::animation::{Animated, AnimationController, AnimationEffect, curves};
use aimer::dnd::{DragSession, DragTarget, DragTargetState, DropZone};
use aimer::events::element::Modifiers;
use aimer::input::mouse_region::MouseRegion;
use aimer::share::{RcProjectExt, ShareRef, Shared};
use aimer::style::{LayoutSpacing, TextOverflow, Theme};
use aimer::text::Text;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, ChildBuilder, Color, Column, Expanded, FocusNode, Key,
    ProviderContext, ProviderHandle, Row as Line, State, StateUpdater, StateView, StatefulWidget,
    Widget, list,
};
use refractor_base::tree::Row;
use refractor_git::Change;
use refractor_workspace::tree_ops;
use refractor_workspace::workspace::{Workspace, notifier};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

/// Opacity applied to a file-tree row while it is being dragged.
const DRAGGING_OPACITY: f32 = 0.4;
/// Duration of the source row's dim-in and restore fade when dragging.
const DRAG_DIM_DURATION: Duration = Duration::from_millis(180);

/// Smoothly dims a row while its path is being dragged and fades it back in on release, isolated inside `TreeRowInteraction` so
/// starting a drag never rebuilds the element holding pointer capture.
#[derive(Clone, StatefulWidget)]
struct DragDim {
    path: PathBuf,
    child: ChildBuilder,
}

struct DragDimState {
    path: PathBuf,
    child: ChildBuilder,
    controller: AnimationController,
    was_dragging: Cell<bool>,
}

impl State<DragDim> for DragDimState {
    fn create(widget: DragDim) -> Self {
        Self {
            path: widget.path,
            child: widget.child,
            controller: AnimationController::new(DRAG_DIM_DURATION, curves::EASE_OUT),
            was_dragging: Cell::new(false),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.path = new.path;
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let path = this.path.clone();
        let dragging = ctx.select::<Workspace, bool>(move |space| space.is_dragging(&path));
        if dragging != this.was_dragging.replace(dragging) {
            if dragging {
                this.controller.forward();
            } else {
                this.controller.reverse();
            }
        }
        Animated::new(
            this.controller.clone(),
            AnimationEffect::Opacity {
                from: 1.0,
                to: DRAGGING_OPACITY,
            },
            this.child.clone(),
        )
    }
}

/// How tall a row is.
pub(super) const HEIGHT: u32 = ROW_HEIGHT;

/// The color of a name git has something to say of.
pub fn change_color(change: Option<Change>, theme: &CodeTheme) -> Color {
    match change {
        None => theme.text,
        Some(Change::Ignored) => theme.muted,
        Some(Change::Deleted) => theme.deleted,
        Some(Change::Conflict) => theme.warning,
        Some(_) => theme.accent,
    }
}

/// One row of the file tree: a folder, which opens and closes with a collapsible reveal and rotating
/// chevron, or a file, which opens in a tab.
///
/// The row watches only what concerns it, whether its file is the one shown and what git says of
/// it, so typing does not rebuild the tree.
#[derive(Clone, StatefulWidget)]
pub struct FileRow {
    key: Option<Key>,
    row: ShareRef<Row>,
    tree_focus: FocusNode,
    /// Preorder slice of all descendants under this folder, projected from the shared `Rc<Vec<Row>>`.
    children: ShareRef<[Row]>,
    snap_closed: bool,
}

impl FileRow {
    pub fn with_children(
        row: ShareRef<Row>,
        tree_focus: FocusNode,
        children: ShareRef<[Row]>,
    ) -> Self {
        let key = Some(Key::from(row.path.to_string_lossy().into_owned()));
        Self {
            key,
            row,
            tree_focus,
            children,
            snap_closed: false,
        }
    }

    /// Groups the top-level entries of preorder `rows` into `FileRow` widgets, projecting each
    /// expanded folder's contiguous descendant slice out of the same shared `Rc<Vec<Row>>`.
    pub fn from_rows(rows: &Rc<Vec<Row>>, tree_focus: &FocusNode) -> Vec<Self> {
        let slice = rows.project(|r| r.as_slice());
        Self::direct_children(slice, 0, tree_focus.clone(), false).collect()
    }

    /// Yields the direct `FileRow` children at `depth` from a preorder `rows` slice without
    /// allocating child buffers, projecting each expanded folder's descendant range from `rows`.
    fn direct_children(
        rows: ShareRef<[Row]>,
        depth: usize,
        tree_focus: FocusNode,
        snap_closed: bool,
    ) -> impl Iterator<Item = Self> {
        let mut index = 0;
        std::iter::from_fn(move || {
            let slice = rows.get();
            let current = slice.get(index)?;
            if current.depth < depth {
                return None;
            }
            let i = index;
            let row_depth = current.depth;
            let is_expanded_dir = current.is_dir && current.expanded;
            index += 1;
            let start = index;
            while let Some(next) = slice.get(index) {
                if next.depth <= row_depth {
                    break;
                }
                index += 1;
            }
            let end = index;
            let row = rows.clone().project(move |r| &r[i]);
            let children = if is_expanded_dir && start < end {
                rows.clone().project(move |r| &r[start..end])
            } else {
                rows.clone().project(|r| &r[0..0])
            };
            let mut node = Self::with_children(row, tree_focus.clone(), children);
            if snap_closed {
                node.snap_closed = true;
            }
            Some(node)
        })
    }
}

struct FileRowState {
    row: ShareRef<Row>,
    tree_focus: FocusNode,
    hovered: bool,
    auto_expand: Rc<AutoExpandTimer>,
    expanded: bool,
    animation: FolderAnimation,
    children: ShareRef<[Row]>,
    snap_closed: bool,
    snap_children: bool,
}

impl State<FileRow> for FileRowState {
    fn create(widget: FileRow) -> Self {
        let expanded = widget.row.is_dir && widget.row.expanded;
        Self {
            row: widget.row,
            tree_focus: widget.tree_focus,
            hovered: false,
            auto_expand: Rc::default(),
            expanded,
            animation: FolderAnimation::new(expanded),
            children: widget.children,
            snap_closed: widget.snap_closed,
            snap_children: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        if self.row.path != new.row.path {
            self.auto_expand.cancel();
            self.expanded = new.expanded;
            self.animation = new.animation;
            self.children = new.children;
            self.snap_closed = false;
            self.snap_children = false;
        } else if new.row.is_dir {
            let now_expanded = new.row.expanded;
            if now_expanded {
                self.snap_children = !self.expanded && self.animation.body.value() <= 0.01;
                self.children = new.children;
                if !self.expanded {
                    self.expanded = true;
                    self.animation.expand();
                }
            } else if self.expanded {
                self.expanded = false;
                self.snap_children = false;
                if new.snap_closed {
                    self.children = new.children;
                    self.animation.snap_closed();
                } else {
                    self.animation.collapse();
                }
            } else if new.snap_closed && !self.children.is_empty() {
                self.snap_children = false;
                self.children = new.children;
                self.animation.snap_closed();
            }
        }
        self.row = new.row;
        self.tree_focus = new.tree_focus;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);

        let root = store.read().root.clone();
        let dest_dir = tree_ops::target_dir(&root, Some((&this.row.path, this.row.is_dir)));
        let drop_timer = this.auto_expand.as_share_ref();
        let row = this.row.clone();
        let target_row = row.clone();
        let chevron_controller = this.animation.chevron.clone();
        let tap_focus = this.tree_focus.clone();

        let target = FileRow::target(
            ctx,
            Shared::new(dest_dir),
            drop_timer,
            row,
            store,
            chevron_controller,
            theme,
            this.updater(),
        );

        // `TreeRowInteraction` sits outside `DragTarget` and `DragDim` so hover/opacity rebuilds never replace the captured drag element.
        let header = || FileRow::header(store, target_row, theme, tap_focus, target);

        if this.row.is_dir {
            Column::new()
                .children([
                    header(),
                    AnimatedCollapse::new(
                        this.animation.body.clone(),
                        Column::new().children(FileRow::direct_children(
                            this.children.clone(),
                            this.row.depth + 1,
                            this.tree_focus.clone(),
                            this.snap_children,
                        )),
                    )
                    .notype(),
                ])
                .notype()
        } else {
            header()
        }
    }
}

impl FileRow {
    /// The row itself, which takes what is dropped on it into `dest_dir`: the folder of a folder's
    /// row, and the folder that holds a file's. What the row shows is asked of its own path.
    fn target(
        ctx: &BuildContext,
        dest_dir: Shared<PathBuf>,
        drop_timer: ShareRef<AutoExpandTimer>,
        row: ShareRef<Row>,
        store: ProviderHandle<Workspace>,
        chevron_controller: AnimationController,
        theme: CodeTheme,
        updater: StateUpdater<FileRowState>,
    ) -> AnyWidget {
        let own = row.clone();
        let (shown, selected) = ctx.select::<Workspace, (bool, bool)>({
            move |space| {
                let shown = space
                    .active_document()
                    .is_some_and(|document| document.path == own.path);
                (shown, space.is_selected(&own.path))
            }
        });
        let own = row.clone();
        let (change, inside, cut, crate_name) = ctx
            .select::<Workspace, (Option<Change>, bool, bool, Option<Rc<str>>)>({
                move |space| {
                    (
                        space.change_of(&own.path),
                        space.has_changes_inside(&own.path),
                        space.is_cut(&own.path),
                        // Only a folder that holds a crate of another name has one, so this is not an allocation for most rows.
                        space.crate_name_of(&own.path),
                    )
                }
            });
        let drop_store = store;
        let hover_timer = drop_timer.clone();
        let hovered = updater.read_state().hovered;
        let drop_path = dest_dir.clone();
        DragTarget::<DraggedEntries>::new()
            .will_accept({
                move |dragged: &DraggedEntries| tree_ops::can_drop_all(&dragged.paths, &drop_path)
            })
            .on_accept({
                let value = dest_dir.clone();
                move |dragged: DraggedEntries| {
                    drop_timer.cancel();
                    accept_drop(dragged, &value, &drop_store);
                }
            })
            .child(move |drop_state: DragTargetState| {
                let (row, store, hover_timer, chevron_controller) = (
                    row.clone(),
                    store,
                    hover_timer.clone(),
                    chevron_controller.clone(),
                );
                let (zone_dir, zone_store) = (dest_dir.clone(), store);
                let crate_name = crate_name.clone();
                // Files dragged in from another application are copied into the folder of this row, or the one of the file's: the row
                // is lit as it is for a row of the tree dragged onto it.
                DropZone::new()
                    .on_drop(move |paths: Vec<PathBuf>| {
                        accept_files(paths, zone_dir.as_ref(), &zone_store)
                    })
                    .child(move |zone: DragTargetState| {
                        let drop_highlight =
                            (drop_state.is_hovered && drop_state.will_accept) || zone.is_hovered;
                        if row.is_dir && !row.expanded && drop_highlight {
                            hover_timer.arm(row.path.clone(), store);
                        } else {
                            hover_timer.cancel();
                        }

                        let background = if drop_highlight {
                            theme.marker.with_alpha(Popup::ROW_HIGHLIGHT)
                        } else if shown {
                            theme.selected
                        } else if selected || (hovered && !DragSession::is_active()) {
                            theme.hover.with_alpha(0.01)
                        } else {
                            Color::Transparent
                        };
                        // A folder with changes inside is named in the color of a change, though it has none itself.
                        // A staged Cut entry is dimmed until pasted or cleared.
                        let name_color = if cut {
                            theme.muted
                        } else {
                            match (change, row.is_dir && inside) {
                                (None, true) => theme.accent,
                                (change, _) => change_color(change, &theme),
                            }
                        };
                        let lead: AnyWidget = if row.is_dir {
                            chevron(chevron_controller.clone(), &theme)
                        } else {
                            chevron_spacer()
                        };
                        let kind = material(
                            if row.is_dir {
                                folder_icon(&row.name)
                            } else {
                                file_icon(&row.name)
                            },
                            16,
                        );
                        let name = Text::new(row.name.clone()).text_style(
                            fonts::ui()
                                .font_size(13)
                                .color(name_color)
                                .text_overflow(TextOverflow::Clip)
                                .font_weight(aimer::FontWeight::Normal),
                        );
                        // A folder that holds a crate of another name than its own: `moew aimer_moew`.
                        let label: AnyWidget = match &crate_name {
                            Some(crate_name) => Line::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(6))
                                .children(list![
                                    name,
                                    Text::new(crate_name.to_string()).text_style(
                                        fonts::ui()
                                            .font_size(12)
                                            .color(theme.muted)
                                            .text_overflow(TextOverflow::Clip)
                                            .font_weight(aimer::FontWeight::Normal),
                                    ),
                                ])
                                .notype(),
                            None => name.notype(),
                        };
                        let content = Line::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(6))
                            .children(list![
                                lead,
                                kind,
                                Expanded::new().child(label),
                                // mark,
                            ]);

                        MouseRegion::new()
                            .on_hover_enter(move || {
                                if !DragSession::is_active() {
                                    updater.set_state(|state| state.hovered = true);
                                }
                            })
                            .on_hover_exit(move || {
                                updater.set_state(|state| state.hovered = false);
                            })
                            .child(DragDim {
                                path: row.path.clone(),
                                child: ChildBuilder::from_widget(row_shell(
                                    row.depth, background, &theme, content,
                                )),
                            })
                    })
            })
            .notype()
    }

    fn header<W>(
        store: ProviderHandle<Workspace>,
        row: ShareRef<Row>,
        theme: CodeTheme,
        focus_node: FocusNode,
        dragged_child: W,
    ) -> AnyWidget
    where
        W: Widget + 'static,
    {
        let drag_store = store;
        TreeRowInteraction::new(
            {
                let store = store;
                let row = row.clone();
                move || {
                    let space = store.read();
                    let paths = if space.is_selected(&row.path) && space.selected_entries.len() > 1
                    {
                        let selected: Vec<PathBuf> = space
                            .selected_entries_list()
                            .into_iter()
                            .map(|(p, _)| p)
                            .collect();
                        tree_ops::prune_descendants(&selected)
                    } else {
                        vec![row.path.clone()]
                    };
                    DraggedEntries {
                        paths,
                        name: row.name.clone(),
                        is_dir: row.is_dir,
                    }
                }
            },
            move |entries| drag_feedback(entries, theme),
            move |active| {
                drag_store.update(|space| match active {
                    Some(paths) => space.set_dragging(paths),
                    None => space.clear_dragging(),
                });
            },
            {
                let store = store;
                let value = focus_node.clone();
                let row = row.clone();
                move || {
                    super::file_tree::request_tree_focus(&value);
                    let modifiers = Modifiers::current();
                    if modifiers.shift {
                        store.update(|space| space.select_range_to(row.path.clone(), row.is_dir));
                    } else if modifiers.command() {
                        store.update(|space| {
                            space.toggle_select_entry(row.path.clone(), row.is_dir)
                        });
                    } else if row.is_dir {
                        store.update(|space| {
                            space.select_entry(row.path.clone(), true);
                            space.toggle(&row.path);
                        });
                    } else {
                        let notify = notifier(&store);
                        // The reason a file could not be opened is in the workspace's message.
                        store.update(|space| {
                            space.select_entry(row.path.clone(), false);
                            let _ = space.open_or_resolve(&row.path, notify);
                        });
                    }
                }
            },
            {
                let store = store;

                move |pos| {
                    super::file_tree::request_tree_focus(&focus_node);
                    let target = (row.path.clone(), row.is_dir);
                    store.update(|space| {
                        space.ensure_selected_for_context_menu(target.0.clone(), target.1)
                    });
                    show_tree_menu(theme, pos, Some(target), store);
                }
            },
            dragged_child,
        )
        .notype()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::pad::pad;
    use crate::screen::editor::tree_view::{GUIDE_ALPHA, guide_colors_for_depth};
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
    use aimer::quiver::winit::event::{DeviceId, MouseScrollDelta, TouchPhase, WindowEvent};
    use aimer::time::Duration;
    use aimer::{AimerApp, Column, Container, Dimension, ScrollController, Scrollable, SizedBox};
    use std::cell::RefCell;

    #[derive(Clone, StatefulWidget)]
    struct HoverProbeRow {
        index: usize,
        hovered_rows: Rc<RefCell<Vec<bool>>>,
    }

    struct HoverProbeRowState {
        index: usize,
        hovered: bool,
        hovered_rows: Rc<RefCell<Vec<bool>>>,
    }

    impl State<HoverProbeRow> for HoverProbeRowState {
        fn create(widget: HoverProbeRow) -> Self {
            Self {
                index: widget.index,
                hovered: false,
                hovered_rows: widget.hovered_rows,
            }
        }

        fn adopt_config_from(&mut self, new: Self) {
            self.index = new.index;
            self.hovered_rows = new.hovered_rows;
        }

        fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
            let index = this.index;
            let hovered_rows = Rc::clone(&this.hovered_rows);
            let hovered = this.hovered;
            hovered_rows.borrow_mut()[index] = hovered;

            let enter_rows = Rc::clone(&hovered_rows);
            let exit_rows = Rc::clone(&hovered_rows);
            let target = DragTarget::<DraggedEntries>::new()
                .will_accept(|_| false)
                .on_accept(|_| {})
                .child(move |_| {
                    let enter_rows = Rc::clone(&enter_rows);
                    let exit_rows = Rc::clone(&exit_rows);
                    MouseRegion::new()
                        .on_hover_enter(move || {
                            enter_rows.borrow_mut()[index] = true;
                            this.set_state(|s| s.hovered = true);
                        })
                        .on_hover_exit(move || {
                            exit_rows.borrow_mut()[index] = false;
                            this.set_state(|s| s.hovered = false);
                        })
                        .child(
                            Container::new()
                                .height(HEIGHT)
                                .width(Dimension::Percent(100.0))
                                .color(if hovered {
                                    Color::Rgb(80, 80, 80)
                                } else {
                                    Color::Transparent
                                })
                                .child(SizedBox::new()),
                        )
                });

            TreeRowInteraction::new(
                move || DraggedEntries {
                    paths: vec![PathBuf::from(format!("/repo/f{index}.rs"))],
                    name: format!("f{index}.rs"),
                    is_dir: false,
                },
                |_| SizedBox::new().width(80).height(20).boxed(),
                |_| {},
                || {},
                |_| {},
                target,
            )
        }
    }

    #[test]
    fn scrolling_sidebar_rows_leaves_at_most_one_row_hovered() {
        let count = 40;
        let hovered_rows = Rc::new(RefCell::new(vec![false; count]));
        let controller = ScrollController::new();
        let rows: Vec<usize> = (0..count).collect();
        let hovered_in = Rc::clone(&hovered_rows);

        let child = ChildBuilder::from_widget(Column::new().list(rows.clone()).builder(
            move |&idx| HoverProbeRow {
                index: idx,
                hovered_rows: Rc::clone(&hovered_in),
            },
        ));

        let root_widget = Scrollable::new()
            .controller(controller.clone())
            .vertical_scroll_bar(None)
            .child(
                DragTarget::<DraggedEntries>::new()
                    .will_accept(|_| false)
                    .on_accept(|_| {})
                    .child(move |_| {
                        let drop_line = Container::new()
                            .height(2)
                            .width(Dimension::Percent(100.0))
                            .child(SizedBox::new());
                        Container::new()
                            .width(Dimension::Percent(100.0))
                            .padding(pad(2, 0, 48, 0))
                            .child(
                                Column::new().children([child.clone().boxed(), drop_line.boxed()]),
                            )
                    }),
            );

        let mut app = AimerApp::start_headless_with(
            root_widget,
            HeadlessOptions {
                size: PhysicalSize::new(400, 400),
                scale_factor: 2.0,
            },
        );
        app.pump_frames(2);

        let device_id = DeviceId::dummy();
        // Place mouse over row 2 (logical y = 60, physical y = 120 at scale 2.0)
        app.send_window_event(WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(100.0, 120.0),
        });
        app.pump_frames(2);

        let initial_hovered: Vec<usize> = hovered_rows
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(i, &h)| h.then_some(i))
            .collect();
        assert_eq!(initial_hovered, vec![2], "row 2 should start hovered");

        // Scroll down across multiple rows using wheel events (like trackpad scrolling).
        for step in 0..15 {
            let phase = if step == 0 {
                TouchPhase::Started
            } else {
                TouchPhase::Moved
            };
            app.send_window_event(WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -48.0)),
                phase,
            });
            app.render_frame();
            let currently_hovered: Vec<usize> = hovered_rows
                .borrow()
                .iter()
                .enumerate()
                .filter_map(|(i, &h)| h.then_some(i))
                .collect();
            assert!(
                currently_hovered.len() <= 1,
                "after scroll step {step} (offset_y={}), expected at most 1 hovered row, got {currently_hovered:?}",
                controller.offset().y
            );
        }
        assert!(
            controller.offset().y > 100.0,
            "expected scroll offset to advance, got {}",
            controller.offset().y
        );
    }

    #[test]
    fn from_rows_groups_open_folder_descendants_into_nested_children() {
        let rows = Rc::new(vec![
            Row {
                path: PathBuf::from("/repo/src"),
                name: "src".into(),
                depth: 0,
                is_dir: true,
                expanded: true,
            },
            Row {
                path: PathBuf::from("/repo/src/screen"),
                name: "screen".into(),
                depth: 1,
                is_dir: true,
                expanded: true,
            },
            Row {
                path: PathBuf::from("/repo/src/screen/file_row.rs"),
                name: "file_row.rs".into(),
                depth: 2,
                is_dir: false,
                expanded: false,
            },
            Row {
                path: PathBuf::from("/repo/src/main.rs"),
                name: "main.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
            },
            Row {
                path: PathBuf::from("/repo/Cargo.toml"),
                name: "Cargo.toml".into(),
                depth: 0,
                is_dir: false,
                expanded: false,
            },
        ]);
        let focus = FocusNode::new();
        let tree = FileRow::from_rows(&rows, &focus);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].row.name, "src");
        assert_eq!(tree[0].children.len(), 3);
        assert!(std::ptr::eq(tree[0].children.as_ptr(), &rows[1]));
        let src_children: Vec<FileRow> = FileRow::direct_children(
            tree[0].children.clone(),
            tree[0].row.depth + 1,
            focus.clone(),
            false,
        )
        .collect();
        assert_eq!(src_children.len(), 2);
        assert_eq!(src_children[0].row.name, "screen");
        assert_eq!(src_children[0].children.len(), 1);
        assert!(std::ptr::eq(src_children[0].children.as_ptr(), &rows[2]));
        let screen_children: Vec<FileRow> = FileRow::direct_children(
            src_children[0].children.clone(),
            src_children[0].row.depth + 1,
            focus,
            false,
        )
        .collect();
        assert_eq!(screen_children.len(), 1);
        assert_eq!(screen_children[0].row.name, "file_row.rs");
        assert_eq!(src_children[1].row.name, "main.rs");
        assert!(src_children[1].children.is_empty());
        assert_eq!(tree[1].row.name, "Cargo.toml");
        assert!(tree[1].children.is_empty());
    }

    #[test]
    fn indent_guide_colors_match_each_indent_level() {
        let theme = CodeTheme::dark();
        assert!(guide_colors_for_depth(0, &theme).is_empty());
        let colors = guide_colors_for_depth(3, &theme);
        assert_eq!(
            colors,
            vec![
                theme.indent_guide(0).with_alpha(GUIDE_ALPHA),
                theme.indent_guide(1).with_alpha(GUIDE_ALPHA),
                theme.indent_guide(2).with_alpha(GUIDE_ALPHA),
            ]
        );
    }

    #[test]
    fn collapsing_and_expanding_folder_retains_children_and_animates_controllers() {
        use aimer::CreateState;

        let open_rows = Rc::new(vec![
            Row {
                path: PathBuf::from("/repo/src"),
                name: "src".into(),
                depth: 0,
                is_dir: true,
                expanded: true,
            },
            Row {
                path: PathBuf::from("/repo/src/lib.rs"),
                name: "lib.rs".into(),
                depth: 1,
                is_dir: false,
                expanded: false,
            },
        ]);
        let focus = FocusNode::new();
        let initial = FileRow::from_rows(&open_rows, &focus).remove(0);
        let mut state = initial.create_state::<FileRowState>();
        assert!(state.expanded);
        assert_eq!(state.children.len(), 1);
        assert_eq!(state.animation.body.value(), 1.0);
        assert_eq!(state.animation.chevron.value(), 0.0);

        let closed_rows = Rc::new(vec![Row {
            path: PathBuf::from("/repo/src"),
            name: "src".into(),
            depth: 0,
            is_dir: true,
            expanded: false,
        }]);
        let collapsed = FileRow::from_rows(&closed_rows, &focus).remove(0);
        state.adopt_config_from(collapsed.create_state::<FileRowState>());
        assert!(!state.expanded);
        assert_eq!(
            state.children.len(),
            1,
            "children stay retained so AnimatedCollapse can animate the body closed"
        );
        assert!(state.animation.body.is_animating());
        assert!(state.animation.chevron.is_animating());
    }

    #[test]
    fn clicking_folder_in_file_tree_animates_expand_and_collapse_heights() {
        use crate::screen::editor::file_tree::FileTree;
        use aimer::Provider;
        use aimer::quiver::winit::event::{ElementState, MouseButton};
        use aimer::style::AnimatedTheme;
        use refractor_base::scratch::Scratch;

        fn collapse_height<W: Widget + 'static>(
            app: &aimer::quiver::HeadlessAimerApp<W>,
        ) -> Option<f32> {
            app.interaction_rects()
                .into_iter()
                .find_map(|(name, rect)| {
                    (name == "AnimatedCollapseElement")
                        .then_some(rect)
                        .flatten()
                        .map(|[_, min_y, _, max_y]| max_y - min_y)
                })
        }

        let scratch = Scratch::new("tree-collapse-anim");
        scratch.file("src/a.rs", "");
        scratch.file("src/b.rs", "");
        let root_path = scratch.0.clone();
        let space = Workspace::new(root_path);
        let tree_focus = space.tree_focus();

        let root_widget = Provider::new()
            .create(move || space.clone())
            .child(
                AnimatedTheme::new()
                    .data(CodeTheme::dark())
                    .duration(Duration::ZERO)
                    .child(FileTree),
            );

        let mut app = AimerApp::start_headless_with(
            root_widget,
            HeadlessOptions {
                size: PhysicalSize::new(260, 400),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);

        let click_folder = |app: &mut aimer::quiver::HeadlessAimerApp<_>| {
            let device_id = DeviceId::dummy();
            // HEADER_HEIGHT is 38, top_pad is 2, so row 0 ("src") spans y = 40..64.
            app.send_window_event(WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(40.0, 52.0),
            });
            for state in [ElementState::Pressed, ElementState::Released] {
                app.send_window_event(WindowEvent::MouseInput {
                    device_id,
                    state,
                    button: MouseButton::Left,
                });
            }
        };

        let full_height = (2 * HEIGHT) as f32;

        // 1. Expand "src"
        click_folder(&mut app);
        let mut expand_heights = Vec::new();
        for _ in 0..80 {
            if app.pump_frames(1) == 0 {
                break;
            }
            if let Some(h) = collapse_height(&app) {
                expand_heights.push(h);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        assert!(
            expand_heights
                .iter()
                .any(|&h| h > 1.0 && h < full_height - 1.0),
            "expand should pass through intermediate heights, got {expand_heights:?}"
        );
        assert!(
            expand_heights.windows(2).all(|w| w[1] >= w[0]),
            "expand heights should increase monotonically, got {expand_heights:?}"
        );
        assert_eq!(expand_heights.last().copied(), Some(full_height));

        // 2. Collapse "src"
        click_folder(&mut app);
        let mut collapse_heights = Vec::new();
        for _ in 0..80 {
            if app.pump_frames(1) == 0 {
                break;
            }
            if let Some(h) = collapse_height(&app) {
                collapse_heights.push(h);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        assert!(
            collapse_heights
                .iter()
                .any(|&h| h > 1.0 && h < full_height - 1.0),
            "collapse should pass through intermediate heights, got {collapse_heights:?}"
        );
        assert!(
            collapse_heights
                .windows(2)
                .all(|w| w[1] <= w[0]),
            "collapse heights should decrease monotonically, got {collapse_heights:?}"
        );
        assert_eq!(collapse_heights.last().copied(), Some(0.0));
        tree_focus.set_focused(false);
    }

    /// The row backgrounds that are lit, and the rows named in the color of a staged Cut, in a tree of
    /// `body/` (open, holding `a.rs` and `b.rs`) and then `z.rs`, after `prepare` has set the workspace up.
    fn tree_marks(name: &str, prepare: impl FnOnce(&mut Workspace, &std::path::Path)) -> TreeMarks {
        use crate::screen::editor::file_tree::FileTree;
        use aimer::Provider;
        use aimer::style::AnimatedTheme;

        let scratch = refractor_base::scratch::Scratch::new(name);
        let body = scratch.0.join("body");
        std::fs::create_dir_all(&body).expect("a folder");
        for file in [body.join("a.rs"), body.join("b.rs"), scratch.0.join("z.rs")] {
            std::fs::write(file, "").expect("a file");
        }
        let mut space = Workspace::new(scratch.0.clone());
        space.toggle(&body);
        prepare(&mut space, &scratch.0);

        // Colors of their own, so that a background says which state lit it.
        let mut theme = CodeTheme::dark();
        theme.hover = Color::Rgb(1, 201, 3);
        theme.selected = Color::Rgb(2, 3, 202);
        let root_widget = Provider::new()
            .create(move || space.clone())
            .child(
                AnimatedTheme::new()
                    .data(theme)
                    .duration(Duration::ZERO)
                    .child(FileTree),
            );
        let mut app = AimerApp::start_headless_with(
            root_widget,
            HeadlessOptions {
                size: PhysicalSize::new(260, 200),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(3);

        // The tree begins 2 px down, and each row is `HEIGHT` tall.
        let row_of = |line: &str| {
            let y = line
                .split_once(" y: ")?
                .1
                .split_once(',')?
                .0
                .parse::<f32>()
                .ok()?;
            Some(((y - 2.0) / HEIGHT as f32) as usize)
        };
        let mut marks = TreeMarks::default();
        for line in app.render_plan() {
            let background = "width: 260.0, height: 24.0 }, color: Color { ";
            if let Some((_, color)) = line.split_once(background) {
                if color.starts_with("r: 1, g: 201, b: 3,") {
                    marks.selected.extend(row_of(&line));
                } else if color.starts_with("r: 2, g: 3, b: 202,") {
                    marks.shown.extend(row_of(&line));
                }
            }
            let muted = "color: Color { r: 160, g: 0, b: 99, a: 255 }";
            if line.contains("DrawText") && line.contains(".rs\"") && line.contains(muted) {
                marks.cut.extend(row_of(&line));
            }
        }
        marks
    }

    /// Row numbers from the top of the tree: `body` is 0, `a.rs` 1, `b.rs` 2 and `z.rs` 3.
    #[derive(Default, Debug)]
    struct TreeMarks {
        selected: Vec<usize>,
        shown: Vec<usize>,
        cut: Vec<usize>,
    }

    #[test]
    fn selecting_a_folder_does_not_light_up_the_files_in_it() {
        let marks = tree_marks("select-folder", |space, root| {
            space.select_entry(root.join("body"), true);
        });
        assert_eq!(marks.selected, [0], "{marks:?}");
    }

    #[test]
    fn a_selected_file_lights_up_its_own_row() {
        let marks = tree_marks("select-file", |space, root| {
            space.select_entry(root.join("body/a.rs"), false);
        });
        assert_eq!(marks.selected, [1], "{marks:?}");
    }

    #[test]
    fn the_open_file_is_marked_on_its_own_row() {
        let marks = tree_marks("open-file", |space, root| {
            space
                .open(&root.join("body/b.rs"), Rc::new(|| {}))
                .expect("the file opens");
        });
        assert_eq!(marks.shown, [2], "{marks:?}");
    }

    #[test]
    fn a_cut_file_is_dimmed_on_its_own_row() {
        let marks = tree_marks("cut-file", |space, root| {
            space.clipboard = Some(refractor_workspace::tree_ops::FileClipboard {
                paths: vec![root.join("body/a.rs")],
                cut: true,
            });
        });
        assert_eq!(marks.cut, [1], "{marks:?}");
    }
}
