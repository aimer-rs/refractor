//! Independent resizable Git Log bottom panel (`CmdOrCtrl+Shift+G`), modeled after JetBrains's
//! 3-pane Git Log tool window: Branches tree | Virtualized Multi-lane Commit Graph & Log | Commit Details.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use aimer::events::pointer::PointerButton;
use aimer::input::button::Button;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::TextField;
use aimer::input::TextEditingController;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{
    BorderRadius, BoxDecoration, FontWeight, LayoutSpacing, TextOverflow, Theme,
};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, ContextMenu,
    ContextMenuItem, ContextMenuShape, Dimension, Direction, Expanded, FocusNode, Icons, Key,
    ProviderContext, ProviderHandle, Resizable, Row, ScrollAxis, ScrollBehavior, ScrollController,
    Scrollable, SizedBox, State, StateView, StatefulWidget, Text, Vec2d, Widget, list,
};

use super::context_menu;
use super::git_log_branches::{BRANCHES_PANE_WIDTH, branches_pane};
use super::git_log_details::{DETAILS_PANE_WIDTH, details_pane};
use super::git_log_graph::{COMMIT_ROW_HEIGHT, CommitListItem, commit_list_row};
use crate::model::workspace::Workspace;
use crate::services::git::diff::commit_changed_files;
use crate::services::git::log::{
    BranchFilter, DEFAULT_LOG_LIMIT, DateFilter, GitLogData, filter_commits, format_commit_date,
    load_git_log, now_epoch_seconds,
};
use crate::services::git::log_graph::compute_graph_layout;
use crate::services::git::operations::ChangedFile;
use crate::ui::components::icon::icon;
use crate::ui::components::pad::pad;
use crate::ui::components::rule;
use crate::ui::fonts;
use crate::ui::theme::CodeTheme;

/// Default height and resize bounds for the independent Git Log bottom panel.
pub const PANEL_HEIGHT: f32 = 280.0;
pub const PANEL_MIN: f32 = 160.0;
pub const PANEL_MAX: f32 = 640.0;

struct LogCache {
    root: PathBuf,
    branch_filter: BranchFilter,
    reload_gen: u64,
    data: Rc<GitLogData>,
}

#[derive(Clone, PartialEq, Eq)]
struct FilterKey {
    root: PathBuf,
    branch_filter: BranchFilter,
    reload_gen: u64,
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

struct SelectedFilesCache {
    commit_id: String,
    files: Vec<ChangedFile>,
}

/// Independent bottom tool panel displaying repository branches, a virtualized multi-lane commit
/// graph (`Column::list`), filters, and selected commit changed files & metadata.
#[derive(Clone, StatefulWidget)]
pub struct GitLogPanel;

struct GitLogPanelState {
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
    log_cache: Rc<RefCell<Option<LogCache>>>,
    filtered_cache: Rc<RefCell<Option<FilteredCache>>>,
    files_cache: Rc<RefCell<Option<SelectedFilesCache>>>,
}

impl State<GitLogPanel> for GitLogPanelState {
    fn create(_widget: GitLogPanel) -> Self {
        Self {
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
            log_cache: Rc::default(),
            filtered_cache: Rc::default(),
            files_cache: Rc::default(),
        }
    }

    fn on_mount(&mut self, _updater: aimer::StateUpdater<Self>) {}

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let root = ctx.select::<Workspace, PathBuf>(|space| space.root.clone());

        // 1. Reload git log only when root, branch filter, or manual refresh changes (Rc-shared).
        let log_data: Rc<GitLogData> = {
            let mut cache = this.log_cache.borrow_mut();
            let stale = match cache.as_ref() {
                Some(c) => {
                    c.root != root
                        || c.branch_filter != this.branch_filter
                        || c.reload_gen != this.reload_gen
                }
                None => true,
            };
            if stale {
                let loaded = Rc::new(
                    load_git_log(&root, &this.branch_filter, DEFAULT_LOG_LIMIT).unwrap_or_default(),
                );
                *cache = Some(LogCache {
                    root: root.clone(),
                    branch_filter: this.branch_filter.clone(),
                    reload_gen: this.reload_gen,
                    data: loaded,
                });
            }
            Rc::clone(&cache.as_ref().expect("log cache populated").data)
        };

