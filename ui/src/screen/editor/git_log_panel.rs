//! Independent resizable Git Log bottom panel (`CmdOrCtrl+Shift+G`), modeled after JetBrains's
//! 3-pane Git Log tool window: Branches tree | Virtualized Multi-lane Commit Graph & Log | Commit Details.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::events::pointer::PointerButton;
use aimer::input::TextEditingController;
use aimer::input::button::Button;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::TextField;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BorderRadius, BoxDecoration, FontWeight, LayoutSpacing, TextOverflow, Theme};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, ContextMenu,
    ContextMenuItem, ContextMenuShape, Dimension, Direction, Expanded, FocusNode, Icons, Key,
    ProviderContext, ProviderHandle, Resizable, Row, ScrollAxis, ScrollBehavior, ScrollController,
    Scrollable, SizedBox, State, StateUpdater, StateView, StatefulWidget, Vec2d, Venus, Widget,
    list,
};

use super::context_menu;
use super::git_log_branches::{BRANCHES_PANE_WIDTH, branches_pane};
use super::git_log_details::{DETAILS_PANE_WIDTH, details_pane};
use super::git_log_graph::{COMMIT_ROW_HEIGHT, CommitListItem, commit_list_row};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::components::spinner::Spinner;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_git::diff::commit_changed_files;
use refractor_git::log::{
    BranchFilter, DEFAULT_LOG_LIMIT, DateFilter, GitLogData, filter_commits, format_commit_date,
    load_git_log, now_epoch_seconds,
};
use refractor_git::log_graph::compute_graph_layout;
use refractor_git::operations::ChangedFile;
use refractor_workspace::workspace::Workspace;

/// Default height and resize bounds for the independent Git Log bottom panel.
pub const PANEL_HEIGHT: f32 = 280.0;
pub const PANEL_MIN: f32 = 160.0;
pub const PANEL_MAX: f32 = 640.0;

#[derive(Clone)]
struct LogCache {
    root: PathBuf,
    branch_filter: BranchFilter,
    data: Rc<GitLogData>,
}

#[derive(Clone, PartialEq, Eq)]
struct FilterKey {
    root: PathBuf,
    branch_filter: BranchFilter,
    data_gen: u64,
    commit_query: String,
    use_regex: bool,
    case_sensitive: bool,
    user_filter: Option<String>,
    date_filter: DateFilter,
}

struct FilteredCache {
    key: FilterKey,
    now_secs: i64,
    items: Rc<Vec<CommitListItem>>,
}

#[derive(Clone)]
struct SelectedFilesCache {
    root: PathBuf,
    commit_id: String,
    files: Vec<ChangedFile>,
}

thread_local! {
    /// Persists the most recently loaded git log across panel close/reopen so reopening shows
    /// cached commits immediately on frame 1 while refreshing in the background.
    static PERSISTENT_LOG_CACHE: RefCell<Option<LogCache>> = const { RefCell::new(None) };
    /// Persists the most recently loaded changed-file list across close/reopen.
    static PERSISTENT_FILES_CACHE: RefCell<Option<SelectedFilesCache>> = const { RefCell::new(None) };
}

fn cached_log_for(root: &Path, branch_filter: &BranchFilter) -> Option<Rc<GitLogData>> {
    PERSISTENT_LOG_CACHE.with(|cell| {
        cell.borrow().as_ref().and_then(|c| {
            (c.root == root && c.branch_filter == *branch_filter).then(|| Rc::clone(&c.data))
        })
    })
}

fn store_cached_log(root: PathBuf, branch_filter: BranchFilter, data: Rc<GitLogData>) {
    PERSISTENT_LOG_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(LogCache {
            root,
            branch_filter,
            data,
        });
    });
}

fn cached_files_for(root: &Path, commit_id: &str) -> Option<Vec<ChangedFile>> {
    PERSISTENT_FILES_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|c| (c.root == root && c.commit_id == commit_id).then(|| c.files.clone()))
    })
}

