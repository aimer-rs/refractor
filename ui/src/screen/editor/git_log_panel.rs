//! Independent resizable Git Log bottom panel (`CmdOrCtrl+Shift+G`), modeled after JetBrains's
//! 3-pane Git Log tool window: Branches tree | Virtualized Multi-lane Commit Graph & Log | Commit Details.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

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
use super::git_log_feed::{LogFeed, LogSource, LogView};
use super::git_log_graph::{COMMIT_ROW_HEIGHT, CommitListItem, commit_list_row};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::components::spinner::Spinner;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_git::diff::commit_changed_files;
use refractor_git::log::{BranchFilter, DateFilter, LogFilter};
use refractor_git::log_walk::LogWalk;
use refractor_git::operations::ChangedFile;
use refractor_workspace::workspace::Workspace;

/// Default height and resize bounds for the independent Git Log bottom panel.
pub const PANEL_HEIGHT: f32 = 280.0;
pub const PANEL_MIN: f32 = 160.0;
pub const PANEL_MAX: f32 = 640.0;

#[derive(Clone)]
struct SelectedFilesCache {
    root: PathBuf,
    commit_id: String,
    files: Vec<ChangedFile>,
}

thread_local! {
    /// Persists the most recently loaded changed-file list across close/reopen.
    static PERSISTENT_FILES_CACHE: RefCell<Option<SelectedFilesCache>> = const { RefCell::new(None) };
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
    feed: Rc<RefCell<LogFeed>>,
    selected_files: Vec<ChangedFile>,
    files_request_gen: u64,
    requested_files_key: Rc<RefCell<Option<(PathBuf, String)>>>,
}

impl GitLogPanelState {
    /// Takes in what `walk` reads until all that was asked for is there. It holds on to neither the feed nor the walk, so
    /// closing the panel ends both.
    fn listen(
        venus: Rc<Venus>,
        updater: StateUpdater<Self>,
        feed: Weak<RefCell<LogFeed>>,
        walk: Rc<LogWalk>,
    ) {
        let walk = Rc::downgrade(&walk);
        let sleeper = venus.clone();
        venus.spawn(async move {
            loop {
                {
                    let (Some(feed), Some(walk)) = (feed.upgrade(), walk.upgrade()) else {
                        return;
                    };
                    let mut feed = feed.borrow_mut();
                    let mut changed = false;
                    while let Some(event) = walk.try_next() {
                        feed.apply(event);
                        changed = true;
                    }
                    if changed {
                        // The list may have been scrolled to its end while the page was on its way.
                        let _ = feed.load_more();
                        let _ = updater.try_set_state(|_| {});
                        aimer::events::window::request_animation_frame();
                    }
                    if !walk.is_waiting() {
                        return;
                    }
                }
                let _ = sleeper
                    .sleep(aimer::time::Duration::from_millis(16))
                    .await;
            }
        });
    }