        // 2. Recompute filtered commits, graph layout, and formatted dates only when filter inputs
        // change — never on scroll, hover, or commit selection.
        let filter_key = FilterKey {
            root: root.clone(),
            branch_filter: this.branch_filter.clone(),
            reload_gen: this.reload_gen,
            commit_query: this.commit_query.clone(),
            use_regex: this.use_regex,
            case_sensitive: this.case_sensitive,
            user_filter: this.user_filter.clone(),
            date_filter: this.date_filter,
        };
        let (items, now_secs): (Rc<Vec<CommitListItem>>, i64) = {
            let mut fcache = this.filtered_cache.borrow_mut();
            let stale = fcache.as_ref().is_none_or(|c| c.key != filter_key);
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
                let max_lanes = graph_rows.iter().map(|r| r.lane_count).max().unwrap_or(1);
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
            let cached = fcache.as_ref().expect("filtered cache populated");
            (Rc::clone(&cached.items), cached.now_secs)
        };

        // Resolve selected commit (defaulting to the first visible commit).
        let selected_idx = this
            .selected_commit_id
            .as_deref()
            .and_then(|id| items.iter().position(|item| item.commit.id == id))
            .or_else(|| (!items.is_empty()).then_some(0));
        let selected_commit = selected_idx.and_then(|i| items.get(i).map(|it| &it.commit));
        let selected_id = selected_commit.map(|c| c.id.clone());

        // 3. Load changed files for the selected commit (cached by commit id).
        let selected_files: Vec<ChangedFile> = if let Some(commit) = selected_commit {
            let mut fcache = this.files_cache.borrow_mut();
            let stale = fcache.as_ref().is_none_or(|c| c.commit_id != commit.id);
            if stale {
                let files = commit_changed_files(&root, &commit.id).unwrap_or_default();
                *fcache = Some(SelectedFilesCache {
                    commit_id: commit.id.clone(),
                    files,
                });
            }
            fcache
                .as_ref()
                .map(|c| c.files.clone())
                .unwrap_or_default()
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
            let label = this.user_filter.as_deref().unwrap_or("User").to_owned();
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
                                            .hint_style(fonts::ui().font_size(12).color(theme.muted))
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

        let center_body: AnyWidget = if items.is_empty() {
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
            Expanded::new().child(
                Row::new().children(list![
                    resizable_left,
                    rule::vertical(theme.divider),
                    Expanded::new().child(center_pane),
                    rule::vertical(theme.divider),
                    resizable_right,
                ]),
            ),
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
                    .child(Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(fg)
                                .font_weight(FontWeight::Bold),
                        ),
                    )),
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
                                .child(Center::new().child(
                                    Text::new(text).text_style(
                                        fonts::ui()
                                            .font_size(11)
                                            .color(fg)
                                            .text_overflow(TextOverflow::Ellipsis),
                                    ),
                                )),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::git::log::{LogCommit, RefBadge, RefKind};
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::style::AnimatedTheme;
    use aimer::time::{Duration, Instant};
    use aimer::{AimerApp, HeadlessOptions};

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
        let max_lanes = graph.iter().map(|r| r.lane_count).max().unwrap_or(1);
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
        let stats = aimer::frame_stats::frame_breakdown();
        eprintln!(
            "[BASELINE] 30 scroll steps over 400 commits: total={:.2}ms ({:.2}ms/frame) | frame_stats build_avg={:.2}ms (n={}) encode_avg={:.2}ms",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1000.0 / steps as f64,
            stats.build.average().as_secs_f64() * 1000.0,
            stats.build.samples,
            stats.encode.average().as_secs_f64() * 1000.0,
        );
    }
}