fn store_cached_files(root: PathBuf, commit_id: String, files: Vec<ChangedFile>) {
    PERSISTENT_FILES_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(SelectedFilesCache {
            root,
            commit_id,
            files,
        });
    });
}

/// Independent bottom tool panel displaying repository branches, a virtualized multi-lane commit
/// graph (`Column::list`), filters, and selected commit changed files & metadata.
#[derive(Clone, StatefulWidget)]
pub struct GitLogPanel;

struct GitLogPanelState {
    updater: Option<StateUpdater<Self>>,
    branch_search_ctrl: TextEditingController,
    branch_search_focus: FocusNode,
    branch_query: String,
    commit_search_ctrl: TextEditingController,
    commit_search_focus: FocusNode,
    commit_query: String,
    use_regex: bool,
    case_sensitive: bool,
    branch_filter: BranchFilter,
    user_filter: Option<String>,
    date_filter: DateFilter,
    collapsed_branch_groups: HashSet<String>,
    collapsed_detail_dirs: HashSet<String>,
    selected_commit_id: Option<String>,
    scroll: ScrollController,
    reload_gen: u64,
    data_gen: u64,
    log_data: Option<Rc<GitLogData>>,
    loading_log: bool,
    log_request_gen: u64,
    requested_log_key: Rc<RefCell<Option<(PathBuf, BranchFilter, u64)>>>,
    filtered_cache: Rc<RefCell<Option<FilteredCache>>>,
    selected_files: Vec<ChangedFile>,
    files_request_gen: u64,
    requested_files_key: Rc<RefCell<Option<(PathBuf, String)>>>,
}

impl GitLogPanelState {
    fn schedule_log_load(
        updater: StateUpdater<Self>,
        root: PathBuf,
        branch_filter: BranchFilter,
        request_gen: u64,
    ) {
        let Some(venus) = Venus::current() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let bg_root = root.clone();
        let bg_filter = branch_filter.clone();
        std::thread::spawn(move || {
            let loaded = load_git_log(&bg_root, &bg_filter, DEFAULT_LOG_LIMIT).unwrap_or_default();
            let _ = tx.send(loaded);
        });
        let sleeper = venus.clone();
        venus.spawn(async move {
            loop {
                match rx.try_recv() {
                    Ok(loaded) => {
                        let data = Rc::new(loaded);
                        store_cached_log(root, branch_filter, Rc::clone(&data));
                        let _ = updater.try_set_state(move |state| {
                            if state.log_request_gen == request_gen {
                                state.log_data = Some(data);
                                state.data_gen = state.data_gen.wrapping_add(1);
                                state.loading_log = false;
                            }
                        });
                        aimer::events::window::request_animation_frame();
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let _ = sleeper
                            .sleep(aimer::time::Duration::from_millis(16))
                            .await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let _ = updater.try_set_state(move |state| {
                            if state.log_request_gen == request_gen {
                                state.loading_log = false;
                            }
                        });
                        break;
                    }
                }
            }
        });
    }

