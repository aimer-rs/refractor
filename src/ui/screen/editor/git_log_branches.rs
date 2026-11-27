//! Left branches & tags sidebar pane for [`super::git_log_panel::GitLogPanel`], virtualized with
//! `Column::new().list(...).item_extent(ROW_HEIGHT)`.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::input::TextEditingController;
use aimer::style::{BorderRadius, BoxDecoration, FontWeight, LayoutSpacing, TextOverflow};
use aimer::{
    AnyWidget, BoxAlignment, Color, Column, Container, Dimension, Expanded, FocusNode, Icons, Key, Row, ScrollBehavior, Scrollable, SizedBox, Text, Widget, list,
};

use crate::services::git::log::{BranchEntry, BranchFilter, RefKind};
use crate::ui::components::icon::{icon, material};
use crate::ui::components::pad::pad;
use crate::ui::components::rule;
use crate::ui::file_icons::folder_icon;
use crate::ui::fonts;
use crate::ui::theme::CodeTheme;

/// Width of the left branches pane in logical pixels.
pub const BRANCHES_PANE_WIDTH: u32 = 186;
const ROW_HEIGHT: f32 = 24.0;

#[derive(Clone)]
enum BranchRowKind {
    Group {
        key: String,
        label: String,
        depth: usize,
        expanded: bool,
        show_folder_icon: bool,
    },
    Item {
        label: String,
        depth: usize,
        active: bool,
        filter: BranchFilter,
        icon_kind: BranchIconKind,
        behind: usize,
        ahead: usize,
    },
}

#[derive(Clone, Copy)]
enum BranchIconKind {
    All,
    Head,
    LocalHead,
    Local,
    Remote,
    Tag,
}

#[derive(Clone)]
struct BranchListRow {
    key: String,
    kind: BranchRowKind,
}

