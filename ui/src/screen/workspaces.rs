//! Welcome screen shown when no workspace folder is open, listing recently opened workspaces
//! with quick actions (`Open…`, `Clone from Git…`, `New File`) and inline filtering, styled in
//! Refractor's `CodeTheme`.

use std::path::PathBuf;
use std::process::Command;

use aimer::decoration::Decoration;
use aimer::events::element::NamedKey;
use aimer::events::pointer::PointerButton;
use aimer::file_picker::FilePicker;
use aimer::input::TextEditingController;
use aimer::input::button::Button;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::TextField;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, FontWeight, LayoutSpacing,
    TextAlign, TextOverflow, Theme,
};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded, FocusNode, Icons,
    ProviderContext, ProviderHandle, Row, Scrollable, Shortcuts, SizedBox, State, StateUpdater, StateView, StatefulWidget, Venus, Widget,
    ZeroSizedBox,
};
use aimer::svg::StaticSvg;
use aimer::text::Text;

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_base::settings::Settings;
use refractor_workspace::recent_workspaces::{RecentWorkspace, RecentWorkspaces};
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::workspace::{Workspace, notifier};

/// Welcome screen displaying quick actions and recently opened workspaces.
#[derive(Clone, StatefulWidget)]
pub struct WorkspacesScreen;

impl WorkspacesScreen {
    const SEARCH_FIELD_WIDTH: u32 = 210;

    const HEADER_HEIGHT: u32 = 28;

    const REMOVE_BUTTON_HEIGHT: u32 = 24;
}

/// Where a folder that is chosen on this screen is opened.
#[derive(Clone, Copy)]
struct Opener {
    windows: ProviderHandle<OpenWorkspaces>,
    settings: ProviderHandle<Settings>,
}

impl Opener {
    /// Opens `folder` as a workspace of the window, or shows it if it is open, and returns the handle of it.
    fn open(self, folder: PathBuf) -> Option<ProviderHandle<Workspace>> {
        OpenWorkspaces::open(&self.windows, &self.settings.read(), folder)
    }
}

struct WorkspacesScreenState {
    recent: RecentWorkspaces,
    entries: Vec<RecentWorkspace>,
    selected: usize,
    search_open: bool,
    search_query: String,
    search_controller: TextEditingController,
    search_focus: FocusNode,
    clone_open: bool,
    clone_url: String,
    clone_controller: TextEditingController,
    clone_focus: FocusNode,
    clone_busy: bool,
    status_error: Option<String>,
    updater: Option<StateUpdater<Self>>,
}

impl WorkspacesScreenState {
    fn refresh_entries(&mut self) {
        self.entries = self.recent.entries(&self.search_query);
        if self.entries.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(self.entries.len() - 1);
        }
    }

    fn step_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let len = self.entries.len() as isize;
        self.selected = ((self.selected as isize + delta).rem_euclid(len)) as usize;
    }

    fn remove_entry(&mut self, path: &PathBuf) {
        if self.recent.remove(path) {
            self.recent.save();
            self.refresh_entries();
        }
    }

    fn toggle_search(&mut self) {
        self.search_open = !self.search_open;
        if self.search_open {
            self.clone_open = false;
            self.search_focus.request_focus();
        } else {
            self.search_query.clear();
            self.search_controller.set_text("");
            self.refresh_entries();
        }
    }

    fn toggle_clone(&mut self) {
        self.clone_open = !self.clone_open;
        self.status_error = None;
        if self.clone_open {
            self.search_open = false;
            self.clone_focus.request_focus();
        }
    }
}

