mod breadcrumb;
mod cargo_output_panel;
mod cargo_output_view;
mod color_picker_popup;
mod completion_caret;
mod conflict_banner;
mod conflict_canvas;
mod conflict_feed;
mod conflict_panes;
mod conflict_scroll;
mod conflict_selection;
mod conflict_toolbar;
mod conflict_view;
pub(crate) mod context_menu;
mod crumb;
mod definition;
mod diff_canvas;
mod diff_highlight;
mod diff_paint;
mod diff_selection;
mod diff_toolbar;
mod diff_view;
mod editor_area;
mod feature_marker;
mod file_row;
mod file_tree;
mod find_bar;
mod folder_key;
mod git_conflict_row;
mod git_log_branches;
mod git_log_details;
mod git_log_feed;
mod git_log_graph;
mod git_log_panel;
mod git_panel;
mod git_section_header;
mod git_stash;
mod git_stash_row;
mod git_tree_row;
mod go_to_line_card;
mod gutter_cache;
mod hover_card;
mod image_preview;
mod linked_error;
mod lsp_badge;
mod macro_marker;
mod pane;
pub(crate) mod panel_sizes;
mod param_hint_bubble;
mod pointer_track;
mod problem_section;
mod problems_panel;
mod read_only_button;
mod rename_card;
mod run_action;
pub(crate) mod run_anything_layer;
mod run_anything_popup;
mod search_go;
mod search_layer;
mod search_popup;
mod search_preview;
mod search_row;
mod search_tabs;
mod side_panel;
mod status_bar;
mod sudoku_cell;
mod sudoku_clock;
mod sudoku_selection;
mod sudoku_view;
mod svg_preview;
mod svg_toggle;
mod tab;
mod tab_bar;
mod tab_drag;
mod terminal_close_card;
mod terminal_link;
mod terminal_link_overlay;
mod terminal_pane;
mod terminal_panel;
mod test_menu;
mod tree_drag;
mod tree_prompt_card;
mod tree_view;
mod usage_row;
mod usages_card;
mod workspace_label;
mod zoom_controls;

use self::editor_area::EditorArea;
use self::go_to_line_card::GoToLineCard;
use self::panel_sizes::Panel;
use self::run_anything_layer::RunAnythingLayer;
use self::search_layer::SearchLayer;
use self::side_panel::{SidePanel, edge};
use self::status_bar::StatusBar;
use self::terminal_close_card::TerminalCloseCard;
use self::tree_prompt_card::TreePromptCard;
use crate::theme::CodeTheme;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::Theme;
use aimer::{
    BuildContext, Column, Container, Dimension, Direction, Expanded, ProviderContext,
    ProviderHandle, Resizable, Row, Shortcuts, SizedBox, Stack, StatelessWidget, Widget,
};
use refractor_base::settings::{AutoSave, Settings};
use refractor_workspace::workspace::{
    ProblemsTab, Workspace, open_git_commit, open_git_push, refresh_status, save_document,
    schedule_clear_file_activity, toggle_git_panel,
};

/// How wide the file tree starts, and the limits of dragging its right edge, in logical pixels.
const SIDE_PANEL_WIDTH: f32 = 300.0;
const SIDE_PANEL_MIN: f32 = 160.0;
const SIDE_PANEL_MAX: f32 = 560.0;

/// The whole window: the file tree on the left, the tabs and the editor beside it, and the status
/// bar along the bottom, with no title bar of its own: the window's buttons are drawn over the
/// corner of the tree.
#[derive(Clone, StatelessWidget)]
pub struct EditorScreen;

/// Saves the document being edited. The save is made here and not inside an update of the
/// workspace, because a document that becomes unchanged tells the workspace so, which is an update.
fn save_active(store: &ProviderHandle<Workspace>) {
    let Some(document) = store.read().active_document().cloned() else {
        return;
    };
    save_document(store, &document);
}

