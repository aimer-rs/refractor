use super::context_menu::show_tree_menu;
use super::file_row::{FileRow, HEIGHT as ROW_HEIGHT};
use super::tree_drag::{DraggedEntries, accept_drop, accept_files};
use refractor_base::tree::Row;
use refractor_workspace::workspace::{Workspace, notifier, run_tree_action};
use refractor_workspace::tree_ops;
use crate::components::pad::pad;
use crate::fonts;
use crate::screen::editor::side_panel::HEADER_HEIGHT;
use crate::theme::CodeTheme;
use refractor_workspace::tree_menu::Action as TreeAction;
use aimer::decoration::Decoration;
use aimer::dnd::{DragTarget, DragTargetState, DropZone};
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::{BorderRadius, TextAlign, Theme};
use aimer::{
    BuildContext, ChildBuilder, Color, Column, Container, Dimension, Expanded, FocusNode, Focusable,
    NumberExt, ProviderContext, ProviderHandle, ScrollBehavior, ScrollController, Scrollable,
    Shortcuts, SizedBox, Stack, State, StateView, StatefulWidget, Text, Vec2d, Widget, list,
};
use std::path::PathBuf;
use std::rc::Rc;

/// Bottom padding inside the scrollable tree so the root drop zone stays reachable below the last row.
const BOTTOM_PAD: u32 = 48;
/// Extra vertical space occupied by the 2px root drop indicator line and its 4px top margin.
const DROP_LINE_EXTENT: f32 = 6.0;
/// How many rows `PageUp` / `PageDown` step by.
const PAGE_STEP: isize = 10;

/// Scrolls `scroll` only when row `index` lies outside the visible viewport.
fn reveal_row(scroll: &ScrollController, index: usize, row_count: usize, top_pad: u32) {
    let row_h = ROW_HEIGHT as f32;
    let content_h =
        top_pad as f32 + row_count as f32 * row_h + DROP_LINE_EXTENT + BOTTOM_PAD as f32;
    let max_y = scroll.max_extent().y;
    if max_y <= 0.0 {
        return;
    }
    let viewport_h = (content_h - max_y).max(row_h);
    let top = top_pad as f32 + index as f32 * row_h;
    let bottom = top + row_h;
    let current = scroll.offset().y;
    if top < current {
        scroll.jump_to(Vec2d { x: 0.0, y: top });
    } else if bottom > current + viewport_h {
        scroll.jump_to(Vec2d {
            x: 0.0,
            y: (bottom - viewport_h).max(0.0),
        });
    }
}

/// Moves keyboard focus to the file tree's `Focusable` anchor after the current scroll-view event dispatch finishes, so the
/// scrollable's nested dispatcher does not swallow the pending focus request before the window dispatcher sees it.
pub(super) fn request_tree_focus(focus: &FocusNode) {
    if let Some(venus) = aimer::Venus::current() {
        let focus = focus.clone();
        venus.spawn(async move {
            focus.request_focus();
            aimer::events::window::request_animation_frame();
        });
    } else {
        focus.request_focus();
    }
}

/// The folder's files, as a scrollable, focusable list of rows with keyboard navigation.
#[derive(Clone, StatefulWidget)]
pub struct FileTree;

struct FileTreeState {
    scroll: ScrollController,
}