    fn schedule_files_load(
        updater: StateUpdater<Self>,
        root: PathBuf,
        commit_id: String,
        request_gen: u64,
    ) {
        let Some(venus) = Venus::current() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let bg_root = root.clone();
        let bg_commit = commit_id.clone();
        std::thread::spawn(move || {
            let files = commit_changed_files(&bg_root, &bg_commit).unwrap_or_default();
            let _ = tx.send(files);
        });
        let sleeper = venus.clone();
        venus.spawn(async move {
            loop {
                match rx.try_recv() {
                    Ok(files) => {
                        store_cached_files(root, commit_id, files.clone());
                        let _ = updater.try_set_state(move |state| {
                            if state.files_request_gen == request_gen {
                                state.selected_files = files;
                            }
                        });
                        aimer::events::window::request_animation_frame();
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let _ = sleeper
                            .sleep(aimer::time::Duration::from_millis(16))
                            .await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
        });
    }
}

impl State<GitLogPanel> for GitLogPanelState {
    fn create(_widget: GitLogPanel) -> Self {
        Self {
            updater: None,
            branch_search_ctrl: TextEditingController::new(),
            branch_search_focus: FocusNode::new(),
            branch_query: String::new(),
            commit_search_ctrl: TextEditingController::new(),
            commit_search_focus: FocusNode::new(),
            commit_query: String::new(),
            use_regex: false,
            case_sensitive: false,
            branch_filter: BranchFilter::All,
            user_filter: None,
            date_filter: DateFilter::Any,
            collapsed_branch_groups: HashSet::new(),
            collapsed_detail_dirs: HashSet::new(),
            selected_commit_id: None,
            scroll: ScrollController::new(),
            reload_gen: 1,
            data_gen: 0,
            log_data: None,
            loading_log: false,
            log_request_gen: 0,
            requested_log_key: Rc::default(),
            filtered_cache: Rc::default(),
            selected_files: Vec::new(),
            files_request_gen: 0,
            requested_files_key: Rc::default(),
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let root = ctx.select::<Workspace, PathBuf>(|space| space.root.clone());

        // 1. Trigger an asynchronous git log load whenever root, branch filter, or manual refresh
        // changes. If a persistent cached snapshot exists for `(root, branch_filter)`, display it
        // immediately on frame 1 while the background refresh runs.
        let desired_log_key = (root.clone(), this.branch_filter.clone(), this.reload_gen);
        let needs_log_fetch = this.requested_log_key.borrow().as_ref() != Some(&desired_log_key);
        let immediate_cached_log = if this.log_data.is_none() {
            cached_log_for(&root, &this.branch_filter)
        } else {
            None
        };
        if needs_log_fetch && let Some(updater) = this.updater.clone() {
            *this.requested_log_key.borrow_mut() = Some(desired_log_key);
            let next_gen = this.log_request_gen.wrapping_add(1);
            let cached_for_state = immediate_cached_log.clone();
            let show_loading = this.log_data.is_none() && cached_for_state.is_none();
            let req_root = root.clone();
            let req_filter = this.branch_filter.clone();
            updater.try_set_state(move |state| {
                state.log_request_gen = next_gen;
                if state.log_data.is_none()
                    && let Some(data) = cached_for_state
                {
                    state.log_data = Some(data);
                    state.data_gen = state.data_gen.wrapping_add(1);
                }
                state.loading_log = show_loading;
            });
            GitLogPanelState::schedule_log_load(updater, req_root, req_filter, next_gen);
        }

        let empty_log = Rc::new(GitLogData::default());
        let log_data: Rc<GitLogData> = this
            .log_data
            .clone()
            .or(immediate_cached_log)
            .unwrap_or(empty_log);
        let is_loading = (this.loading_log || needs_log_fetch) && log_data.commits.is_empty();

        // 2. Recompute filtered commits, graph layout, and formatted dates only when filter inputs
        // or loaded data change — never on scroll, hover, or commit selection.
        let filter_key = FilterKey {
            root: root.clone(),
            branch_filter: this.branch_filter.clone(),
            data_gen: this.data_gen,
            commit_query: this.commit_query.clone(),
            use_regex: this.use_regex,
            case_sensitive: this.case_sensitive,
            user_filter: this.user_filter.clone(),
            date_filter: this.date_filter,
        };
        let (items, now_secs): (Rc<Vec<CommitListItem>>, i64) = {
            let mut fcache = this.filtered_cache.borrow_mut();
            let stale = fcache
                .as_ref()
                .is_none_or(|c| c.key != filter_key);
            if stale {
                let now_secs = now_epoch_seconds();
                let filtered = filter_commits(
                    &log_data.commits,
                    &this.commit_query,
                    this.use_regex,
                    this.case_sensitive,
                    this.user_filter.as_deref(),
                    this.date_filter,
                    now_secs,
                );
                let graph_rows = compute_graph_layout(&filtered);
                let max_lanes = graph_rows
                    .iter()
                    .map(|r| r.lane_count)
                    .max()
                    .unwrap_or(1);
                let graph_width = CommitListItem::graph_width_for(max_lanes);
                let list_items: Vec<CommitListItem> = filtered
                    .into_iter()
                    .zip(graph_rows)
                    .map(|(commit, graph)| {
                        let formatted_date = format_commit_date(commit.time_seconds, now_secs);
                        CommitListItem {
                            commit,
                            graph,
                            formatted_date,
                            graph_width,
                        }
                    })
                    .collect();
                *fcache = Some(FilteredCache {
                    key: filter_key,
                    now_secs,
                    items: Rc::new(list_items),
                });
            }
            let cached = fcache
                .as_ref()
                .expect("filtered cache populated");
            (Rc::clone(&cached.items), cached.now_secs)
        };

        // Resolve selected commit (defaulting to the first visible commit).
        let selected_idx = this
            .selected_commit_id
            .as_deref()
            .and_then(|id| {
                items
                    .iter()
                    .position(|item| item.commit.id == id)
            })
            .or_else(|| (!items.is_empty()).then_some(0));
        let selected_commit = selected_idx.and_then(|i| items.get(i).map(|it| &it.commit));
        let selected_id = selected_commit.map(|c| c.id.clone());

        // 3. Load changed files for the selected commit asynchronously (using persistent cache on
        // hit so reopening or re-selecting is instant without blocking the UI thread).
        let selected_files: Vec<ChangedFile> = if let Some(commit) = selected_commit {
            let desired_files_key = (root.clone(), commit.id.clone());
            let needs_files_fetch =
                this.requested_files_key.borrow().as_ref() != Some(&desired_files_key);
            if needs_files_fetch {
                *this.requested_files_key.borrow_mut() = Some(desired_files_key);
                if let Some(cached) = cached_files_for(&root, &commit.id) {
                    if let Some(updater) = this.updater.clone() {
                        let cached_clone = cached.clone();
                        updater.try_set_state(move |state| {
                            state.files_request_gen = state.files_request_gen.wrapping_add(1);
                            state.selected_files = cached_clone;
                        });
                    }
                    cached
                } else {
                    if let Some(updater) = this.updater.clone() {
                        let next_gen = this.files_request_gen.wrapping_add(1);
                        updater.try_set_state(move |state| {
                            state.files_request_gen = next_gen;
                            state.selected_files.clear();
                        });
                        GitLogPanelState::schedule_files_load(
                            updater,
                            root.clone(),
                            commit.id.clone(),
                            next_gen,
                        );
                    }
                    Vec::new()
                }
            } else {
                this.selected_files.clone()
            }
        } else {
            Vec::new()
        };

        // ── Left Pane: Branches & Tags tree ──
        let left_pane = branches_pane(
            theme,
            &log_data.branches,
            &this.branch_filter,
            &this.branch_query,
            this.branch_search_ctrl.clone(),
            this.branch_search_focus.clone(),
            &this.collapsed_branch_groups,
            move |text| {
                this.set_state(move |state| state.branch_query = text);
            },
            Rc::new({
                let scroll = this.scroll.clone();
                move |filter| {
                    scroll.jump_to(Vec2d::ZERO);
                    this.set_state(move |state| {
                        state.branch_filter = filter;
                        state.selected_commit_id = None;
                    });
                }
            }),
            Rc::new(move |key| {
                this.set_state(move |state| {
                    if !state.collapsed_branch_groups.remove(&key) {
                        state.collapsed_branch_groups.insert(key);
                    }
                });
            }),
        );

        // ── Center Pane: Filter Bar + Virtualized Column::list() Commit Graph ──
        let regex_btn = filter_toggle_btn(".*", this.use_regex, theme, move || {
            this.set_state(|state| state.use_regex = !state.use_regex);
        });
        let case_btn = filter_toggle_btn("Cc", this.case_sensitive, theme, move || {
            this.set_state(|state| state.case_sensitive = !state.case_sensitive);
        });

        let branch_dropdown = {
            let branches = log_data.branches.clone();
            let active_label = this.branch_filter.label().to_owned();
            let active = this.branch_filter != BranchFilter::All;
            let scroll = this.scroll.clone();
            filter_dropdown_btn(&active_label, active, theme, move |pos| {
                let mut menu_items = vec![
                    ContextMenuItem::new("All Branches").on_select({
                        let scroll = scroll.clone();
                        move || {
                            scroll.jump_to(Vec2d::ZERO);
                            this.set_state(|state| {
                                state.branch_filter = BranchFilter::All;
                            });
                        }
                    }),
                    ContextMenuItem::new("HEAD (Current Branch)").on_select({
                        let scroll = scroll.clone();
                        move || {
                            scroll.jump_to(Vec2d::ZERO);
                            this.set_state(|state| {
                                state.branch_filter = BranchFilter::Head;
                            });
                        }
                    }),
                ];
                for b in branches.iter().take(20) {
                    let ref_name = b.ref_name.clone();
                    let label = b.name.clone();
                    let scroll = scroll.clone();
                    menu_items.push(ContextMenuItem::new(b.name.clone()).on_select(move || {
                        let ref_name = ref_name.clone();
                        let label = label.clone();
                        scroll.jump_to(Vec2d::ZERO);
                        this.set_state(move |state| {
                            state.branch_filter = BranchFilter::Ref { ref_name, label };
                        });
                    }));
                }
                let _ = ContextMenu::new()
                    .shape(ContextMenuShape::List)
                    .style(context_menu::style(theme))
                    .at(pos)
                    .items(menu_items)
                    .show();
            })
        };

        let user_dropdown = {
            let authors = log_data.authors.clone();
            let label = this
                .user_filter
                .as_deref()
                .unwrap_or("User")
                .to_owned();
            let active = this.user_filter.is_some();
            filter_dropdown_btn(&label, active, theme, move |pos| {
                let mut menu_items = vec![ContextMenuItem::new("All Users").on_select(move || {
                    this.set_state(|state| state.user_filter = None);
                })];
                for author in authors.iter().take(25) {
                    let a = author.clone();
                    menu_items.push(ContextMenuItem::new(author.clone()).on_select(move || {
                        let a = a.clone();
                        this.set_state(move |state| state.user_filter = Some(a));
                    }));
                }
                let _ = ContextMenu::new()
                    .shape(ContextMenuShape::List)
                    .style(context_menu::style(theme))
                    .at(pos)
                    .items(menu_items)
                    .show();
            })
        };

        let date_dropdown = {
            let label = if this.date_filter == DateFilter::Any {
                "Date"
            } else {
                this.date_filter.label()
            };
            let active = this.date_filter != DateFilter::Any;
            filter_dropdown_btn(label, active, theme, move |pos| {
                let menu_items: Vec<ContextMenuItem> = DateFilter::ALL
                    .into_iter()
                    .map(|preset| {
                        ContextMenuItem::new(preset.label()).on_select(move || {
                            this.set_state(move |state| state.date_filter = preset);
                        })
                    })
                    .collect();
                let _ = ContextMenu::new()
                    .shape(ContextMenuShape::List)
                    .style(context_menu::style(theme))
                    .at(pos)
                    .items(menu_items)
                    .show();
            })
        };

        let refresh_btn = Button::new()
            .no_decor()
            .on_press(move || {
                this.set_state(|state| state.reload_gen = state.reload_gen.wrapping_add(1));
            })
            .build(move |state| {
                let bg = if state.is_hovered {
                    theme.hover
                } else {
                    Color::Transparent
                };
                SizedBox::new().width(24).height(22).box_child(
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .height(Dimension::Percent(100.0))
                        .decoration(
                            BoxDecoration::new()
                                .background_color(bg)
                                .border_radius(BorderRadius::all(4)),
                        )
                        .child(Center::new().child(icon(Icons::REFRESH_CW, 13, theme.muted))),
                )
            });

        let search_scroll = this.scroll.clone();
        let center_toolbar = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(32)
            .box_child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
                    .color(theme.bar)
                    .padding(pad(0, 6, 0, 8))
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(3))
                            .children(list![
                                icon(Icons::SEARCH, 13, theme.muted),
                                Expanded::new().child(
                                    SizedBox::new().height(22).box_child(
                                        TextField::new()
                                            .controller(this.commit_search_ctrl.clone())
                                            .focus_node(this.commit_search_focus.clone())
                                            .hint("Text or hash")
                                            .hint_style(
                                                fonts::ui().font_size(12).color(theme.muted)
                                            )
                                            .text_style(fonts::ui().font_size(12).color(theme.text))
                                            .padding(LayoutSpacing::new().top(3))
                                            .decoration(Color::Transparent)
                                            .on_changed(move |text| {
                                                search_scroll.jump_to(Vec2d::ZERO);
                                                this.set_state(move |state| {
                                                    state.commit_query = text;
                                                });
                                            }),
                                    ),
                                ),
                                regex_btn,
                                case_btn,
                                branch_dropdown,
                                user_dropdown,
                                date_dropdown,
                                refresh_btn,
                            ]),
                    ),
            );

        let center_body: AnyWidget = if is_loading {
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .child(
                    Center::new().child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(8))
                            .children(list![
                                Spinner::new(16),
                                Text::new("Loading git log…")
                                    .text_style(fonts::ui().font_size(12).color(theme.muted)),
                            ]),
                    ),
                )
                .boxed()
        } else if items.is_empty() {
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .padding(pad(20, 16, 20, 16))
                .child(
                    Text::new("No matching commits")
                        .text_style(fonts::ui().font_size(12).color(theme.muted)),
                )
                .boxed()
        } else {
            let on_select: Rc<dyn Fn(String)> = Rc::new(move |id| {
                this.set_state(move |state| {
                    state.selected_commit_id = Some(id);
                    state.collapsed_detail_dirs.clear();
                });
            });
            let sel_id = selected_id.clone();
            Scrollable::new()
                .controller(this.scroll.clone())
                .axis(ScrollAxis::Vertical)
                .scroll_behavior(ScrollBehavior::no_bounce())
                .child(
                    Column::new()
                        .list(Rc::clone(&items))
                        .item_extent(COMMIT_ROW_HEIGHT)
                        .key(|item| Key::from(item.commit.id.clone()))
                        .builder(move |item| {
                            let is_selected = sel_id.as_deref() == Some(item.commit.id.as_str());
                            commit_list_row(item, is_selected, theme, Rc::clone(&on_select))
                        }),
                )
                .boxed()
        };