impl State<WorkspacesScreen> for WorkspacesScreenState {
    fn create(_widget: WorkspacesScreen) -> Self {
        let recent = RecentWorkspaces::load();
        let entries = recent.entries("");
        Self {
            recent,
            entries,
            selected: 0,
            search_open: false,
            search_query: String::new(),
            search_controller: TextEditingController::new(),
            search_focus: FocusNode::new(),
            clone_open: false,
            clone_url: String::new(),
            clone_controller: TextEditingController::new(),
            clone_focus: FocusNode::new(),
            clone_busy: false,
            status_error: None,
            updater: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let opener = Opener {
            windows: ProviderHandle::<OpenWorkspaces>::of(ctx),
            settings: ProviderHandle::<Settings>::of(ctx),
        };
        // What is open in the window, to say so on its row and to go back to it.
        let running = ctx.select::<OpenWorkspaces, Vec<PathBuf>>(|open| open.others());

        // Header row: "Workspaces" on the left, optional search field + search toggle on the right.
        let mut header_items: Vec<AnyWidget> = vec![
            Text::new("Workspaces")
                .text_style(
                    fonts::ui()
                        .font_size(17)
                        .font_weight(FontWeight::Bold)
                        .color(theme.text),
                )
                .boxed(),
            Expanded::new().child(ZeroSizedBox).boxed(),
        ];

        if this.search_open {
            let field = TextField::new()
                .text_align(TextAlign::MidLeft)
                .controller(this.search_controller.clone())
                .focus_node(this.search_focus.clone())
                .auto_focus(true)
                .hint("Filter workspaces…")
                .hint_style(fonts::ui().font_size(12).color(theme.muted))
                .text_style(fonts::ui().font_size(12).color(theme.text))
                .decoration(
                    BoxDecoration::new()
                        .background_color(theme.bar)
                        .border_radius(6)
                        .border(BoxBorder::all(
                            BorderSlice::new()
                                .color(theme.marker.with_alpha(0.5))
                                .style(BorderStyle::Solid)
                                .stroke(1.0),
                        )),
                )
                .padding(LayoutSpacing::new().left(6).right(6))
                .on_changed(move |text: String| {
                    this.set_state(move |state| {
                        state.search_query = text;
                        state.refresh_entries();
                    });
                })
                .on_key(move |key: &NamedKey, _| {
                    if matches!(key, NamedKey::Escape) {
                        this.set_state(|state| state.toggle_search());
                        return true;
                    }
                    false
                });
            header_items.push(
                SizedBox::new()
                    .width(WorkspacesScreen::SEARCH_FIELD_WIDTH)
                    .child(field)
                    .boxed(),
            );
        }

        let search_active = this.search_open;
        header_items.push(
            Button::new()
                .no_decor()
                .on_press(move || this.set_state(|state| state.toggle_search()))
                .build(move |state| {
                    Container::new()
                        .height(WorkspacesScreen::HEADER_HEIGHT)
                        .width(WorkspacesScreen::HEADER_HEIGHT)
                        .padding(pad(6, 7, 6, 7))
                        .decoration([
                            BorderRadius::all(6).notype(),
                            if state.is_hovered {
                                theme.hover.with_alpha(0.2)
                            } else if search_active {
                                theme.hover
                            } else {
                                Color::Transparent
                            }
                            .notype(),
                        ])
                        .child(icon(
                            Icons::SEARCH,
                            15,
                            if search_active {
                                theme.marker
                            } else if state.is_hovered {
                                theme.text
                            } else {
                                theme.muted
                            },
                        ))
                })
                .boxed(),
        );

        let header = SizedBox::new()
            .height(WorkspacesScreen::HEADER_HEIGHT)
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(10))
                    .children(header_items),
            );

        // Quick action cards: Open…, Clone from Git…, New File.
        let open_card = action_card(Icons::FOLDER_OPEN, "Open\u{2026}", theme, move || {
            let Some(venus) = Venus::current() else {
                return;
            };
            venus.spawn(async move {
                if let Ok(Some(picked)) = FilePicker::new()
                    .title("Open Workspace")
                    .folder(true)
                    .pick_one()
                    .await
                    && let Some(folder) = picked.path()
                {
                    opener.open(folder.to_path_buf());
                }
            });
        });
        let clone_card = action_card(
            Icons::GIT_BRANCH,
            "Clone from Git\u{2026}",
            theme,
            move || this.set_state(|state| state.toggle_clone()),
        );

