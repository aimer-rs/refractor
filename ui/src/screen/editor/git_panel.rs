//! The Git tool panel in the left sidebar (`CmdOrCtrl+2`), modeled after IntelliJ IDEA's Commit & Push tool window.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::events::element::NamedKey;
use aimer::icons::Icon;
use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::style::{
    BorderSlice, BorderStyle, BoxBorder, BoxDecoration, BoxOutline, LayoutSpacing, TextOverflow,
    TextStyle, Theme,
};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded,
    FontWeight, Icons, Margin, Padding, ProviderContext, ProviderHandle, Row, ScrollBehavior,
    Scrollable, SizedBox, State, StateUpdater, StateView, StatefulWidget, StaticSvg, SvgDocument,
    Text, Venus, Widget, ZeroSizedBox, list,
};

use super::git_tree_row::GitTreeRow;
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::components::rule;
use crate::fonts;
use crate::screen::editor::side_panel::HEADER_HEIGHT;
use crate::theme::CodeTheme;
use refractor_git::{self as git, CommitSummary, GitPrompt};
use refractor_workspace::notifications::{Level, NotificationId};
use refractor_workspace::workspace::{
    Workspace, begin_loading, finish_loading, refresh_git_panel, refresh_status, save_document,
    update_loading,
};

const FIELD_HEIGHT: u32 = 32;
const OUTGOING_LIST_HEIGHT: u32 = 88;

/// The Git Commit & Push panel shown inside the left sidebar when [`refractor_workspace::workspace::SidePanelTab::Git`] is active.
#[derive(Clone, StatefulWidget)]
pub struct GitPanel {
    prompt: Rc<GitPrompt>,
}

impl GitPanel {
    pub fn new(prompt: Rc<GitPrompt>) -> Self {
        Self { prompt }
    }
}

struct GitPanelState {
    prompt: Rc<GitPrompt>,
    changes: u32,
}

impl State<GitPanel> for GitPanelState {
    fn create(widget: GitPanel) -> Self {
        Self {
            prompt: widget.prompt,
            changes: 0,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.prompt
            .on_change(Popup::redraw_watcher(updater, |state| state.changes += 1));
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.prompt = Rc::clone(&new.prompt);
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let _changes = this.changes;
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let branch = ctx
            .select::<Workspace, Option<String>>(|space| space.branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned());
        let prompt = Rc::clone(&this.prompt);
        let entries = prompt.files();
        let unpushed = prompt.unpushed();
        let busy = prompt.is_busy();
        let error = prompt.error();
        let merge = prompt.merge();
        let total = entries.len();
        let selected_count = entries.iter().filter(|e| e.selected).count();
        let all_selected = total > 0 && selected_count == total;

        let remote_label = unpushed
            .as_ref()
            .map(|info| format!("\u{2192} {}", info.remote_branch))
            .unwrap_or_default();
        let outgoing_count = unpushed
            .as_ref()
            .map(|info| info.commits.len())
            .unwrap_or(0);
        let incoming_count = unpushed
            .as_ref()
            .map(|info| info.behind)
            .unwrap_or(0);

        // Branch bar
        let mut branch_items: Vec<AnyWidget> = list![
            icon(Icons::GIT_BRANCH, 13, theme.marker),
            Text::new(branch).text_style(
                fonts::ui()
                    .font_size(12)
                    .color(theme.text)
                    .font_weight(FontWeight::Bold),
            ),
            Expanded::new().child(
                Text::new(remote_label).text_style(
                    fonts::ui()
                        .font_size(11)
                        .color(theme.muted)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            ),
        ];
        if outgoing_count > 0 {
            branch_items
                .push(branch_transfer_count(Icons::ARROW_UP, outgoing_count, theme.info).boxed());
        }
        if incoming_count > 0 {
            branch_items.push(
                branch_transfer_count(Icons::ARROW_DOWN, incoming_count, theme.success).boxed(),
            );
        }

        let branch_bar = Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(6, 10, 6, 10))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(6))
                    .children(branch_items),
            );