/// Builds the virtualized left branches/tags tree pane.
#[allow(clippy::too_many_arguments)]
pub fn branches_pane(
    theme: CodeTheme,
    branches: &[BranchEntry],
    active_filter: &BranchFilter,
    query: &str,
    search_controller: TextEditingController,
    search_focus: FocusNode,
    collapsed_groups: &HashSet<String>,
    on_search_change: impl Fn(String) + 'static,
    on_select: Rc<dyn Fn(BranchFilter)>,
    on_toggle_group: Rc<dyn Fn(String)>,
) -> AnyWidget {
    let needle = query.trim().to_lowercase();
    let matches_query = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);

    let search_bar = SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(32)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .color(theme.bar)
                .padding(pad(0, 8, 0, 8))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(6))
                        .children(list![
                            icon(Icons::SEARCH, 13, theme.muted),
                            Expanded::new().child(
                                SizedBox::new().height(22).box_child(
                                    TextField::new()
                                        .controller(search_controller)
                                        .focus_node(search_focus)
                                        .hint("Branch or tag")
                                        .hint_style(fonts::ui().font_size(12).color(theme.muted))
                                        .text_style(fonts::ui().font_size(12).color(theme.text))
                                        .padding(LayoutSpacing::new().top(3))
                                        .decoration(Color::Transparent)
                                        .on_changed(on_search_change),
                                ),
                            ),
                        ]),
                ),
        );

    let mut rows: Vec<BranchListRow> = Vec::new();

    // 1. All branches / HEAD (Current Branch)
    rows.push(BranchListRow {
        key: "builtin:all".to_owned(),
        kind: BranchRowKind::Item {
            label: "All Branches".to_owned(),
            depth: 0,
            active: *active_filter == BranchFilter::All,
            filter: BranchFilter::All,
            icon_kind: BranchIconKind::All,
            behind: 0,
            ahead: 0,
        },
    });
    rows.push(BranchListRow {
        key: "builtin:head".to_owned(),
        kind: BranchRowKind::Item {
            label: "HEAD (Current Branch)".to_owned(),
            depth: 0,
            active: *active_filter == BranchFilter::Head,
            filter: BranchFilter::Head,
            icon_kind: BranchIconKind::Head,
            behind: 0,
            ahead: 0,
        },
    });

    // 2. Local branches
    let locals: Vec<&BranchEntry> = branches
        .iter()
        .filter(|b| matches!(b.kind, RefKind::LocalBranch) && matches_query(&b.name))
        .collect();
    if !locals.is_empty() {
        let group_key = "group:local".to_owned();
        let expanded = !collapsed_groups.contains(&group_key);
        rows.push(BranchListRow {
            key: group_key.clone(),
            kind: BranchRowKind::Group {
                key: group_key,
                label: "Local".to_owned(),
                depth: 0,
                expanded,
                show_folder_icon: false,
            },
        });
        if expanded {
            for b in locals {
                let active = matches!(
                    active_filter,
                    BranchFilter::Ref { ref_name, .. } if ref_name == &b.ref_name
                );
                rows.push(BranchListRow {
                    key: format!("ref:{}", b.ref_name),
                    kind: BranchRowKind::Item {
                        label: b.name.clone(),
                        depth: 1,
                        active,
                        filter: BranchFilter::Ref {
                            ref_name: b.ref_name.clone(),
                            label: b.name.clone(),
                        },
                        icon_kind: if b.is_head {
                            BranchIconKind::LocalHead
                        } else {
                            BranchIconKind::Local
                        },
                        behind: b.behind,
                        ahead: b.ahead,
                    },
                });
            }
        }
    }

    // 3. Remote branches grouped by remote -> nested slash folders
    let remotes: Vec<&BranchEntry> = branches
        .iter()
        .filter(|b| matches!(b.kind, RefKind::RemoteBranch { .. }) && matches_query(&b.name))
        .collect();
    if !remotes.is_empty() {
        let group_key = "group:remote".to_owned();
        let expanded = !collapsed_groups.contains(&group_key);
        rows.push(BranchListRow {
            key: group_key.clone(),
            kind: BranchRowKind::Group {
                key: group_key,
                label: "Remote".to_owned(),
                depth: 0,
                expanded,
                show_folder_icon: false,
            },
        });
        if expanded {
            let tree = build_remote_tree(&remotes);
            emit_remote_tree(&tree, 1, "remote", active_filter, collapsed_groups, &mut rows);
        }
    }

    // 4. Tags
    let tags: Vec<&BranchEntry> = branches
        .iter()
        .filter(|b| matches!(b.kind, RefKind::Tag) && matches_query(&b.name))
        .collect();
    if !tags.is_empty() {
        let group_key = "group:tags".to_owned();
        let expanded = !collapsed_groups.contains(&group_key);
        rows.push(BranchListRow {
            key: group_key.clone(),
            kind: BranchRowKind::Group {
                key: group_key,
                label: "Tags".to_owned(),
                depth: 0,
                expanded,
                show_folder_icon: false,
            },
        });
        if expanded {
            for t in tags {
                let active = matches!(
                    active_filter,
                    BranchFilter::Ref { ref_name, .. } if ref_name == &t.ref_name
                );
                rows.push(BranchListRow {
                    key: format!("ref:{}", t.ref_name),
                    kind: BranchRowKind::Item {
                        label: t.name.clone(),
                        depth: 1,
                        active,
                        filter: BranchFilter::Ref {
                            ref_name: t.ref_name.clone(),
                            label: t.name.clone(),
                        },
                        icon_kind: BranchIconKind::Tag,
                        behind: 0,
                        ahead: 0,
                    },
                });
            }
        }
    }

    let list_view = Column::new()
        .list(Rc::new(rows))
        .item_extent(ROW_HEIGHT)
        .key(|row| Key::from(row.key.clone()))
        .builder(move |row| match &row.kind {
            BranchRowKind::Group {
                key,
                label,
                depth,
                expanded,
                show_folder_icon,
            } => {
                let on_toggle = Rc::clone(&on_toggle_group);
                let toggle_key = key.clone();
                group_header_row(theme, label, *depth, *expanded, *show_folder_icon, move || {
                    on_toggle(toggle_key.clone())
                })
            }
            BranchRowKind::Item {
                label,
                depth,
                active,
                filter,
                icon_kind,
                behind,
                ahead,
            } => {
                let on_select = Rc::clone(&on_select);
                let filter = filter.clone();
                let leading = match icon_kind {
                    BranchIconKind::All => (Icons::GIT_BRANCH, theme.muted),
                    BranchIconKind::Head => (Icons::GIT_COMMIT_HORIZONTAL, theme.accent),
                    BranchIconKind::LocalHead => (Icons::GIT_BRANCH, theme.marker),
                    BranchIconKind::Local => (Icons::GIT_BRANCH, theme.muted),
                    BranchIconKind::Remote => (Icons::GIT_BRANCH, theme.muted),
                    BranchIconKind::Tag => (Icons::TAG, theme.caution),
                };
                branch_action_row(
                    theme,
                    label,
                    *depth,
                    *active,
                    leading,
                    (*behind, *ahead),
                    move || on_select(filter.clone()),
                )
            }
        });

    Container::new()
        .width(Dimension::Percent(100.0))
        .height(Dimension::Percent(100.0))
        .color(theme.sidebar)
        .child(Column::new().children(list![
            search_bar,
            rule::horizontal(theme.divider),
            Expanded::new().child(
                Scrollable::new()
                    .scroll_behavior(ScrollBehavior::no_bounce())
                    .vertical_scroll_bar(None)
                    .child(list_view),
            ),
        ]))
        .boxed()
}

#[derive(Default)]
struct RemoteFolder {
    dirs: BTreeMap<String, RemoteFolder>,
    leaves: Vec<(String, BranchEntry)>,
}