        let new_file_card = action_card(Icons::PLUS, "New File", theme, move || {
            let Some(venus) = Venus::current() else {
                return;
            };
            venus.spawn(async move {
                if let Ok(Some(picked)) = FilePicker::new()
                    .title("Open File")
                    .pick_one()
                    .await
                    && let Some(file) = picked.path().map(|p| p.to_path_buf())
                {
                    if let Some(parent) = file.parent()
                        && let Some(store) = opener.open(parent.to_path_buf())
                    {
                        let notify = notifier(&store);
                        store.update(|space| {
                            let _ = space.open_or_resolve(&file, notify);
                        });
                    }
                }
            });
        });

        let actions_row = Row::new()
            .gaps(LayoutSpacing::all(10))
            .children([
                Expanded::new().child(open_card).boxed(),
                // Expanded::new().child(clone_card).boxed(),
                Expanded::new().child(new_file_card).boxed(),
            ]);

        let mut content: Vec<AnyWidget> = vec![header.boxed(), actions_row.boxed()];

        // if this.clone_open {
        //     content.push(
        //         clone_bar(
        //             this.clone_controller.clone(),
        //             this.clone_focus.clone(),
        //             this.clone_url.clone(),
        //             this.clone_busy,
        //             this.status_error.clone(),
        //             theme,
        //             updater.clone(),
        //             opener,
        //         )
        //         .boxed(),
        //     );
        // }

        // Recent workspaces list.
        let list_widget: AnyWidget = if this.entries.is_empty() {
            Container::new()
                .padding(pad(28, 12, 28, 12))
                .child(
                    Text::new(if this.search_query.trim().is_empty() {
                        "No recently opened workspaces yet"
                    } else {
                        "No matching workspaces"
                    })
                    .text_style(fonts::ui().font_size(13).color(theme.muted)),
                )
                .boxed()
        } else {
            let rows: Vec<AnyWidget> = this
                .entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    let selected = idx == this.selected;
                    let open_path = entry.path.clone();
                    let remove_path = entry.path.clone();
                    WorkspaceRow::new(
                        entry.name.clone(),
                        entry.display_path.clone(),
                        selected,
                        running.contains(&entry.path),
                        theme,
                        move || {
                            opener.open(open_path.clone());
                        },
                        move || {
                            let path = remove_path.clone();
                            this.set_state(move |state| state.remove_entry(&path));
                        },
                    )
                    .boxed()
                })
                .collect();
            Scrollable::new()
                .vertical_scroll_bar(None)
                .child(
                    Column::new()
                        .gaps(LayoutSpacing::all(4))
                        .children(rows),
                )
                .boxed()
        };
        content.push(Expanded::new().child(list_widget).boxed());

        let page = Container::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .color(theme.editor)
            .padding(pad(42, 180, 24, 180))
            .child(
                Column::new()
                    .gaps(LayoutSpacing::all(14))
                    .children(content),
            );

        Shortcuts::new()
            .window(true)
            .bind_str("ArrowDown", move || {
                this.set_state(|state| state.step_selection(1));
            })
            .bind_str("ArrowUp", move || {
                this.set_state(|state| state.step_selection(-1));
            })
            .bind_str("Enter", move || {
                this.set_state(move |state| {
                    if state.clone_open {
                        return;
                    }
                    if let Some(entry) = state.entries.get(state.selected) {
                        opener.open(entry.path.clone());
                    }
                });
            })
            .bind_str("CmdOrCtrl+F", move || {
                this.set_state(|state| state.toggle_search());
            })
            .bind_str("Escape", move || {
                this.set_state(move |state| {
                    if state.clone_open {
                        state.toggle_clone();
                    } else if state.search_open {
                        state.toggle_search();
                    } else if let Some(folder) = opener.windows.read().others().first() {
                        // Back to the workspace that was closed last.
                        OpenWorkspaces::switch_to(&opener.windows, folder);
                    }
                });
            })
            .child(page)
    }
}