        // Changes header with Select All checkbox
        let toggle_all = {
            let prompt = Rc::clone(&prompt);
            Button::new()
                .no_decor()
                .on_press(move || prompt.select_all(!all_selected))
                .build(move |btn_state| {
                    let bg = if btn_state.is_hovered {
                        theme.hover
                    } else {
                        Color::Transparent
                    };
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .padding(pad(4, 10, 4, 8))
                        .decoration(BoxDecoration::new().background_color(bg))
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(6))
                                .children([
                                    icon(
                                        if all_selected {
                                            Icons::SQUARE_CHECK
                                        } else {
                                            Icons::SQUARE
                                        },
                                        16,
                                        if all_selected {
                                            theme.marker
                                        } else {
                                            theme.muted
                                        },
                                    )
                                    .boxed(),
                                    Text::new(format!("Changes ({selected_count}/{total})"))
                                        .text_style(
                                            fonts::ui()
                                                .font_size(11)
                                                .color(theme.muted)
                                                .font_weight(FontWeight::Bold),
                                        )
                                        .boxed(),
                                ]),
                        )
                })
        };

        // Changed files scrollable tree

        let file_list: AnyWidget = if entries.is_empty() {
            Container::new()
                .width(Dimension::Percent(100.0))
                .padding(pad(14, 10, 14, 10))
                .child(
                    Text::new("No uncommitted changes")
                        .text_style(fonts::ui().font_size(12).color(theme.muted)),
                )
                .boxed()
        } else {
            let tree_rows = GitTreeRow::from_entries(&entries, &prompt);
            Scrollable::new()
                .key("refractor-panel-changes-scrollable")
                .scroll_behavior(ScrollBehavior::no_bounce())
                .vertical_scroll_bar(None)
                .child(
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .padding(pad(2, 0, 4, 0))
                        .child(Column::new().children(tree_rows)),
                )
                .boxed()
        };

        // Commit message input
        let on_key = {
            let (prompt, store) = (Rc::clone(&prompt), store.clone());
            move |key: &NamedKey, modifiers: &aimer::events::element::Modifiers| match key {
                NamedKey::Enter => {
                    submit_commit(&prompt, &store, modifiers.shift);
                    true
                }
                _ => false,
            }
        };

        let typed_prompt = Rc::clone(&prompt);
        let field = Margin::new()
            .margin(LayoutSpacing::all(2))
            .box_child(
                TextField::new()
                    .controller(prompt.message_controller())
                    .focus_node(prompt.message_focus())
                    .hint("Commit message...")
                    .hint_style(fonts::ui().font_size(12).color(theme.muted))
                    .text_style(fonts::ui().font_size(12).color(theme.text))
                    .decoration(theme.editor)
                    .focus_decoration(
                        BoxDecoration::new()
                            .outline(BoxOutline::all(
                                BorderSlice::new()
                                    .style(BorderStyle::Solid)
                                    .stroke(2)
                                    .color(theme.muted),
                            ))
                            .background_color(theme.editor),
                    )
                    .padding(LayoutSpacing::new().left(8).right(8).top(7))
                    .on_changed(move |_: String| typed_prompt.typed())
                    .on_key(on_key),
            );

        let commit_btn = {
            let (prompt, store) = (Rc::clone(&prompt), store.clone());
            sidebar_button(
                match (busy, merge.is_some()) {
                    (true, _) => "Working\u{2026}",
                    (false, true) => "Commit Merge",
                    (false, false) => "Commit",
                },
                theme.marker.darken(0.22),
                theme.marker.darken(0.12),
                None,
                Color::WHITE,
                FontWeight::Bold,
                move || {
                    if !busy {
                        submit_commit(&prompt, &store, false);
                    }
                },
            )
        };

        let commit_push_btn = {
            let (prompt, store) = (Rc::clone(&prompt), store.clone());
            sidebar_button(
                if merge.is_some() {
                    "Commit Merge & Push"
                } else {
                    "Commit & Push"
                },
                Color::Transparent,
                theme.hover,
                Some(theme.divider),
                theme.text,
                FontWeight::Bold,
                move || {
                    if !busy {
                        submit_commit(&prompt, &store, true);
                    }
                },
            )
        };

        let mut commit_box: Vec<AnyWidget> = vec![branch_bar.notype()];
        if let Some(merge) = &merge {
            commit_box.push(merge_line(merge.unresolved, theme).notype());
        }
        commit_box.push(
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(FIELD_HEIGHT)
                .box_child(field)
                .notype(),
        );

        commit_box.push(
            Padding::new()
                .padding(LayoutSpacing::horizontal(8))
                .box_child(
                    Text::new(error.unwrap_or(String::new())).text_style(
                        fonts::ui()
                            .font_size(11)
                            .color(theme.error_line)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
                ),
        );

        commit_box.push(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(6))
                .children([
                    Expanded::new().child(commit_push_btn).notype(),
                    Expanded::new().child(commit_btn).notype(),
                ])
                .notype(),
        );

        let commit_section = Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(8, 8, 8, 8))
            .child(
                Column::new()
                    .gaps(LayoutSpacing::all(6))
                    .children(commit_box),
            );

        Column::new().children(list![
            toggle_all,
            Expanded::new().child(file_list),
            rule::horizontal(theme.divider),
            commit_section.boxed(),
        ])
    }
}