impl StatelessWidget for EditorScreen {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        // Files are saved by themselves as the settings say, with what the save key saves with.
        let (way, delay) = ctx.select::<Settings, (AutoSave, aimer::time::Duration)>(|settings| {
            (settings.auto_save(), settings.auto_save_delay())
        });
        let auto_save = store.read().auto_save();
        auto_save.configure(way, delay);
        let saving = store;
        auto_save.set_saver(std::rc::Rc::new(move |document| {
            save_document(&saving, document)
        }));
        let listing = store;
        auto_save.watch_window(std::rc::Rc::new(move || listing.read().documents.clone()));
        // What something else changes in an open file is brought into the editor, a moment after it is changed.
        {
            let (listing, reporting) = (store, store);
            store.read().file_sync().start(
                std::rc::Rc::new(move || listing.read().documents.clone()),
                std::rc::Rc::new(move |document, found| {
                    let mut seq = None;
                    reporting.update(|space| {
                        space.report_external(document, &found);
                        if matches!(found, refractor_text::file_sync::Synced::Reloaded) {
                            seq = space
                                .file_activity()
                                .map(|activity| activity.seq);
                        }
                    });
                    if let Some(seq) = seq {
                        schedule_clear_file_activity(&reporting, seq);
                    }
                    // What changed the file may have changed what git says of it.
                    refresh_status(&reporting);
                }),
            );
        }
        // Watch the workspace folder on a background thread for externally created, modified, or
        // deleted files so rust-analyzer's VFS and the file tree stay in sync.
        {
            let (root_store, reporting) = (store, store);
            store.read().workspace_watch().start(
                std::rc::Rc::new(move || {
                    let space = root_store.read();
                    space.has_workspace.then(|| space.root.clone())
                }),
                std::rc::Rc::new(move |events| {
                    reporting.update(|space| space.report_workspace_events(events));
                    refresh_status(&reporting);
                }),
            );
        }
        let page = Container::new().color(theme.editor).child(
            Column::new().children([
                Expanded::new()
                    .child(
                        Row::new().children([
                            // The resizable sits inside a container, as the framework's live-resize test has it: the
                            // pane beside it follows the drag on every frame. Its height is as much as the parent
                            // gives, which is the height of the window.
                            Container::new()
                                .color(theme.sidebar)
                                .child(
                                    Resizable::new()
                                        .width(Panel::Side.size(SIDE_PANEL_WIDTH))
                                        .on_resize(Panel::Side.remember())
                                        .height(f32::MAX)
                                        .min_width(SIDE_PANEL_MIN)
                                        .max_width(SIDE_PANEL_MAX)
                                        .handle_thickness(14.0)
                                        .handle_outset(6.0)
                                        .direction(Direction::RIGHT)
                                        .child(SidePanel),
                                )
                                .boxed(),
                            edge(theme).boxed(),
                            Expanded::new()
                                .child(
                                    SizedBox::new()
                                        .height(Dimension::Percent(100.0))
                                        .box_child(EditorArea),
                                )
                                .boxed(),
                        ]),
                    )
                    .boxed(),
                {
                    let clear_store = store;
                    GestureDetector::new()
                        .on_gesture(move |event: GestureEvent| {
                            if matches!(event, GestureEvent::TapDown { .. })
                                && !clear_store.read().selected_entries.is_empty()
                            {
                                clear_store.update(|space| space.clear_selection());
                            }
                        })
                        .child(StatusBar)
                        .boxed()
                },
            ]),
        );
        let (tree_prompt, go_to_line) = {
            let space = store.read();
            (space.tree_prompt(), space.go_to_line_prompt())
        };
        let layered = Stack::new()
            .add_child(page)
            .add_child(TreePromptCard::new(tree_prompt))
            .add_child(GoToLineCard::new(go_to_line))
            .add_child(TerminalCloseCard);
        let esc_store = store;
        let find_store = store;
        let git_tab_store = store;
        let commit_store = store;
        let push_store = store;
        let terminal_store = store;
        let git_log_store = store;
        let focus_editor_store = store;
        let prev_tab_store = store;
        let next_tab_store = store;
        let new_term_store = store;
        let file_problems_store = store;
        let project_problems_store = store;
        // Window-wide, so saving, finding (CmdOrCtrl+F), problems (CmdOrCtrl+P / CmdOrCtrl+Shift+P),
        //  focus (CmdOrCtrl+0), tab stepping (CmdOrCtrl+[ / CmdOrCtrl+]), new terminal tab (CmdOrCtrl+T when terminal focused),
        //  toggling the git sidebar (CmdOrCtrl+2), terminal (CmdOrCtrl+`), commit/push, and clearing tree selection work wherever focus is.
        Shortcuts::new()
            .window(true)
            .bind_str("CmdOrCtrl+S", move || save_active(&store))
            .bind_str("CmdOrCtrl+F", move || find_store.read().open_find())
            .bind_str("CmdOrCtrl+P", move || {
                file_problems_store.update(|space| space.toggle_problems_tab(ProblemsTab::File))
            })
            .bind_str("CmdOrCtrl+Shift+P", move || {
                project_problems_store
                    .update(|space| space.toggle_problems_tab(ProblemsTab::Project))
            })
            .bind_str("CmdOrCtrl+0", move || {
                focus_editor_store.update(|space| space.focus_editor())
            })
            .bind_str("CmdOrCtrl+[", move || {
                prev_tab_store.update(|space| space.step_tab(-1))
            })
            .bind_str("CmdOrCtrl+]", move || {
                next_tab_store.update(|space| space.step_tab(1))
            })
            .bind_str("CmdOrCtrl+T", move || {
                new_term_store.update(|space| space.new_terminal_if_focused())
            })
            .bind_str("CmdOrCtrl+2", move || toggle_git_panel(&git_tab_store))
            .bind_str("CmdOrCtrl+`", move || {
                terminal_store.update(|space| space.toggle_terminal())
            })
            .bind_str("CmdOrCtrl+Shift+G", move || {
                git_log_store.update(|space| space.toggle_git_log())
            })
            .bind_str("CmdOrCtrl+K", move || open_git_commit(&commit_store))
            .bind_str("CmdOrCtrl+Shift+K", move || open_git_push(&push_store))
            .bind_str("Escape", move || handle_escape(&esc_store))
            .child(RunAnythingLayer::new(SearchLayer::new(layered)))
    }
}