/// One quick-action card (`Open…`, `Clone from Git…`, `New File`) matching the reference layout.
fn action_card(
    glyph: &'static StaticSvg,
    label: &'static str,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.bar.blend(theme.marker, 0.08)
            } else {
                theme.bar
            };
            let border_color = if state.is_hovered {
                theme.marker.with_alpha(0.45)
            } else {
                theme.divider
            };
            let icon_color = if state.is_hovered {
                theme.marker
            } else {
                theme.muted
            };
            Container::new()
                .width(Dimension::Percent(100.0))
                .fit_content()
                .padding(pad(12, 14, 12, 14))
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(8)
                        .border(BoxBorder::all(
                            BorderSlice::new()
                                .color(border_color)
                                .style(BorderStyle::Solid)
                                .stroke(1.0),
                        )),
                )
                .child(
                    Column::new()
                        .gaps(LayoutSpacing::all(10))
                        .children([
                            icon(glyph, 14, icon_color).boxed(),
                            Text::new(label)
                                .text_style(
                                    fonts::ui()
                                        .font_size(12)
                                        .font_weight(FontWeight::Bold)
                                        .color(theme.text),
                                )
                                .boxed(),
                        ]),
                )
        })
}

/// One row in the recent workspaces list: full-row hover highlight and click-to-open, with a
/// right-aligned remove button (`×`).
#[derive(Clone, StatefulWidget)]
struct WorkspaceRow {
    name: String,
    display_path: String,
    selected: bool,
    /// Whether the folder is open in the window.
    open: bool,
    theme: CodeTheme,
    on_open: std::rc::Rc<dyn Fn()>,
    on_remove: std::rc::Rc<dyn Fn()>,
}

impl WorkspaceRow {
    fn new(
        name: String,
        display_path: String,
        selected: bool,
        open: bool,
        theme: CodeTheme,
        on_open: impl Fn() + 'static,
        on_remove: impl Fn() + 'static,
    ) -> Self {
        Self {
            name,
            display_path,
            selected,
            open,
            theme,
            on_open: std::rc::Rc::new(on_open),
            on_remove: std::rc::Rc::new(on_remove),
        }
    }
}

struct WorkspaceRowState {
    name: String,
    display_path: String,
    selected: bool,
    open: bool,
    theme: CodeTheme,
    on_open: std::rc::Rc<dyn Fn()>,
    on_remove: std::rc::Rc<dyn Fn()>,
    hovered: bool,
}