impl State<FileTree> for FileTreeState {
    fn create(_widget: FileTree) -> Self {
        Self {
            scroll: ScrollController::new(),
        }
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let focus = store.read().tree_focus();
        // The rows are made when the folder changes, and shared: this is a handle to them.
        let rows = ctx.select::<Workspace, Rc<Vec<Row>>>(|space| space.rows());
        let top_pad = if rows.is_empty() { 8 } else { 2 };

        let child = if rows.is_empty() {
            Text::new("This folder is empty")
                .text_align(TextAlign::TopCenter)
                .text_style(fonts::ui().font_size(13).color(theme.muted))
                .boxed()
        } else {
            Column::new()
                .children(FileRow::from_rows(&rows, &focus))
                .boxed()
        };

        let root = store.read().root.clone();
        let check_root = root.clone();
        let import_root = root.clone();
        let drop_store = store.clone();
        let import_store = store.clone();
        let (outer_root, outer_store) = (import_root.clone(), import_store.clone());
        // Clicking blank space focuses the tree and clears any selection; right-clicking also opens the menu for the workspace root.
        let blank_store = store.clone();
        let blank_focus = focus.clone();
        let blank = GestureDetector::new()
            .on_gesture(move |event: GestureEvent| match event {
                GestureEvent::TapDown { pointer }
                    if pointer.button == PointerButton::Secondary =>
                {
                    request_tree_focus(&blank_focus);
                    if !blank_store.read().selected_entries.is_empty() {
                        blank_store.update(|space| space.clear_selection());
                    }
                    show_tree_menu(theme, pointer.pos, None, blank_store.clone());
                }
                GestureEvent::Tap { pointer }
                    if pointer.button != PointerButton::Secondary =>
                {
                    request_tree_focus(&blank_focus);
                    if !blank_store.read().selected_entries.is_empty() {
                        blank_store.update(|space| space.clear_selection());
                    }
                }
                _ => {}
            })
            .child(
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0)),
            );

        let child = ChildBuilder::from_widget(child);
        // The root drop target sits inside `Scrollable` so drag follow-up events routed by the scrollable reach it when dropping
        // outside any specific row (e.g. on the tree's padding or empty area).
        let scrollable_content = DragTarget::<DraggedEntries>::new()
            .will_accept(move |dragged: &DraggedEntries| {
                tree_ops::can_drop_all(&dragged.paths, &check_root)
            })
            .on_accept(move |dragged: DraggedEntries| {
                accept_drop(dragged, root.clone(), &drop_store);
            })
            .child(move |drop_state: DragTargetState| {
                let (child, zone_store, zone_root) = (child.clone(), import_store.clone(), import_root.clone());
                // Files dragged in from another application are copied into the workspace folder when they land here, outside any row.
                DropZone::new()
                    .on_drop(move |paths: Vec<PathBuf>| {
                        accept_files(paths, zone_root.clone(), &zone_store)
                    })
                    .child(move |zone: DragTargetState| {
                        let indicator = if (drop_state.is_hovered && drop_state.will_accept) || zone.is_hovered {
                            theme.marker
                        } else {
                            Color::Transparent
                        };
                        let drop_line = Container::new()
                            .height(2)
                            .width(Dimension::Percent(100.0))
                            .margin(pad(4, 10, 0, 10))
                            .decoration([BorderRadius::all(1.px()).notype(), indicator.notype()])
                            .child(SizedBox::new());
                        Container::new()
                            .width(Dimension::Percent(100.0))
                            .padding(pad(top_pad, 0, BOTTOM_PAD, 0))
                            .child(Column::new().children(list![
                                child.clone(),
                                drop_line
                            ]))
                    })
            });

        // `Focusable` sits beside `Scrollable` (not wrapping it) so `Scrollable::on_key_press` does not consume Arrow/Home/End/PageUp/PageDown
        // before the tree's own focus-scoped `Shortcuts` handle them. Wrapping `blank` (which records real layout bounds) below `HEADER_HEIGHT`
        // keeps `Focusable` bounded to the tree area below the titlebar strip so titlebar presses remain unclaimed and can drag the window.
        // The blank space under the last row, which the scrolled content does not reach, copies files dragged in from another application
        // into the workspace folder too: the whole tree takes them, as it takes a row of itself.
        let blank = ChildBuilder::from_widget(blank);
        let blank = DropZone::new()
            .on_drop(move |paths: Vec<PathBuf>| accept_files(paths, outer_root.clone(), &outer_store))
            .child(move |_zone: DragTargetState| blank.clone());
        let focus_anchor = Focusable::new().node(focus).child(blank);
        let below_header = Column::new().children(list![
            Expanded::new().child(focus_anchor),
        ]);
        let tree_body = Stack::new()
            .add_child(below_header)
            .add_child(
                Scrollable::new()
                    .key("refractor-panel-filetree-scrollable")
                    .controller(this.scroll.clone())
                    .vertical_scroll_bar(None)
                    .scroll_behavior(ScrollBehavior::no_bounce())
                    .child(scrollable_content),
            );

        let step = |delta: isize, extend: bool| {
            let (store, scroll) = (store.clone(), this.scroll.clone());
            move || {
                let mut landed = None;
                let mut count = 0;
                store.update(|space| {
                    landed = space.navigate_tree(delta, extend);
                    count = space.rows().len();
                });
                if let Some(index) = landed {
                    reveal_row(&scroll, index, count, top_pad);
                }
            }
        };
        let edge = |end: bool, extend: bool| {
            let (store, scroll) = (store.clone(), this.scroll.clone());
            move || {
                let mut landed = None;
                let mut count = 0;
                store.update(|space| {
                    landed = space.navigate_tree_edge(end, extend);
                    count = space.rows().len();
                });
                if let Some(index) = landed {
                    reveal_row(&scroll, index, count, top_pad);
                }
            }
        };
        let right = {
            let (store, scroll) = (store.clone(), this.scroll.clone());
            move || {
                let mut landed = None;
                let mut count = 0;
                store.update(|space| {
                    landed = space.tree_expand_or_descend();
                    count = space.rows().len();
                });
                if let Some(index) = landed {
                    reveal_row(&scroll, index, count, top_pad);
                }
            }
        };
        let left = {
            let (store, scroll) = (store.clone(), this.scroll.clone());
            move || {
                let mut landed = None;
                let mut count = 0;
                store.update(|space| {
                    landed = space.tree_collapse_or_ascend();
                    count = space.rows().len();
                });
                if let Some(index) = landed {
                    reveal_row(&scroll, index, count, top_pad);
                }
            }
        };
        let activate = |focus_editor: bool| {
            let store = store.clone();
            move || {
                let notify = notifier(&store);
                store.update(|space| space.activate_selected_tree_row(notify, focus_editor));
            }
        };
        let tree_cmd = |action: TreeAction| {
            let store = store.clone();
            move || {
                let target = store.read().target_for_menu_bar();
                run_tree_action(action, target, &store);
            }
        };
        let select_all = {
            let store = store.clone();
            move || store.update(|space| space.select_all_tree())
        };
        let clear = {
            let store = store.clone();
            move || {
                if !store.read().selected_entries.is_empty() {
                    store.update(|space| space.clear_selection());
                }
            }
        };

        // Focus-scoped shortcuts: active only while the sidebar tree owns keyboard focus.
        let nav = Shortcuts::new()
            .repeat(true)
            .bind_str("Down", step(1, false))
            .bind_str("Up", step(-1, false))
            .bind_str("Shift+Down", step(1, true))
            .bind_str("Shift+Up", step(-1, true))
            .bind_str("Right", right)
            .bind_str("Left", left)
            .bind_str("PageDown", step(PAGE_STEP, false))
            .bind_str("PageUp", step(-PAGE_STEP, false))
            .bind_str("Home", edge(false, false))
            .bind_str("End", edge(true, false))
            .bind_str("Shift+Home", edge(false, true))
            .bind_str("Shift+End", edge(true, true))
            .child(tree_body);

        Shortcuts::new()
            .bind_str("Enter", activate(true))
            .bind_str("Space", activate(false))
            .bind_str("CmdOrCtrl+A", select_all)
            .bind_str("CmdOrCtrl+C", tree_cmd(TreeAction::Copy))
            .bind_str("CmdOrCtrl+X", tree_cmd(TreeAction::Cut))
            .bind_str("CmdOrCtrl+V", tree_cmd(TreeAction::Paste))
            .bind_str("F2", tree_cmd(TreeAction::Rename))
            .bind_str("CmdOrCtrl+Backspace", tree_cmd(TreeAction::Delete))
            .bind_str("Delete", tree_cmd(TreeAction::Delete))
            .bind_str("Escape", clear)
            .child(nav)
    }
}