/// What the commit section says while a merge waits for its commit: what is left, or that the commit ends it.
fn merge_line(unresolved: usize, theme: CodeTheme) -> impl Widget {
    let (label, color) = match unresolved {
        0 => ("Merging: the commit records both parents".to_owned(), theme.marker),
        1 => ("Merging: 1 file still has conflicts".to_owned(), theme.warning),
        n => (format!("Merging: {n} files still have conflicts"), theme.warning),
    };
    Padding::new()
        .padding(LayoutSpacing::horizontal(2))
        .box_child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(6))
                .children(list![
                    icon(Icons::GIT_MERGE, 13, color),
                    Expanded::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(color)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                    ),
                ]),
        )
}

fn branch_transfer_count(glyph: &'static StaticSvg, count: usize, color: Color) -> impl Widget {
    Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(2))
        .children(list![
            icon(glyph, 12, color),
            Text::new(count.to_string()).text_style(
                fonts::ui()
                    .font_size(11)
                    .color(color)
                    .font_weight(FontWeight::Bold),
            ),
        ])
}

fn outgoing_commit_row(
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    commit: &CommitSummary,
) -> impl Widget + 'static {
    let commit_data = commit.clone();
    let short_id = commit.short_id.clone();
    let message = commit.message.clone();
    Button::new()
        .no_decor()
        .on_press(move || {
            store.update(|space| space.open_commit_diff(&commit_data));
        })
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            Container::new()
                .width(Dimension::Percent(100.0))
                .padding(pad(3, 4, 3, 4))
                .decoration(BoxDecoration::new().background_color(bg))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(6))
                        .children([
                            Text::new(short_id.clone())
                                .text_style(
                                    TextStyle::new()
                                        .font_family(fonts::code_family())
                                        .font_size(11)
                                        .color(theme.marker)
                                        .font_weight(FontWeight::Bold),
                                )
                                .boxed(),
                            Expanded::new()
                                .child(
                                    Text::new(message.clone()).text_style(
                                        fonts::ui()
                                            .font_size(11)
                                            .color(theme.text)
                                            .text_overflow(TextOverflow::Ellipsis),
                                    ),
                                )
                                .boxed(),
                        ]),
                )
        })
}

fn submit_commit(prompt: &Rc<GitPrompt>, store: &ProviderHandle<Workspace>, and_push: bool) {
    let dirty_docs: Vec<_> = store
        .read()
        .documents
        .iter()
        .filter(|doc| doc.is_dirty())
        .cloned()
        .collect();
    for doc in &dirty_docs {
        save_document(store, doc);
    }

    // A merge is committed as a merge: the index as the merge left it, with both parents. The files
    // selected are added to it, so none need be.
    let merging = prompt.merge().is_some();
    let commit: fn(&Path, &[PathBuf], &str) -> Result<String, String> =
        if merging { git::commit_merge } else { git::commit };
    let files: Vec<PathBuf> = prompt.selected_files();
    if files.is_empty() && !merging {
        prompt.set_error(Some("Select at least one file".to_owned()));
        return;
    }
    let message = prompt.commit_message();
    if message.trim().is_empty() {
        prompt.set_error(Some("Enter a commit message".to_owned()));
        return;
    }

    let root = store.read().root.clone();
    prompt.set_busy(true);
    prompt.set_error(None);
    let notice = begin_loading(
        store,
        if and_push {
            "Committing and pushing\u{2026}"
        } else {
            "Committing\u{2026}"
        },
    );

    let Some(venus) = Venus::current() else {
        match commit(&root, &files, &message) {
            Ok(oid) => {
                let short = oid[..7.min(oid.len())].to_owned();
                prompt.clear_message();
                store.update(|space| space.branch = git::branch_of(&space.root));
                if and_push {
                    update_loading(store, notice, "Pushing\u{2026}");
                    pushed(prompt, store, notice, &short, git::push(&root, None, None));
                } else {
                    finish_loading(store, notice, Level::Success, format!("Committed {short}"));
                }
                prompt.set_busy(false);
                refresh_git_panel(store);
            }
            Err(err) => commit_failed(prompt, store, notice, err),
        }
        return;
    };

    let prompt = Rc::clone(prompt);
    let store = store.clone();
    let blocking = venus.clone();
    venus.spawn(async move {
        let commit_root = root.clone();
        let res = blocking
            .spawn_blocking(move || commit(&commit_root, &files, &message))
            .await;
        match res {
            Ok(oid) => {
                let short = oid[..7.min(oid.len())].to_owned();
                prompt.clear_message();
                store.update(|space| space.branch = git::branch_of(&space.root));
                if and_push {
                    update_loading(&store, notice, "Pushing\u{2026}");
                    let push_root = root.clone();
                    let result = blocking
                        .spawn_blocking(move || git::push(&push_root, None, None))
                        .await;
                    pushed(&prompt, &store, notice, &short, result);
                } else {
                    finish_loading(&store, notice, Level::Success, format!("Committed {short}"));
                }
                prompt.set_busy(false);
                refresh_status(&store);
            }
            Err(err) => commit_failed(&prompt, &store, notice, err),
        }
    });
}