impl RemoteFolder {
    fn insert(&mut self, parts: &[&str], entry: BranchEntry) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        if rest.is_empty() {
            self.leaves.push(((*first).to_owned(), entry));
        } else {
            self.dirs
                .entry((*first).to_owned())
                .or_default()
                .insert(rest, entry);
        }
    }
}

fn build_remote_tree(entries: &[&BranchEntry]) -> RemoteFolder {
    let mut root = RemoteFolder::default();
    for entry in entries {
        let parts: Vec<&str> = entry.name.split('/').collect();
        root.insert(&parts, (*entry).clone());
    }
    root
}

fn emit_remote_tree(
    node: &RemoteFolder,
    depth: usize,
    prefix: &str,
    active_filter: &BranchFilter,
    collapsed_groups: &HashSet<String>,
    out: &mut Vec<BranchListRow>,
) {
    for (name, child) in &node.dirs {
        let key = format!("{prefix}/{name}");
        let expanded = !collapsed_groups.contains(&key);
        out.push(BranchListRow {
            key: key.clone(),
            kind: BranchRowKind::Group {
                key: key.clone(),
                label: name.clone(),
                depth,
                expanded,
                show_folder_icon: true,
            },
        });
        if expanded {
            emit_remote_tree(child, depth + 1, &key, active_filter, collapsed_groups, out);
        }
    }
    for (leaf_name, entry) in &node.leaves {
        let active = matches!(
            active_filter,
            BranchFilter::Ref { ref_name, .. } if ref_name == &entry.ref_name
        );
        out.push(BranchListRow {
            key: format!("ref:{}", entry.ref_name),
            kind: BranchRowKind::Item {
                label: leaf_name.clone(),
                depth,
                active,
                filter: BranchFilter::Ref {
                    ref_name: entry.ref_name.clone(),
                    label: entry.name.clone(),
                },
                icon_kind: BranchIconKind::Remote,
                behind: 0,
                ahead: 0,
            },
        });
    }
}

fn group_header_row(
    theme: CodeTheme,
    label: &str,
    depth: usize,
    expanded: bool,
    show_folder_icon: bool,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    let label = label.to_owned();
    let indent = 8 + (depth as u32) * 14;
    let chevron_glyph = if expanded {
        Icons::CHEVRON_DOWN
    } else {
        Icons::CHEVRON_RIGHT
    };
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let mut items: Vec<AnyWidget> = vec![icon(chevron_glyph, 12, theme.muted).boxed()];
            if show_folder_icon {
                items.push(material(folder_icon(&label), 14).boxed());
            }
            items.push(
                Expanded::new()
                    .child(
                        Text::new(label.clone()).text_style(
                            fonts::ui()
                                .font_size(12)
                                .color(theme.text.with_alpha(0.88))
                                .font_weight(FontWeight::Normal)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                    )
                    .boxed(),
            );
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(ROW_HEIGHT)
                .box_child(
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .padding(pad(0, 8, 0, indent))
                        .decoration(BoxDecoration::new().background_color(bg))
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(6))
                                .children(items),
                        ),
                )
        })
        .boxed()
}

fn branch_action_row(
    theme: CodeTheme,
    label: &str,
    depth: usize,
    active: bool,
    (glyph, col): (&'static aimer::StaticSvg, Color),
    (behind, ahead): (usize, usize),
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    let label = label.to_owned();
    let indent = 12 + (depth as u32) * 14;
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if active {
                theme.marker.with_alpha(0.20)
            } else if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let mut items: Vec<AnyWidget> = vec![
                icon(glyph, 13, col).boxed(),
                Expanded::new()
                    .child(
                        Text::new(label.clone()).text_style(
                            fonts::ui()
                                .font_size(12)
                                .color(if active {
                                    theme.text
                                } else {
                                    theme.text.with_alpha(0.88)
                                })
                                .font_weight(if active {
                                    FontWeight::Bold
                                } else {
                                    FontWeight::Normal
                                })
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                    )
                    .boxed(),
            ];
            if behind > 0 {
                items.push(
                    Text::new(format!("\u{2193}{behind}"))
                        .text_style(fonts::ui().font_size(10).color(theme.accent))
                        .boxed(),
                );
            }
            if ahead > 0 {
                items.push(
                    Text::new(format!("\u{2191}{ahead}"))
                        .text_style(fonts::ui().font_size(10).color(theme.success))
                        .boxed(),
                );
            }
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(ROW_HEIGHT)
                .box_child(
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .padding(pad(0, 8, 0, indent))
                        .decoration(
                            BoxDecoration::new()
                                .background_color(bg)
                                .border_radius(BorderRadius::all(3)),
                        )
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(6))
                                .children(items),
                        ),
                )
        })
        .boxed()
}