    /// The filter the toolbar is set to. The switches of an empty query change nothing, so they are left out of it.
    fn filter(&self) -> LogFilter {
        let query = self.commit_query.trim();
        LogFilter {
            use_regex: self.use_regex && !query.is_empty(),
            case_sensitive: self.case_sensitive && !query.is_empty(),
            query: query.to_owned(),
            user: self.user_filter.clone(),
            date: self.date_filter,
        }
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
        let scroll = ScrollController::new();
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
            feed: Rc::new(RefCell::new(LogFeed::new(scroll.clone()))),
            scroll,
            reload_gen: 1,
            selected_files: Vec::new(),
            files_request_gen: 0,
            requested_files_key: Rc::default(),
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        // Weak, because the feed holds the controller this is given to.
        let feed = Rc::downgrade(&self.feed);
        let on_scroll_updater = updater.clone();
        self.scroll.on_scroll(move |_: Vec2d| {
            // Without a `Venus` nobody would take the page in.
            let Some((venus, shared)) = Venus::current().zip(feed.upgrade()) else {
                return;
            };
            let walk = shared.borrow_mut().load_more();
            if let Some(walk) = walk {
                Self::listen(venus, on_scroll_updater.clone(), feed.clone(), walk);
            }
        });
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let root = ctx.select::<Workspace, PathBuf>(|space| space.root.clone());

        // 1. Ask for the history the toolbar is set to: a no-op unless something in it changed. The rows are filtered, laid
        // out and dated as they come, so a rebuild costs the rows on screen and not the history.
        if let Some((venus, updater)) = Venus::current().zip(this.updater.clone()) {
            let source = LogSource {
                root: root.clone(),
                branch_filter: this.branch_filter.clone(),
                reload: this.reload_gen,
            };
            let walk = this.feed.borrow_mut().show(source, this.filter());
            if let Some(walk) = walk {
                GitLogPanelState::listen(venus, updater, Rc::downgrade(&this.feed), walk);
            }
        }
        let mut feed = this.feed.borrow_mut();
        let LogView {
            refs,
            authors,
            items,
            max_lanes,
            now_secs,
        } = feed.view().clone();

        // 2. Resolve the selected commit (defaulting to the first visible commit).
        let selected_idx = this
            .selected_commit_id
            .as_deref()
            .and_then(|id| feed.index_of(id))
            .or_else(|| (!items.is_empty()).then_some(0));
        let is_loading = feed.is_waiting() && items.is_empty();
        let is_searching = feed.is_searching();
        let scanned = feed.scanned();
        let error = feed.error().map(str::to_owned);
        drop(feed);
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
            &refs.branches,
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
        // A search starts at its newest commit.
        let scroll = this.scroll.clone();
        let regex_btn = filter_toggle_btn(".*", this.use_regex, theme, move || {
            scroll.jump_to(Vec2d::ZERO);
            this.set_state(|state| state.use_regex = !state.use_regex);
        });
        let scroll = this.scroll.clone();
        let case_btn = filter_toggle_btn("Cc", this.case_sensitive, theme, move || {
            scroll.jump_to(Vec2d::ZERO);
            this.set_state(|state| state.case_sensitive = !state.case_sensitive);
        });

        let branch_dropdown = {
            let refs = Rc::clone(&refs);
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
                for b in refs.branches.iter().take(20) {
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
            let authors = Rc::clone(&authors);
            let scroll = this.scroll.clone();
            let label = this
                .user_filter
                .as_deref()
                .unwrap_or("User")
                .to_owned();
            let active = this.user_filter.is_some();
            filter_dropdown_btn(&label, active, theme, move |pos| {
                let all_scroll = scroll.clone();
                let mut menu_items = vec![ContextMenuItem::new("All Users").on_select(move || {
                    all_scroll.jump_to(Vec2d::ZERO);
                    this.set_state(|state| state.user_filter = None);
                })];
                for author in authors.iter().take(25) {
                    let a = author.clone();
                    let scroll = scroll.clone();
                    menu_items.push(ContextMenuItem::new(author.clone()).on_select(move || {
                        let a = a.clone();
                        scroll.jump_to(Vec2d::ZERO);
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
            let scroll = this.scroll.clone();
            filter_dropdown_btn(label, active, theme, move |pos| {
                let menu_items: Vec<ContextMenuItem> = DateFilter::ALL
                    .into_iter()
                    .map(|preset| {
                        let scroll = scroll.clone();
                        ContextMenuItem::new(preset.label()).on_select(move || {
                            scroll.jump_to(Vec2d::ZERO);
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
                        .child(Center::new().child(if is_searching {
                            Spinner::new(14).boxed()
                        } else {
                            icon(Icons::REFRESH_CW, 13, theme.muted).boxed()
                        })),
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
                                Text::new(if is_searching {
                                    format!("Searching… {scanned} commits")
                                } else {
                                    "Loading git log…".to_owned()
                                })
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
                    Text::new(if error.is_some() {
                        "No commits to show"
                    } else {
                        "No matching commits"
                    })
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
            let graph_width = CommitListItem::graph_width_for(max_lanes);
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
                            commit_list_row(item, graph_width, is_selected, theme, Rc::clone(&on_select))
                        }),
                )
                .boxed()
        };

        let mut center_rows: Vec<AnyWidget> = vec![
            center_toolbar.boxed(),
            rule::horizontal(theme.divider).boxed(),
            Expanded::new().child(center_body).boxed(),
        ];
        // The list may hold a part of the history, which must not pass for the whole of it.
        if let Some(error) = error {
            center_rows.push(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .color(theme.bar)
                    .padding(pad(4, 8, 4, 8))
                    .child(
                        Text::new(format!("The history could not be read: {error}"))
                            .text_style(fonts::ui().font_size(11).color(theme.caution)),
                    )
                    .boxed(),
            );
        }
        let center_pane = Container::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .color(theme.editor)
            .child(Column::new().children(center_rows));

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
    use refractor_git::log::{LogCommit, RefBadge, RefKind, format_commit_date};
    use refractor_git::log_graph::compute_graph_layout;

    fn synthetic_items(count: usize) -> (Rc<Vec<Rc<CommitListItem>>>, f32) {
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
        let items = commits
            .into_iter()
            .zip(graph)
            .map(|(commit, graph)| {
                Rc::new(CommitListItem {
                    formatted_date: format_commit_date(commit.time_seconds, 1_700_000_100),
                    commit,
                    graph,
                })
            })
            .collect();
        (Rc::new(items), graph_width)
    }

    #[test]
    fn bench_git_log_list_scroll_frames() {
        // One page, and a long history scrolled to its end: a frame should cost the same.
        for count in [400, 50_000] {
            scroll_frames(count);
        }
    }

    fn scroll_frames(count: usize) {
        let (items, graph_width) = synthetic_items(count);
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
                                commit_list_row(
                                    item,
                                    graph_width,
                                    false,
                                    theme,
                                    Rc::clone(&on_select),
                                )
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
            "[BASELINE] 30 scroll steps over {count} commits: total={:.2}ms ({:.2}ms/frame) | frame_stats build_avg={:.2}ms (n={}) encode_avg={:.2}ms",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1000.0 / steps as f64,
            stats.build.average().as_secs_f64() * 1000.0,
            stats.build.samples,
            stats.encode.average().as_secs_f64() * 1000.0,
        );
    }

    #[test]
    fn persistent_cache_retains_files_by_root_and_key() {
        let root_a = PathBuf::from("/tmp/repo-a");
        let root_b = PathBuf::from("/tmp/repo-b");
        store_cached_files(root_a.clone(), "deadbeef".into(), Vec::new());
        assert!(cached_files_for(&root_a, "deadbeef").is_some());
        assert!(cached_files_for(&root_a, "cafebabe").is_none());
        assert!(cached_files_for(&root_b, "deadbeef").is_none());
    }
}
