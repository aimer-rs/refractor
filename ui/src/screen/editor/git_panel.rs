//! The Git tool panel in the left sidebar (`CmdOrCtrl+2`), modeled after IntelliJ IDEA's Commit & Push tool window.

use super::folder_key::folder_key;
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
use aimer::svg::{StaticSvg, SvgDocument};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded,
    FontWeight, Icons, Margin, Padding, ProviderContext, ProviderHandle, Row, ScrollBehavior,
    Scrollable, SizedBox, Stack, State, StateUpdater, StateView, StatefulWidget, Venus, Widget,
    ZeroSizedBox, list,
};

use super::diff_toolbar::{TOOLTIP_PILL_HEIGHT, tooltip_pill, tooltip_pill_width};
use super::git_conflict_row::GitConflictRow;
use super::git_section_header::{GitSectionHeader, HeaderCheck};
use super::git_stash::{StashAction, run_stash_action, save_dirty_documents, submit_stash};
use super::git_stash_row::{GitStashRow, StashTip};
use super::git_tree_row::GitTreeRow;
use crate::components::frame_watch::{Frame, FrameWatch};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::components::rule;
use crate::fonts;
use crate::screen::editor::side_panel::HEADER_HEIGHT;
use crate::theme::CodeTheme;
use refractor_git::{self as git, Change, CommitSummary, GitPrompt, StashEntry};
use refractor_workspace::notifications::{Level, NotificationId};
use refractor_workspace::workspace::{
    Workspace, begin_loading, finish_loading, refresh_git_panel, refresh_status, update_loading,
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
    /// Which sections are open.
    conflicts_open: bool,
    changes_open: bool,
    stashes_open: bool,
    /// The tooltip of the stash action the pointer is on, drawn over the sections.
    tip: Option<StashTip>,
    /// Where the sections are in the window, to place the tooltip in them.
    sections_frame: Frame,
}

impl State<GitPanel> for GitPanelState {
    fn create(widget: GitPanel) -> Self {
        Self {
            prompt: widget.prompt,
            changes: 0,
            conflicts_open: true,
            changes_open: true,
            stashes_open: true,
            tip: None,
            sections_frame: Rc::default(),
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
        // Conflicted files have a section of their own, and are not among the changes to commit.
        let (conflicts, entries): (Vec<_>, Vec<_>) = prompt
            .files()
            .into_iter()
            .partition(|entry| entry.file.change == Change::Conflict);
        let stashes = prompt.stashes();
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

        let sections = sections(
            this,
            &prompt,
            Sections {
                conflicts: &conflicts,
                changes: &entries,
                stashes,
                selected_count,
                all_selected,
            },
            &store,
            theme,
        );

        // Commit message input
        let on_key = {
            let (prompt, store) = (Rc::clone(&prompt), store);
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
            let (prompt, store) = (Rc::clone(&prompt), store);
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
            let (prompt, store) = (Rc::clone(&prompt), store);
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

        let mut buttons: Vec<AnyWidget> = vec![
            Expanded::new().child(commit_push_btn).notype(),
            Expanded::new().child(commit_btn).notype(),
        ];
        // A stash takes the files selected. git cannot stash in the middle of a merge, so the
        // button is not offered then (and Commit Merge & Push has the room it needs).
        if merge.is_none() {
            let (prompt, store) = (Rc::clone(&prompt), store);
            buttons.push(
                sidebar_button(
                    "Stash",
                    Color::Transparent,
                    theme.hover,
                    Some(theme.divider),
                    theme.text,
                    FontWeight::Bold,
                    move || submit_stash(&prompt, &store),
                )
                .notype(),
            );
        }
        commit_box.push(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(6))
                .children(buttons)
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
            Expanded::new().child(FrameWatch::new(
                Rc::clone(&this.sections_frame),
                Stack::new()
                    .add_child(sections)
                    .add_child(stash_tip(&this, theme)),
            )),
            rule::horizontal(theme.divider),
            commit_section.boxed(),
        ])
    }
}

