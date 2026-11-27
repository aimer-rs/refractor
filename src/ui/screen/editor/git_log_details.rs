//! Right details pane for [`super::git_log_panel::GitLogPanel`]: virtualized changed-files tree
//! (`Column::new().list(...).item_extent(ROW_HEIGHT)`) and commit metadata.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use aimer::input::button::Button;
use aimer::style::{
    BorderRadius, BoxDecoration, FontWeight, LayoutSpacing, TextOverflow, TextStyle,
};
use aimer::{
    AnyWidget, BoxAlignment, Center, Color, Column, Container, Dimension, Expanded, Icons, Key,
    ProviderHandle, Row, ScrollBehavior, Scrollable, SizedBox, Text, Widget, list,
};

use crate::model::workspace::Workspace;
use crate::services::git::Change;
use crate::services::git::log::{LogCommit, format_commit_date};
use crate::services::git::operations::{ChangedFile, CommitSummary};
use crate::ui::components::icon::{icon, material};
use crate::ui::components::pad::pad;
use crate::ui::components::rule;
use crate::ui::file_icons::{file_icon, folder_icon};
use crate::ui::fonts;
use crate::ui::screen::editor::file_row::change_color;
use crate::ui::theme::CodeTheme;

/// Width of the right commit details pane in logical pixels.
pub const DETAILS_PANE_WIDTH: u32 = 256;
const ROW_HEIGHT: f32 = 24.0;

#[derive(Clone)]
enum DetailRowKind {
    Dir {
        key: String,
        name: String,
        depth: usize,
        expanded: bool,
        count: usize,
    },
    File {
        name: String,
        rel_path: PathBuf,
        depth: usize,
        change: Change,
    },
}

#[derive(Clone)]
struct DetailListRow {
    key: String,
    kind: DetailRowKind,
}