/// Measures what a big folder costs the tree, in the debug build, in a headless window:
/// `cargo nextest run -p refractor-ui --run-ignored only bench_file_tree --no-capture`. One at a time: benchmarks that run together
/// disturb each other.
#[cfg(test)]
mod bench {
    use super::*;
    use aimer::modal::ModalHost;
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::style::AnimatedTheme;
    use aimer::time::{Duration, Instant};
    use aimer::{AimerApp, AnyWidget, HeadlessAimerApp, HeadlessOptions, Provider, StatelessWidget};
    use refractor_base::scratch::Scratch;
    use refractor_base::settings::Settings;
    use std::cell::RefCell;

    /// Takes the handle of the workspace for the test to change it, and shows the tree in a window that is 700 px tall.
    #[derive(Clone, StatelessWidget)]
    struct Capture(Rc<RefCell<Option<ProviderHandle<Workspace>>>>);

    impl StatelessWidget for Capture {
        fn build(&self, ctx: &BuildContext) -> impl Widget {
            *self.0.borrow_mut() = Some(ProviderHandle::<Workspace>::of(ctx));
            SizedBox::new()
                .width(Dimension::Px(300.0))
                .height(Dimension::Px(700.0))
                .box_child(FileTree)
        }
    }

    /// A project in a scratch folder, shown in the tree in a headless window.
    struct Opened {
        app: HeadlessAimerApp<ModalHost<AnyWidget>>,
        store: ProviderHandle<Workspace>,
        scratch: Scratch,
        /// How long the window took to start and show the first frames, in milliseconds.
        first_frames: f64,
    }