/// What the commit section says while a merge waits for its commit: what is left, or that the commit ends it.
fn merge_line(unresolved: usize, theme: CodeTheme) -> impl Widget {
    let (label, color) = match unresolved {
        0 => (
            "Merging: the commit records both parents".to_owned(),
            theme.marker,
        ),
        1 => (
            "Merging: 1 file still has conflicts".to_owned(),
            theme.warning,
        ),
        n => (
            format!("Merging: {n} files still have conflicts"),
            theme.warning,
        ),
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
    save_dirty_documents(store);

    // A merge is committed as a merge: the index as the merge left it, with both parents. The files
    // selected are added to it, so none need be.
    let merging = prompt.merge().is_some();
    let commit: fn(&Path, &[PathBuf], &str) -> Result<String, String> = if merging {
        git::commit_merge
    } else {
        git::commit
    };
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
    let store = *store;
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
    let store = *store;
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

/// What the sections of the panel list.
struct Sections<'a> {
    conflicts: &'a [git::CommitFileEntry],
    changes: &'a [git::CommitFileEntry],
    stashes: Vec<StashEntry>,
    selected_count: usize,
    all_selected: bool,
}

/// The Conflicts, Changes and Stashes sections, scrolling together. Conflicts and Stashes are shown
/// only when there are some.
fn sections(
    this: StateView<GitPanelState>,
    prompt: &Rc<GitPrompt>,
    listed: Sections<'_>,
    store: &ProviderHandle<Workspace>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let mut items: Vec<AnyWidget> = Vec::new();
    let scroll_key = folder_key("refractor-panel-changes", &store.read().root);

    if !listed.conflicts.is_empty() {
        items.push(
            GitSectionHeader::new(
                "conflicts",
                format!("Conflicts ({})", listed.conflicts.len()),
                this.conflicts_open,
                Rc::new(move || {
                    this.set_state(|state| state.conflicts_open = !state.conflicts_open)
                }),
            )
            .boxed(),
        );
        if this.conflicts_open {
            items.extend(listed.conflicts.iter().map(|entry| {
                GitConflictRow::new(entry.file.path.clone(), Rc::clone(prompt)).boxed()
            }));
        }
    }

    let total = listed.changes.len();
    let select_all = {
        let (prompt, all_selected) = (Rc::clone(prompt), listed.all_selected);
        Rc::new(move || prompt.select_all(!all_selected))
    };
    items.push(
        GitSectionHeader::new(
            "changes",
            format!("Changes ({}/{total})", listed.selected_count),
            this.changes_open,
            Rc::new(move || this.set_state(|state| state.changes_open = !state.changes_open)),
        )
        .check(HeaderCheck {
            all: listed.all_selected,
            on_press: select_all,
        })
        .boxed(),
    );
    if this.changes_open {
        if listed.changes.is_empty() {
            items.push(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .padding(pad(8, 10, 8, 28))
                    .child(
                        Text::new("No uncommitted changes")
                            .text_style(fonts::ui().font_size(12).color(theme.muted)),
                    )
                    .boxed(),
            );
        } else {
            items.extend(
                GitTreeRow::from_entries(listed.changes, prompt)
                    .into_iter()
                    .map(|row| row.boxed()),
            );
        }
    }

    if !listed.stashes.is_empty() {
        items.push(
            GitSectionHeader::new(
                "stashes",
                format!("Stashes ({})", listed.stashes.len()),
                this.stashes_open,
                Rc::new(move || this.set_state(|state| state.stashes_open = !state.stashes_open)),
            )
            .boxed(),
        );
        if this.stashes_open {
            let on_action: Rc<dyn Fn(StashAction, StashEntry)> = {
                let (prompt, store) = (Rc::clone(prompt), *store);
                Rc::new(move |action, stash| run_stash_action(&prompt, &store, action, stash))
            };
            let on_tip: Rc<dyn Fn(Option<StashTip>)> = Rc::new(move |tip| {
                if this.tip != tip {
                    this.set_state(move |state| state.tip = tip);
                }
            });
            items.extend(listed.stashes.into_iter().map(|stash| {
                GitStashRow::new(stash, Rc::clone(&on_action), Rc::clone(&on_tip)).boxed()
            }));
        }
    }

    Scrollable::new()
        .key(scroll_key)
        .scroll_behavior(ScrollBehavior::no_bounce())
        .vertical_scroll_bar(None)
        .child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .padding(pad(2, 0, 4, 0))
                .child(Column::new().children(items)),
        )
}

/// The tooltip of the stash action the pointer is on, placed in the sections by where its icon is.
/// Padding and not `Positioned`, as the resolver's tooltip is: the stack places its children itself.
fn stash_tip(this: &GitPanelState, theme: CodeTheme) -> AnyWidget {
    let (Some(tip), Some(sections)) = (this.tip, this.sections_frame.get()) else {
        return ZeroSizedBox.boxed();
    };
    let (label, hint) = tip.action.tooltip();
    let width = tooltip_pill_width(label, hint) as f32;
    let (left, top) = tip.place(sections, (width, TOOLTIP_PILL_HEIGHT as f32));
    Container::new()
        .padding(pad(
            top.round().max(0.0) as u32,
            0,
            0,
            left.round().max(0.0) as u32,
        ))
        .child(tooltip_pill(label, hint, theme))
        .boxed()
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