impl State<WorkspaceRow> for WorkspaceRowState {
    fn create(widget: WorkspaceRow) -> Self {
        Self {
            name: widget.name,
            display_path: widget.display_path,
            selected: widget.selected,
            open: widget.open,
            theme: widget.theme,
            on_open: widget.on_open,
            on_remove: widget.on_remove,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.name = new.name;
        self.display_path = new.display_path;
        self.selected = new.selected;
        self.open = new.open;
        self.theme = new.theme;
        self.on_open = new.on_open;
        self.on_remove = new.on_remove;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let theme = this.theme;
        let selected = this.selected;
        let hovered = this.hovered;
        let bg = if selected && hovered {
            theme.marker.with_alpha(0.24)
        } else if selected {
            theme.marker.with_alpha(0.18)
        } else if hovered {
            theme.hover
        } else {
            Color::Transparent
        };
        let border_color = if selected {
            theme.marker.with_alpha(0.35)
        } else if hovered {
            theme.divider
        } else {
            Color::Transparent
        };

        let on_open = std::rc::Rc::clone(&this.on_open);
        let open_area = GestureDetector::new()
            .on_gesture(move |event: GestureEvent| {
                if let GestureEvent::Tap { pointer } = event
                    && pointer.button == PointerButton::Primary
                {
                    on_open();
                }
            })
            .child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .padding(pad(8, 8, 8, 12))
                    .child(
                        Column::new()
                            .gaps(LayoutSpacing::all(2))
                            .children([
                                SizedBox::new()
                                    .width(Dimension::Percent(100.0))
                                    .child(
                                        Text::new(if this.open {
                                            format!("{}  \u{b7}  open", this.name)
                                        } else {
                                            this.name.clone()
                                        })
                                        .text_style(
                                            fonts::ui()
                                                .font_size(12)
                                                .font_weight(FontWeight::Bold)
                                                .color(if this.open { theme.marker } else { theme.text })
                                                .text_overflow(TextOverflow::Ellipsis),
                                        ),
                                    )
                                    .boxed(),
                                SizedBox::new()
                                    .width(Dimension::Percent(100.0))
                                    .child(
                                        Text::new(this.display_path.clone()).text_style(
                                            fonts::ui()
                                                .font_size(11)
                                                .color(if selected || hovered {
                                                    theme.text.with_alpha(0.75)
                                                } else {
                                                    theme.muted
                                                })
                                                .text_overflow(TextOverflow::Ellipsis),
                                        ),
                                    )
                                    .boxed(),
                            ]),
                    ),
            );

        let on_remove = std::rc::Rc::clone(&this.on_remove);
        let remove_btn = Button::new()
            .no_decor()
            .on_press(move || on_remove())
            .build(move |state| {
                Container::new()
                    .margin(pad(0, 8, 0, 0))
                    .height(WorkspacesScreen::REMOVE_BUTTON_HEIGHT)
                    .width(WorkspacesScreen::REMOVE_BUTTON_HEIGHT)
                    .decoration([
                        BorderRadius::all(4).notype(),
                        if state.is_hovered {
                            theme.hover
                        } else {
                            Color::Transparent
                        }
                        .notype(),
                    ])
                    .child(Center::new().child(icon(
                        Icons::X,
                        13,
                        if state.is_hovered {
                            theme.text
                        } else if selected || hovered {
                            theme.text.with_alpha(0.7)
                        } else {
                            theme.muted.with_alpha(0.6)
                        },
                    )))
            });

        let enter = this.clone();
        let exit = this.clone();
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|s| s.hovered = true))
            .on_hover_exit(move || exit.set_state(|s| s.hovered = false))
            .child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(7)
                            .border(BoxBorder::all(
                                BorderSlice::new()
                                    .color(border_color)
                                    .style(BorderStyle::Solid)
                                    .stroke(1.0),
                            )),
                    )
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .children([
                                Expanded::new().child(open_area).boxed(),
                                remove_btn.boxed(),
                            ]),
                    ),
            )
    }
}