/// Builds the right commit details pane: toolbar, virtualized changed-files tree, and commit
/// message/metadata.
#[allow(clippy::too_many_arguments)]
pub fn details_pane(
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    commit: Option<&LogCommit>,
    files: &[ChangedFile],
    now_secs: i64,
    collapsed_dirs: &HashSet<String>,
    on_toggle_dir: Rc<dyn Fn(String)>,
    on_expand_all: Rc<dyn Fn()>,
    on_collapse_all: Rc<dyn Fn(Vec<String>)>,
) -> impl Widget + use<> {
    let dir_tree = build_dir_tree(files);
    let all_dir_keys = collect_dir_keys(&dir_tree, "");

    let expand_btn = small_icon_btn(Icons::CHEVRONS_UP_DOWN, theme, move || on_expand_all());
    let collapse_btn = {
        let keys = all_dir_keys.clone();
        small_icon_btn(Icons::CHEVRONS_DOWN_UP, theme, move || {
            on_collapse_all(keys.clone())
        })
    };
    let close_btn = {
        let store = store.clone();
        small_icon_btn(Icons::X, theme, move || {
            store.update(|space| space.git_log_open = false);
        })
    };

    let files_header = format!(
        "{} {}",
        files.len(),
        if files.len() == 1 { "file" } else { "files" }
    );

    let toolbar = SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(32)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .color(theme.bar)
                .padding(pad(0, 6, 0, 10))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(4))
                        .children(list![
                            Text::new(files_header).text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .color(theme.muted)
                                    .font_weight(FontWeight::Bold),
                            ),
                            Expanded::new().child(SizedBox::new().width(1)),
                            expand_btn,
                            collapse_btn,
                            close_btn,
                        ]),
                ),
        );

    let commit_summary = commit.map(|c| CommitSummary {
        id: c.id.clone(),
        short_id: c.short_id.clone(),
        message: c.subject.clone(),
        author: c.author_name.clone(),
        time_seconds: c.time_seconds,
    });

    let files_view: AnyWidget = if commit.is_none() {
        Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(16, 12, 16, 12))
            .child(
                Text::new("Select a commit to view changed files")
                    .text_style(fonts::ui().font_size(12).color(theme.muted)),
            )
            .boxed()
    } else if files.is_empty() {
        Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(16, 12, 16, 12))
            .child(
                Text::new("No changed files in this commit")
                    .text_style(fonts::ui().font_size(12).color(theme.muted)),
            )
            .boxed()
    } else {
        let mut flat_rows = Vec::new();
        flatten_dir_tree(&dir_tree, 0, "", collapsed_dirs, &mut flat_rows);
        let summary = commit_summary.expect("commit is Some");
        let list_view = Column::new()
            .list(Rc::new(flat_rows))
            .item_extent(ROW_HEIGHT)
            .key(|row| Key::from(row.key.clone()))
            .builder(move |row| match &row.kind {
                DetailRowKind::Dir {
                    key,
                    name,
                    depth,
                    expanded,
                    count,
                } => dir_row_widget(
                    theme,
                    key.clone(),
                    name.clone(),
                    *depth,
                    *expanded,
                    *count,
                    Rc::clone(&on_toggle_dir),
                ),
                DetailRowKind::File {
                    name,
                    rel_path,
                    depth,
                    change,
                } => file_row_widget(
                    theme,
                    store.clone(),
                    summary.clone(),
                    name.clone(),
                    rel_path.clone(),
                    *depth,
                    *change,
                ),
            });

        Scrollable::new()
            .vertical_scroll_bar(None)
            .scroll_behavior(ScrollBehavior::no_bounce())
            .child(list_view)
            .boxed()
    };

    let meta_section: AnyWidget = if let Some(c) = commit {
        let mut meta_rows: Vec<AnyWidget> = vec![
            Text::new(c.subject.clone())
                .text_style(
                    fonts::ui()
                        .font_size(12)
                        .color(theme.text)
                        .font_weight(FontWeight::Bold),
                )
                .boxed(),
        ];
        if !c.body.is_empty() {
            meta_rows.push(
                Text::new(c.body.clone())
                    .text_style(
                        fonts::ui()
                            .font_size(11)
                            .color(theme.text.with_alpha(0.82)),
                    )
                    .boxed(),
            );
        }
        let date = format_commit_date(c.time_seconds, now_secs);
        let author_line = if c.author_email.is_empty() {
            format!("{}  on {date}", c.author_name)
        } else {
            format!("{} <{}>  on {date}", c.author_name, c.author_email)
        };
        meta_rows.push(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(6))
                .children(list![
                    Text::new(c.short_id.clone()).text_style(
                        TextStyle::new()
                            .font_family(fonts::code_family())
                            .font_size(11)
                            .color(theme.marker)
                            .font_weight(FontWeight::Bold),
                    ),
                    Expanded::new().child(
                        Text::new(author_line).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(theme.muted)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                    ),
                ])
                .boxed(),
        );

        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(92)
            .box_child(
                Scrollable::new()
                    .scroll_behavior(ScrollBehavior::no_bounce())
                    .vertical_scroll_bar(None)
                    .child(
                        Container::new()
                            .width(Dimension::Percent(100.0))
                            .padding(pad(8, 10, 8, 10))
                            .child(
                                Column::new()
                                    .gaps(LayoutSpacing::all(5))
                                    .children(meta_rows),
                            ),
                    ),
            )
            .boxed()
    } else {
        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(64)
            .boxed()
    };

    Container::new()
        .width(Dimension::Percent(100.0))
        .height(Dimension::Percent(100.0))
        .color(theme.sidebar)
        .child(Column::new().children(list![
            toolbar,
            rule::horizontal(theme.divider),
            Expanded::new().child(files_view),
            rule::horizontal(theme.divider),
            meta_section,
        ]))
}

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<(String, PathBuf, Change)>,
}

impl DirNode {
    fn insert(&mut self, parts: &[String], full_rel: PathBuf, change: Change) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        if rest.is_empty() {
            self.files
                .push((first.clone(), full_rel, change));
        } else {
            self.dirs
                .entry(first.clone())
                .or_default()
                .insert(rest, full_rel, change);
        }
    }

    fn file_count(&self) -> usize {
        self.files.len()
            + self
                .dirs
                .values()
                .map(DirNode::file_count)
                .sum::<usize>()
    }
}