        let center_pane = Container::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .color(theme.editor)
            .child(Column::new().children(list![
                center_toolbar,
                rule::horizontal(theme.divider),
                Expanded::new().child(center_body),
            ]));

        // ── Right Pane: Selected Commit Files + Metadata ──
        let right_pane = details_pane(
            theme,
            store,
            selected_commit,
            &selected_files,
            now_secs,
            &this.collapsed_detail_dirs,
            Rc::new(move |key| {
                this.set_state(move |state| {
                    if !state.collapsed_detail_dirs.remove(&key) {
                        state.collapsed_detail_dirs.insert(key);
                    }
                });
            }),
            Rc::new(move || {
                this.set_state(|state| state.collapsed_detail_dirs.clear());
            }),
            Rc::new(move |keys| {
                this.set_state(move |state| {
                    state.collapsed_detail_dirs = keys.into_iter().collect();
                });
            }),
        );

        let resizable_left = Resizable::new()
            .width(BRANCHES_PANE_WIDTH as f32)
            .height(f32::MAX)
            .min_width(130.0)
            .max_width(420.0)
            .handle_thickness(8.0)
            .handle_outset(4.0)
            .direction(Direction::RIGHT)
            .child(left_pane);

        let resizable_right = Resizable::new()
            .width(DETAILS_PANE_WIDTH as f32)
            .height(f32::MAX)
            .min_width(180.0)
            .max_width(520.0)
            .handle_thickness(8.0)
            .handle_outset(4.0)
            .direction(Direction::LEFT)
            .child(right_pane);