/// Tells how the push after a commit ended: the commit was made either way, and a push that failed says why in the prompt too.
fn pushed(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    notice: NotificationId,
    short: &str,
    result: Result<(), String>,
) {
    match result {
        Ok(()) => finish_loading(
            store,
            notice,
            Level::Success,
            format!("Committed {short} and pushed"),
        ),
        Err(err) => {
            finish_loading(
                store,
                notice,
                Level::Error,
                format!("Committed {short}, but the push failed: {err}"),
            );
            prompt.set_error(Some(err));
        }
    }
}

fn commit_failed(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    notice: NotificationId,
    err: String,
) {
    finish_loading(
        store,
        notice,
        Level::Error,
        format!("Could not commit: {err}"),
    );
    prompt.set_busy(false);
    prompt.set_error(Some(err));
    // The panel may have been behind the repository (a merge begun or ended outside the editor).
    refresh_status(store);
}

fn submit_push(prompt: &Rc<GitPrompt>, store: &ProviderHandle<Workspace>) {
    let root = store.read().root.clone();
    let (remote, branch, remote_branch) = match prompt.unpushed() {
        Some(info) => (Some(info.remote), Some(info.branch), info.remote_branch),
        None => (None, None, "remote".to_owned()),
    };

    prompt.set_busy(true);
    prompt.set_error(None);
    let notice = begin_loading(store, format!("Pushing to {remote_branch}\u{2026}"));

    let Some(venus) = Venus::current() else {
        let result = git::push(&root, remote.as_deref(), branch.as_deref());
        push_ended(prompt, store, notice, &remote_branch, result);
        refresh_git_panel(store);
        return;
    };

    let prompt = Rc::clone(prompt);
    let store = store.clone();
    let blocking = venus.clone();
    venus.spawn(async move {
        let result = blocking
            .spawn_blocking(move || git::push(&root, remote.as_deref(), branch.as_deref()))
            .await;
        push_ended(&prompt, &store, notice, &remote_branch, result);
        refresh_status(&store);
    });
}

/// Tells how a push ended, and lets the prompt go on: a push that failed says why in the prompt too.
fn push_ended(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    notice: NotificationId,
    remote_branch: &str,
    result: Result<(), String>,
) {
    prompt.set_busy(false);
    match result {
        Ok(()) => finish_loading(
            store,
            notice,
            Level::Success,
            format!("Pushed to {remote_branch}"),
        ),
        Err(err) => {
            finish_loading(
                store,
                notice,
                Level::Error,
                format!("Could not push to {remote_branch}: {err}"),
            );
            prompt.set_error(Some(err));
        }
    }
}

fn sidebar_button(
    label: &'static str,
    fill: Color,
    hover_fill: Color,
    border: Option<Color>,
    text_color: Color,
    weight: FontWeight,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered { hover_fill } else { fill };
            let mut decoration = BoxDecoration::new()
                .background_color(bg)
                .border_radius(5);
            if let Some(border_color) = border {
                let edge = || {
                    BorderSlice::new()
                        .color(border_color)
                        .style(BorderStyle::Solid)
                        .stroke(1.0)
                };
                decoration = decoration.border(
                    BoxBorder::new()
                        .top(edge())
                        .bottom(edge())
                        .left(edge())
                        .right(edge()),
                );
            }
            Container::new()
                .padding(pad(5, 8, 5, 8))
                .decoration(decoration)
                .child(
                    Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(text_color)
                                .font_weight(weight)
                                .text_overflow(TextOverflow::Clip),
                        ),
                    ),
                )
        })
}