fn build_dir_tree(files: &[ChangedFile]) -> DirNode {
    let mut root = DirNode::default();
    for f in files {
        let parts: Vec<String> = f
            .path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        root.insert(&parts, f.path.clone(), f.change);
    }
    root
}

fn collect_dir_keys(node: &DirNode, prefix: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for (name, child) in &node.dirs {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        keys.push(key.clone());
        keys.extend(collect_dir_keys(child, &key));
    }
    keys
}

fn flatten_dir_tree(
    node: &DirNode,
    depth: usize,
    prefix: &str,
    collapsed_dirs: &HashSet<String>,
    out: &mut Vec<DetailListRow>,
) {
    for (name, child) in &node.dirs {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let expanded = !collapsed_dirs.contains(&key);
        out.push(DetailListRow {
            key: format!("dir:{key}"),
            kind: DetailRowKind::Dir {
                key: key.clone(),
                name: name.clone(),
                depth,
                expanded,
                count: child.file_count(),
            },
        });
        if expanded {
            flatten_dir_tree(child, depth + 1, &key, collapsed_dirs, out);
        }
    }
    for (name, rel_path, change) in &node.files {
        out.push(DetailListRow {
            key: format!("file:{}", rel_path.to_string_lossy()),
            kind: DetailRowKind::File {
                name: name.clone(),
                rel_path: rel_path.clone(),
                depth,
                change: *change,
            },
        });
    }
}

fn dir_row_widget(
    theme: CodeTheme,
    toggle_key: String,
    dir_name: String,
    depth: usize,
    expanded: bool,
    count: usize,
    toggle: Rc<dyn Fn(String)>,
) -> AnyWidget {
    let count_label = format!("{} {}", count, if count == 1 { "file" } else { "files" });
    let indent = 8 + (depth as u32) * 14;
    let chevron = if expanded {
        Icons::CHEVRON_DOWN
    } else {
        Icons::CHEVRON_RIGHT
    };
    Button::new()
        .no_decor()
        .on_press(move || toggle(toggle_key.clone()))
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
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
                                .children(list![
                                    icon(chevron, 12, theme.muted),
                                    material(folder_icon(&dir_name), 15),
                                    Text::new(dir_name.clone()).text_style(
                                        fonts::ui()
                                            .font_size(12)
                                            .color(theme.text)
                                            .text_overflow(TextOverflow::Ellipsis),
                                    ),
                                    Text::new(count_label.clone())
                                        .text_style(fonts::ui().font_size(11).color(theme.muted),),
                                ]),
                        ),
                )
        })
        .boxed()
}

fn file_row_widget(
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    commit: CommitSummary,
    file_name: String,
    rel: PathBuf,
    depth: usize,
    change: Change,
) -> AnyWidget {
    let indent = 22 + (depth as u32) * 14;
    let color = change_color(Some(change), &theme);
    let letter = change.letter().unwrap_or("M");
    Button::new()
        .no_decor()
        .on_press(move || {
            store.update(|space| space.open_commit_file_diff(&commit, &rel));
        })
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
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
                                .children(list![
                                    material(file_icon(&file_name), 15),
                                    Expanded::new().child(
                                        Text::new(file_name.clone()).text_style(
                                            fonts::ui()
                                                .font_size(12)
                                                .color(color)
                                                .text_overflow(TextOverflow::Ellipsis),
                                        ),
                                    ),
                                    Text::new(letter)
                                        .text_style(fonts::ui().font_size(11).color(color)),
                                ]),
                        ),
                )
        })
        .boxed()
}

fn small_icon_btn(
    glyph: &'static aimer::StaticSvg,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            SizedBox::new().width(24).height(24).box_child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(BorderRadius::all(4)),
                    )
                    .child(Center::new().child(icon(glyph, 13, theme.muted))),
            )
        })
        .boxed()
}