/// Dismisses the topmost active modal, prompt, find bar, or tree selection on `Escape`.
fn handle_escape(store: &ProviderHandle<Workspace>) {
    if color_picker_popup::take_back() {
        return;
    }
    if store.read().notifications_open {
        store.update(|space| space.close_notifications());
    } else if store.read().pending_terminal_close().is_some() {
        store.update(|space| space.cancel_close_terminal());
    } else if store.read().tree_prompt().asking().is_some() {
        store.read().tree_prompt().close();
    } else if store
        .read()
        .go_to_line_prompt()
        .asking()
        .is_some()
    {
        store.read().go_to_line_prompt().close();
    } else if store.read().git_prompt().is_open() {
        store.read().git_prompt().close();
    } else if store.read().find_state().is_open() {
        store.read().close_find();
    } else if !store.read().selected_entries.is_empty() {
        store.update(|space| space.clear_selection());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn escape_dismisses_tree_prompt_before_clearing_tree_selection() {
        let scratch = Scratch::new("esc-tree-prompt");
        let file = scratch.file("a.rs", "fn main() {}\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.select_entry(file.clone(), false);
        space
            .tree_prompt()
            .open_delete(file.clone(), "a.rs".to_owned(), false);

        assert!(space.tree_prompt().asking().is_some());
        assert!(!space.selected_entries.is_empty());

        // Emulate the Escape priority order directly on workspace state.
        if space.tree_prompt().asking().is_some() {
            space.tree_prompt().close();
        }
        assert!(
            space.tree_prompt().asking().is_none(),
            "first Escape aborts the file tree action panel"
        );
        assert!(
            !space.selected_entries.is_empty(),
            "tree selection stays intact until a subsequent Escape"
        );

        space.clear_selection();
        assert!(space.selected_entries.is_empty());
    }

    #[test]
    fn titlebar_strip_presses_are_unclaimed_while_body_presses_still_clear_tree_selection() {
        use aimer::quiver::HeadlessOptions;
        use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
        use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
        use aimer::style::AnimatedTheme;
        use aimer::time::Duration;
        use aimer::{AimerApp, AnyWidget, Provider};
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        let scratch = Scratch::new("titlebar-drag-unclaimed");
        let file = scratch.file("a.rs", "fn main() {}\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.select_entry(file.clone(), false);

        #[derive(Clone, StatelessWidget)]
        struct Harness {
            store_slot: Rc<RefCell<Option<ProviderHandle<Workspace>>>>,
            fallback_hits: Rc<Cell<u32>>,
        }

        impl StatelessWidget for Harness {
            fn build(&self, ctx: &BuildContext) -> impl Widget {
                *self.store_slot.borrow_mut() = Some(ProviderHandle::<Workspace>::of(ctx));
                let hits = Rc::clone(&self.fallback_hits);
                let fallback = GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if matches!(event, GestureEvent::TapDown { .. }) {
                            hits.set(hits.get() + 1);
                        }
                    })
                    .child(
                        SizedBox::new()
                            .width(Dimension::Percent(100.0))
                            .height(Dimension::Percent(100.0)),
                    );
                Stack::new()
                    .add_child(fallback)
                    .add_child(EditorScreen)
            }
        }

        let store_slot = Rc::new(RefCell::new(None));
        let fallback_hits = Rc::new(Cell::new(0));
        let harness = Harness {
            store_slot: Rc::clone(&store_slot),
            fallback_hits: Rc::clone(&fallback_hits),
        };
        let widget: AnyWidget = AnimatedTheme::new()
            .data(CodeTheme::dark())
            .duration(Duration::ZERO)
            .child(
                Provider::new()
                    .create(Settings::default)
                    .create(move || space.clone())
                    .child(harness),
            )
            .boxed();

        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(1000, 600),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);

        let store = (*store_slot.borrow()).expect("workspace store");
        let tree_focus = store.read().tree_focus();
        let device_id = DeviceId::dummy();
        let click = |app: &mut aimer::quiver::HeadlessAimerApp<_>, x: f64, y: f64| {
            app.send_window_event(WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(x, y),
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
        };

        assert!(
            !tree_focus.has_focus(),
            "file tree should start unfocused before clicking"
        );

        // 1. Pressing in the sidebar titlebar strip (beside traffic lights) must not be claimed
        //    or focus the file tree.
        click(&mut app, 150.0, 18.0);
        assert_eq!(
            fallback_hits.get(),
            1,
            "sidebar titlebar strip press should fall through unclaimed so window drag can start"
        );
        assert!(
            !tree_focus.has_focus(),
            "sidebar titlebar strip press must not hit the file tree focus target"
        );

        // 2. Pressing in the empty tab bar area must not be claimed.
        click(&mut app, 600.0, 18.0);
        assert_eq!(
            fallback_hits.get(),
            2,
            "empty tab bar press should fall through unclaimed so window drag can start"
        );

        // 3. Pressing in the editor body below the tab bar still clears file-tree selection.
        assert!(!store.read().selected_entries.is_empty());
        click(&mut app, 600.0, 120.0);
        assert!(
            store.read().selected_entries.is_empty(),
            "pressing in the editor body should still clear file-tree selection"
        );
    }
}