    /// A project with a `docs` folder and a `src` folder of `files` files, with `src` open: the tree has `files + 2` rows.
    fn open(files: usize) -> Opened {
        let scratch = Scratch::new(&format!("tree-bench-{files}"));
        let src = scratch.0.join("src");
        std::fs::create_dir_all(&src).expect("a folder");
        for n in 0..files {
            std::fs::write(src.join(format!("module_{n:05}.rs")), "").expect("a file");
        }
        std::fs::create_dir_all(scratch.0.join("docs")).expect("a folder");
        let mut space = Workspace::new(scratch.0.clone());
        space.toggle(&src);
        let slot = Rc::new(RefCell::new(None));
        let capture = Capture(Rc::clone(&slot));
        // Its type is erased, so that the window can be named.
        let widget: AnyWidget = AnimatedTheme::new()
            .data(CodeTheme::dark())
            .duration(Duration::ZERO)
            .child(
                Provider::new()
                    .create(Settings::default)
                    .child(Provider::new().create(move || space.clone()).child(capture)),
            )
            .boxed();
        let started = Instant::now();
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(300, 700),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);
        let first_frames = started.elapsed().as_secs_f64() * 1000.0;
        let store = slot.borrow().clone().expect("the tree was built");
        Opened {
            app,
            store,
            scratch,
            first_frames,
        }
    }

    impl Opened {
        /// How many rows the tree has built: the widgets that are alive, which is what a change of the tree has to go through.
        fn built(&self) -> usize {
            self.app
                .interaction_rects()
                .into_iter()
                .filter(|(name, _)| *name == "FileRow")
                .count()
        }
    }

    fn millis(since: Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1000.0
    }

    /// Opens a folder of `files` files, which is the tree of that many rows, and times what the tree does.
    fn measure(files: usize) {
        let mut tree = open(files);
        let (rows, built) = (tree.store.read().rows().len(), tree.built());
        let steps = 20;

        // Something that touches the workspace and not the rows: what typing and the language server do all the time.
        let started = Instant::now();
        for _ in 0..steps {
            tree.store.update(|space| space.touch());
            tree.app.pump_frames(1);
        }
        let touched = millis(started) / steps as f64;

        // Choosing a row.
        let started = Instant::now();
        for step in 0..steps {
            let chosen = tree
                .scratch
                .0
                .join("src")
                .join(format!("module_{:05}.rs", step % files.max(1)));
            tree.store
                .update(|space| space.select_entry(chosen.clone(), false));
            tree.app.pump_frames(1);
        }
        let selected = millis(started) / steps as f64;

        // Opening and closing the folder that is not big, which is what a user does while the big one is open.
        let docs = tree.scratch.0.join("docs");
        let started = Instant::now();
        for _ in 0..steps {
            tree.store.update(|space| space.toggle(&docs));
            tree.app.pump_frames(2);
        }
        let toggled = millis(started) / steps as f64;

        eprintln!(
            "[TREE] files={files:>5} rows={rows:>5} built={built:>5} | first_frames={:>8.2}ms | per update: touch={touched:>8.2}ms select={selected:>8.2}ms toggle(other folder)={toggled:>8.2}ms",
            tree.first_frames
        );
    }

    #[test]
    #[ignore = "a benchmark"]
    fn bench_file_tree_frames() {
        for files in [50, 500, 2000] {
            measure(files);
        }
    }
}