        Column::new().children(list![
            rule::horizontal(theme.divider),
            Expanded::new().child(Row::new().children(list![
                resizable_left,
                rule::vertical(theme.divider),
                Expanded::new().child(center_pane),
                rule::vertical(theme.divider),
                resizable_right,
            ]),),
        ])
    }
}

fn filter_toggle_btn(
    label: &'static str,
    active: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if active {
                theme.marker.with_alpha(0.22)
            } else if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let fg = if active { theme.marker } else { theme.muted };
            SizedBox::new().width(24).height(22).box_child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(BorderRadius::all(4)),
                    )
                    .child(
                        Center::new().child(
                            Text::new(label).text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .color(fg)
                                    .font_weight(FontWeight::Bold),
                            ),
                        ),
                    ),
            )
        })
        .boxed()
}

fn filter_dropdown_btn(
    label: &str,
    active: bool,
    theme: CodeTheme,
    on_press: impl Fn(Vec2d) + 'static,
) -> AnyWidget {
    FilterDropdownButton {
        text: format!("{label} \u{25BE}"),
        active,
        theme,
        on_press: Rc::new(on_press),
    }
    .boxed()
}

#[derive(Clone, StatefulWidget)]
struct FilterDropdownButton {
    text: String,
    active: bool,
    theme: CodeTheme,
    on_press: Rc<dyn Fn(Vec2d)>,
}