/// Inline panel for `Clone from Git…`: accepts a repository URL, picks a parent directory, runs
/// `git clone` off the UI thread, and opens the cloned workspace on success.
#[allow(clippy::too_many_arguments)]
fn clone_bar(
    controller: TextEditingController,
    focus: FocusNode,
    url: String,
    busy: bool,
    error: Option<String>,
    theme: CodeTheme,
    updater: StateUpdater<WorkspacesScreenState>,
    opener: Opener,
) -> impl Widget {
    let on_changed_updater = updater.clone();
    let esc_updater = updater.clone();
    let field = TextField::new()
        .controller(controller)
        .focus_node(focus)
        .auto_focus(true)
        .hint("https://github.com/user/repo.git")
        .hint_style(fonts::ui().font_size(12).color(theme.muted))
        .text_style(fonts::ui().font_size(12).color(theme.text))
        .decoration(Color::Transparent)
        .padding(LayoutSpacing::new().left(8).right(8).top(6))
        .on_changed(move |text: String| {
            on_changed_updater.set_state(move |state| {
                state.clone_url = text;
                state.status_error = None;
            });
        })
        .on_key(move |key: &NamedKey, _| {
            if matches!(key, NamedKey::Escape) {
                esc_updater.set_state(|state| state.toggle_clone());
                return true;
            }
            false
        });

    let start_updater = updater.clone();
    let clone_btn = Button::new()
        .no_decor()
        .on_press(move || {
            if busy {
                return;
            }
            let repo_url = url.trim().to_owned();
            if repo_url.is_empty() {
                start_updater.set_state(|state| {
                    state.status_error = Some("Enter a Git repository URL".to_owned());
                });
                return;
            }
            let Some(venus) = Venus::current() else {
                return;
            };
            let updater = start_updater.clone();
            venus.spawn(async move {
                let Ok(Some(picked)) = FilePicker::new()
                    .title("Choose Clone Destination")
                    .folder(true)
                    .pick_one()
                    .await
                else {
                    return;
                };
                let Some(parent) = picked.path().map(|p| p.to_path_buf()) else {
                    return;
                };
                let folder_name = repo_folder_name(&repo_url);
                let target = parent.join(&folder_name);
                updater.set_state(|state| {
                    state.clone_busy = true;
                    state.status_error = None;
                });
                let (tx, rx) = std::sync::mpsc::channel();
                let clone_target = target.clone();
                std::thread::spawn(move || {
                    let result = Command::new("git")
                        .args(["clone", &repo_url])
                        .arg(&clone_target)
                        .output();
                    let outcome = match result {
                        Ok(out) if out.status.success() => Ok(clone_target),
                        Ok(out) => Err(String::from_utf8_lossy(&out.stderr)
                            .trim()
                            .to_owned()),
                        Err(err) => Err(err.to_string()),
                    };
                    let _ = tx.send(outcome);
                });
                let sleeper = match Venus::current() {
                    Some(v) => v,
                    None => return,
                };
                loop {
                    match rx.try_recv() {
                        Ok(Ok(cloned)) => {
                            updater.set_state(|state| {
                                state.clone_busy = false;
                                state.clone_open = false;
                            });
                            opener.open(cloned);
                            break;
                        }
                        Ok(Err(msg)) => {
                            updater.set_state(move |state| {
                                state.clone_busy = false;
                                state.status_error = Some(if msg.is_empty() {
                                    "git clone failed".to_owned()
                                } else {
                                    msg
                                });
                            });
                            break;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            let _ = sleeper
                                .sleep(aimer::time::Duration::from_millis(50))
                                .await;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    }
                }
            });
        })
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.marker.darken(0.1)
            } else {
                theme.marker
            };
            Container::new()
                .padding(pad(6, 12, 6, 12))
                .decoration([BorderRadius::all(6).notype(), bg.notype()])
                .child(
                    Text::new(if busy { "Cloning\u{2026}" } else { "Clone" }).text_style(
                        fonts::ui()
                            .font_size(12)
                            .font_weight(FontWeight::Bold)
                            .color(Color::WHITE),
                    ),
                )
        });

    let mut rows: Vec<AnyWidget> = vec![
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .gaps(LayoutSpacing::all(8))
            .children([
                Expanded::new()
                    .child(
                        SizedBox::new().height(30).box_child(
                            Container::new()
                                .decoration(
                                    BoxDecoration::new()
                                        .background_color(theme.editor)
                                        .border_radius(6)
                                        .border(BoxBorder::all(
                                            BorderSlice::new()
                                                .color(theme.divider)
                                                .style(BorderStyle::Solid)
                                                .stroke(1.0),
                                        )),
                                )
                                .child(field),
                        ),
                    )
                    .boxed(),
                clone_btn.boxed(),
            ])
            .boxed(),
    ];

    if let Some(err) = error {
        rows.push(
            Text::new(err)
                .text_style(fonts::ui().font_size(11).color(theme.warning))
                .boxed(),
        );
    }

    Container::new()
        .padding(pad(10, 12, 10, 12))
        .decoration(
            BoxDecoration::new()
                .background_color(theme.bar)
                .border_radius(8)
                .border(BoxBorder::all(
                    BorderSlice::new()
                        .color(theme.divider)
                        .style(BorderStyle::Solid)
                        .stroke(1.0),
                )),
        )
        .child(
            Column::new()
                .gaps(LayoutSpacing::all(6))
                .children(rows),
        )
}

/// Extracts the destination directory name from a Git repository URL.
fn repo_folder_name(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    let tail = trimmed
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repository")
        .trim_end_matches(".git");
    if tail.is_empty() {
        "repository".to_owned()
    } else {
        tail.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_repo_folder_name_from_https_and_ssh_urls() {
        assert_eq!(
            repo_folder_name("https://github.com/Cottons29/aimer.git"),
            "aimer"
        );
        assert_eq!(
            repo_folder_name("git@github.com:Cottons29/Refractor.git"),
            "Refractor"
        );
        assert_eq!(repo_folder_name("https://example.com/org/proj/"), "proj");
    }
}