struct FilterDropdownButtonState {
    text: String,
    active: bool,
    theme: CodeTheme,
    on_press: Rc<dyn Fn(Vec2d)>,
    hovered: bool,
}

impl State<FilterDropdownButton> for FilterDropdownButtonState {
    fn create(widget: FilterDropdownButton) -> Self {
        Self {
            text: widget.text,
            active: widget.active,
            theme: widget.theme,
            on_press: widget.on_press,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.text = new.text;
        self.active = new.active;
        self.theme = new.theme;
        self.on_press = new.on_press;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let theme = this.theme;
        let bg = if this.active {
            theme.marker.with_alpha(0.18)
        } else if this.hovered {
            theme.hover
        } else {
            Color::Transparent
        };
        let fg = if this.active {
            theme.marker
        } else {
            theme.text.with_alpha(0.82)
        };
        let on_press = Rc::clone(&this.on_press);
        let text = this.text.clone();
        MouseRegion::new()
            .on_hover_enter(move || this.set_state(|s| s.hovered = true))
            .on_hover_exit(move || this.set_state(|s| s.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            on_press(pointer.pos);
                        }
                    })
                    .child(
                        SizedBox::new().height(22).box_child(
                            Container::new()
                                .height(Dimension::Percent(100.0))
                                .padding(pad(0, 6, 0, 6))
                                .decoration(
                                    BoxDecoration::new()
                                        .background_color(bg)
                                        .border_radius(BorderRadius::all(4)),
                                )
                                .child(
                                    Center::new().child(
                                        Text::new(text).text_style(
                                            fonts::ui()
                                                .font_size(11)
                                                .color(fg)
                                                .text_overflow(TextOverflow::Ellipsis),
                                        ),
                                    ),
                                ),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::AimerApp;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::style::AnimatedTheme;
    use aimer::time::{Duration, Instant};
    use refractor_git::log::{LogCommit, RefBadge, RefKind};

    fn synthetic_items(count: usize) -> Rc<Vec<CommitListItem>> {
        let commits: Vec<LogCommit> = (0..count)
            .map(|i| {
                let id = format!("{i:040x}");
                let parents = if i + 1 < count {
                    if i % 15 == 0 && i + 2 < count {
                        vec![format!("{:040x}", i + 1), format!("{:040x}", i + 2)]
                    } else {
                        vec![format!("{:040x}", i + 1)]
                    }
                } else {
                    Vec::new()
                };
                let refs = if i == 0 {
                    vec![RefBadge {
                        label: "main".into(),
                        kind: RefKind::LocalBranch,
                        is_head: true,
                    }]
                } else if i % 20 == 0 {
                    vec![RefBadge {
                        label: format!("origin/feat-{i}"),
                        kind: RefKind::RemoteBranch {
                            remote: "origin".into(),
                        },
                        is_head: false,
                    }]
                } else {
                    Vec::new()
                };
                LogCommit {
                    short_id: id[..8].to_owned(),
                    id,
                    parents,
                    subject: format!("Commit #{i}: optimize git log scrolling performance"),
                    body: String::new(),
                    author_name: "Developer Name".into(),
                    author_email: "dev@example.com".into(),
                    time_seconds: 1_700_000_000 - (i as i64) * 3600,
                    refs,
                    is_head: i == 0,
                }
            })
            .collect();
        let graph = compute_graph_layout(&commits);
        let max_lanes = graph
            .iter()
            .map(|r| r.lane_count)
            .max()
            .unwrap_or(1);
        let graph_width = CommitListItem::graph_width_for(max_lanes);
        Rc::new(
            commits
                .into_iter()
                .zip(graph)
                .map(|(commit, graph)| CommitListItem {
                    formatted_date: format_commit_date(commit.time_seconds, 1_700_000_100),
                    commit,
                    graph,
                    graph_width,
                })
                .collect(),
        )
    }

    #[test]
    fn bench_git_log_list_scroll_frames() {
        let items = synthetic_items(400);
        let scroll = ScrollController::new();
        let theme = CodeTheme::dark();
        let on_select: Rc<dyn Fn(String)> = Rc::new(|_| {});

        let widget = AnimatedTheme::new()
            .data(theme)
            .duration(Duration::ZERO)
            .child(
                Scrollable::new()
                    .controller(scroll.clone())
                    .axis(ScrollAxis::Vertical)
                    .scroll_behavior(ScrollBehavior::no_bounce())
                    .child(
                        Column::new()
                            .list(Rc::clone(&items))
                            .item_extent(COMMIT_ROW_HEIGHT)
                            .key(|item| Key::from(item.commit.id.clone()))
                            .builder(move |item| {
                                commit_list_row(item, false, theme, Rc::clone(&on_select))
                            }),
                    ),
            );

        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(720, 280),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);

        let start = Instant::now();
        let steps = 30;
        for step in 1..=steps {
            scroll.jump_to(Vec2d {
                x: 0.0,
                y: step as f32 * 52.0,
            });
            app.pump_frames(1);
        }
        let elapsed = start.elapsed();
        let stats = aimer::quiver::frame_stats::frame_breakdown();
        eprintln!(
            "[BASELINE] 30 scroll steps over 400 commits: total={:.2}ms ({:.2}ms/frame) | frame_stats build_avg={:.2}ms (n={}) encode_avg={:.2}ms",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1000.0 / steps as f64,
            stats.build.average().as_secs_f64() * 1000.0,
            stats.build.samples,
            stats.encode.average().as_secs_f64() * 1000.0,
        );
    }

    #[test]
    fn persistent_caches_retain_log_and_files_by_root_and_key() {
        let root_a = PathBuf::from("/tmp/repo-a");
        let root_b = PathBuf::from("/tmp/repo-b");
        let data = Rc::new(GitLogData {
            head_oid: Some("abc".into()),
            head_branch: Some("main".into()),
            branches: Vec::new(),
            commits: Vec::new(),
            authors: vec!["Alice".into()],
        });

        store_cached_log(root_a.clone(), BranchFilter::All, Rc::clone(&data));
        let hit =
            cached_log_for(&root_a, &BranchFilter::All).expect("cache hit for same root/filter");
        assert!(Rc::ptr_eq(&hit, &data));
        assert!(cached_log_for(&root_a, &BranchFilter::Head).is_none());
        assert!(cached_log_for(&root_b, &BranchFilter::All).is_none());

        store_cached_files(root_a.clone(), "deadbeef".into(), Vec::new());
        assert!(cached_files_for(&root_a, "deadbeef").is_some());
        assert!(cached_files_for(&root_a, "cafebabe").is_none());
        assert!(cached_files_for(&root_b, "deadbeef").is_none());
    }
}
