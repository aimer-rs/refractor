//! Right-hand detail pane for the Language Servers settings section: header bar, status pill,
//! tabbed editor (`General`, `Mappings`, `Configuration`), and the General & Configuration tabs.

use std::path::PathBuf;

use aimer::decoration::Decoration;
use aimer::input::TextEditingController;
use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::style::{BorderRadius, BorderSlice, BorderStyle, BoxBorder, FontWeight, LayoutSpacing};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, Color, Column, Container, Dimension, Expanded, Icons, ProviderHandle,
    Row, Scrollable, SizedBox, StateUpdater, StateView, Widget,
};
use refractor_base::settings::Settings;
use refractor_lsp::{ServerConfig, locate};
use refractor_workspace::workspace::Workspace;

use super::lsp_mappings::mappings_tab_body;
use super::lsp_section::{
    DetailTab, LspSettingsSectionState, ServerEntry, ServerOrigin, apply_settings_and_reload,
    code_style, divider_border, input_box, save_current_server, subtle_button,
};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;

pub(super) fn empty_detail_panel(theme: CodeTheme) -> impl Widget + use<> {
    Container::new()
        .padding(pad(28, 28, 28, 28))
        .child(
        Column::new()
            .gaps(LayoutSpacing::all(6))
            .children([
            Text::new("No language server selected")
                .text_style(
                    fonts::ui()
                        .font_size(14)
                        .font_weight(FontWeight::Bold)
                        .color(theme.text),
                )
                .boxed(),
            Text::new(
                "Choose a server from the list on the left, or click + Add to configure a new one.",
            )
            .text_style(
                fonts::ui()
                    .font_size(12)
                    .color(theme.text.with_alpha(0.62)),
            )
            .wrapped()
            .boxed(),
        ]),
    )
}

pub(super) fn detail_panel(
    this: &StateView<LspSettingsSectionState>,
    entry: Option<&ServerEntry>,
    existing_names: &[String],
    updater: StateUpdater<LspSettingsSectionState>,
    settings_store: ProviderHandle<Settings>,
    workspace_store: ProviderHandle<Workspace>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let is_draft = entry.is_none();
    let active_tab = this.tab;

    let heading_text = entry
        .map(|e| e.config.id.clone())
        .unwrap_or_else(|| "New Language Server".to_owned());

    // Save / Add button callback.
    let on_save = {
        let original_id = entry.map(|e| e.config.id.clone());
        let existing_names = existing_names.to_vec();
        let name_ctrl = this.name.clone();
        let cmd_ctrl = this.command.clone();
        let args_ctrl = this.args.clone();
        let section_ctrl = this.section.clone();
        let json_ctrl = this.config_json.clone();
        let mappings = this.mappings.clone();
        let selected_mapping = this.selected_mapping;
        let map_pat_ctrl = this.mapping_pattern.clone();
        let map_lang_ctrl = this.mapping_lang.clone();
        let updater = updater.clone();
        let settings_store = settings_store;
        let workspace_store = workspace_store;
        move || {
            save_current_server(
                original_id.as_deref(),
                is_draft,
                &existing_names,
                &name_ctrl,
                &cmd_ctrl,
                &args_ctrl,
                &section_ctrl,
                &json_ctrl,
                mappings.clone(),
                selected_mapping,
                &map_pat_ctrl,
                &map_lang_ctrl,
                &updater,
                &settings_store,
                &workspace_store,
            );
        }
    };

    let mut action_buttons: Vec<AnyWidget> = Vec::new();

    // Reset button for modified built-in servers.
    if let Some(e) = entry
        && e.origin == ServerOrigin::ModifiedBuiltin
    {
        let target_id = e.config.id.clone();
        let settings_store = settings_store;
        let workspace_store = workspace_store;
        let updater = updater.clone();
        action_buttons.push(
            subtle_button(
                move |_| {
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(5))
                        .children([
                            icon(Icons::REFRESH_CCW, 12, theme.text.with_alpha(0.8)).boxed(),
                            Text::new("Reset")
                                .text_style(
                                    fonts::ui()
                                        .font_size(12)
                                        .color(theme.text.with_alpha(0.85)),
                                )
                                .boxed(),
                        ])
                        .boxed()
                },
                Some(divider_border(theme)),
                theme,
                move || {
                    let id = target_id.clone();
                    apply_settings_and_reload(&settings_store, &workspace_store, move |settings| {
                        settings.remove_lsp_server(&id);
                    });
                    updater.set_state(|state| {
                        state.loaded_id = None;
                        state.error = None;
                        state.notice = Some("Restored built-in default.".to_owned());
                    });
                },
            )
            .boxed(),
        );
    }

    // Cancel (for draft) or Disable / Remove (for saved servers).
    if is_draft {
        let updater = updater.clone();
        action_buttons.push(
            subtle_button(
                move |_| {
                    Text::new("Cancel")
                        .text_style(
                            fonts::ui()
                                .font_size(12)
                                .color(theme.text.with_alpha(0.8)),
                        )
                        .boxed()
                },
                Some(divider_border(theme)),
                theme,
                move || {
                    updater.set_state(|state| {
                        state.is_draft = false;
                        state.loaded_id = None;
                        state.error = None;
                        state.notice = None;
                    });
                },
            )
            .boxed(),
        );
    } else if let Some(e) = entry {
        let target_id = e.config.id.clone();
        let label = match e.origin {
            ServerOrigin::Custom => "Remove",
            ServerOrigin::Builtin | ServerOrigin::ModifiedBuiltin => "Disable",
        };
        let settings_store = settings_store;
        let workspace_store = workspace_store;
        let updater = updater.clone();
        action_buttons.push(
            subtle_button(
                move |_| {
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(5))
                        .children([
                            icon(Icons::X, 12, theme.warning).boxed(),
                            Text::new(label)
                                .text_style(fonts::ui().font_size(12).color(theme.warning))
                                .boxed(),
                        ])
                        .boxed()
                },
                Some(divider_border(theme)),
                theme,
                move || {
                    let name = target_id.clone();
                    apply_settings_and_reload(&settings_store, &workspace_store, move |settings| {
                        let removed_custom = settings.remove_lsp_server(&name);
                        if !removed_custom
                            || ServerConfig::defaults()
                                .iter()
                                .any(|d| d.id.eq_ignore_ascii_case(&name))
                        {
                            settings.disable_lsp_server(&name);
                        }
                    });
                    updater.set_state(|state| {
                        state.selected_id = None;
                        state.loaded_id = None;
                        state.error = None;
                        state.notice = None;
                    });
                },
            )
            .boxed(),
        );
    }

    // Primary Save / Add Server button styled consistently with Refractor's translucent pink chrome.
    let primary_label = if is_draft { "Add Server" } else { "Save" };
    action_buttons.push(
        Button::new()
            .no_decor()
            .on_press(on_save)
            .build(move |state| {
                let bg = if state.is_hovered {
                    theme.marker.with_alpha(0.36)
                } else {
                    theme.marker.with_alpha(0.24)
                };
                let border = BoxBorder::all(
                    BorderSlice::new()
                        .color(theme.marker.with_alpha(0.45))
                        .style(BorderStyle::Solid)
                        .stroke(1.0),
                );
                Container::new()
                    .padding(pad(5, 11, 5, 10))
                    .decoration([BorderRadius::all(6).notype(), bg.notype(), border.notype()])
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(5))
                            .children([
                                icon(Icons::CHECK, 12, theme.text).boxed(),
                                Text::new(primary_label)
                                    .text_style(fonts::ui().font_size(12).color(theme.text))
                                    .boxed(),
                            ]),
                    )
            })
            .boxed(),
    );

    let header = Container::new()
        .padding(pad(14, 20, 14, 20))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(12))
                .children([
                    Expanded::new()
                        .child(
                            Text::new(heading_text).text_style(
                                fonts::ui()
                                    .font_size(15)
                                    .font_weight(FontWeight::Bold)
                                    .color(theme.text),
                            ),
                        )
                        .boxed(),
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(6))
                        .children(action_buttons)
                        .boxed(),
                ]),
        );

    // Tab strip styled consistently with Refractor's editor tab bar.
    let mapping_count = this.mappings.len();
    let mut tab_items: Vec<AnyWidget> = Vec::new();
    for (idx, &tab) in DetailTab::ALL.iter().enumerate() {
        if idx > 0 {
            tab_items.push(
                SizedBox::new()
                    .width(1)
                    .height(34)
                    .box_child(
                        Container::new()
                            .color(theme.divider)
                            .child(aimer::ZeroSizedBox),
                    )
                    .boxed(),
            );
        }
        let selected = tab == active_tab;
        let updater = updater.clone();
        tab_items.push(
            tab_button(tab.label(mapping_count), selected, theme, move || {
                updater.set_state(move |state| {
                    state.commit_active_mapping_edit();
                    state.tab = tab;
                });
            })
            .boxed(),
        );
    }

    let tab_bar = Column::new().children([
        rule::horizontal(theme.divider).boxed(),
        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(34)
            .box_child(
                Container::new().color(theme.bar).child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .children(tab_items),
                ),
            )
            .boxed(),
        rule::horizontal(theme.divider).boxed(),
    ]);

    let body: AnyWidget = match active_tab {
        DetailTab::General => general_tab_body(this, entry, theme).boxed(),
        DetailTab::Mappings => mappings_tab_body(this, updater, theme).boxed(),
        DetailTab::Configuration => configuration_tab_body(this, theme).boxed(),
    };

    let mut rows: Vec<AnyWidget> = vec![header.boxed(), tab_bar.boxed()];
    if let Some(error) = &this.error {
        rows.push(feedback_banner(error.clone(), Icons::CIRCLE_ALERT, theme.error_line).boxed());
    } else if let Some(notice) = &this.notice {
        rows.push(feedback_banner(notice.clone(), Icons::CHECK, theme.success).boxed());
    }
    rows.push(Expanded::new().child(body).boxed());

    Column::new().children(rows)
}

fn feedback_banner(
    message: String,
    svg: &'static aimer::svg::StaticSvg,
    color: Color,
) -> impl Widget + use<> {
    Container::new()
        .padding(pad(10, 20, 0, 20))
        .child(
            Container::new()
                .padding(pad(8, 12, 8, 12))
                .decoration([
                    BorderRadius::all(6).notype(),
                    color.with_alpha(0.12).notype(),
                    BoxBorder::all(
                        BorderSlice::new()
                            .color(color.with_alpha(0.35))
                            .style(BorderStyle::Solid)
                            .stroke(1.0),
                    )
                    .notype(),
                ])
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(8))
                        .children([
                            icon(svg, 13, color).boxed(),
                            Expanded::new()
                                .child(
                                    Text::new(message)
                                        .text_style(fonts::ui().font_size(11).color(color))
                                        .wrapped(),
                                )
                                .boxed(),
                        ]),
                ),
        )
}

fn tab_button(
    label: String,
    selected: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if selected {
                theme.marker.blend(theme.bar, 0.9)
            } else if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let fg = if selected {
                theme.text
            } else if state.is_hovered {
                theme.text.with_alpha(0.9)
            } else {
                theme.text.with_alpha(0.62)
            };
            let underline = if selected {
                theme.marker
            } else {
                Color::Transparent
            };
            let border = BoxBorder::new().bottom(
                BorderSlice::new()
                    .color(underline)
                    .style(BorderStyle::Solid)
                    .stroke(2.0),
            );
            Container::new()
                .padding(pad(8, 16, 8, 16))
                .decoration([bg.notype(), border.notype()])
                .child(Text::new(label.clone()).text_style(fonts::ui().font_size(12).color(fg)))
        })
}

fn general_tab_body(
    this: &StateView<LspSettingsSectionState>,
    entry: Option<&ServerEntry>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let command_text = this.command.value().text().trim().to_owned();
    let resolved = if let Some(e) = entry
        && e.config.program.trim() == command_text
    {
        e.resolved_path.clone()
    } else if !command_text.is_empty() {
        let path_env = std::env::var_os("PATH");
        let home = std::env::var_os("HOME").map(PathBuf::from);
        locate::find(&command_text, path_env, home.as_deref())
    } else {
        None
    };

    let (status_text, status_color) = match resolved {
        Some(path) => (
            format!("Resolved executable: {}", path.display()),
            theme.success,
        ),
        None if command_text.is_empty() => (
            "Enter an executable name or full path, then click Save.".to_owned(),
            theme.text.with_alpha(0.55),
        ),
        None => (
            format!("Executable \"{command_text}\" was not found in PATH."),
            theme.warning,
        ),
    };

    Container::new().padding(pad(18, 20, 20, 20)).child(
        Scrollable::new().child(
            Column::new().gaps(LayoutSpacing::all(16)).children([
                labeled_field(
                    "Name",
                    "Display name and unique identifier for this server.",
                    this.name.clone(),
                    theme,
                    false,
                )
                .boxed(),
                Column::new()
                    .gaps(LayoutSpacing::all(6))
                    .children([
                        labeled_field(
                            "Executable",
                            "Program name on PATH or absolute path (e.g. rust-analyzer, pyright-langserver).",
                            this.command.clone(),
                            theme,
                            true,
                        )
                        .boxed(),
                        Text::new(status_text)
                            .text_style(fonts::ui().font_size(11).color(status_color))
                            .wrapped()
                            .boxed(),
                    ])
                    .boxed(),
                labeled_field(
                    "Arguments",
                    "Optional space-separated command-line flags (e.g. --stdio).",
                    this.args.clone(),
                    theme,
                    true,
                )
                .boxed(),
            ]),
        ),
    )
}

fn configuration_tab_body(
    this: &StateView<LspSettingsSectionState>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let json_raw = this
        .config_json
        .value()
        .text()
        .trim()
        .to_owned();
    let (json_status, json_color) = if json_raw.is_empty() {
        (
            "Leave empty to use the server's default settings.".to_owned(),
            theme.text.with_alpha(0.55),
        )
    } else {
        match serde_json::from_str::<serde_json::Value>(&json_raw) {
            Ok(_) => ("Valid JSON.".to_owned(), theme.success),
            Err(err) => (format!("Invalid JSON: {err}"), theme.error_line),
        }
    };

    Container::new().padding(pad(18, 20, 20, 20)).child(
        Scrollable::new().child(
            Column::new().gaps(LayoutSpacing::all(16)).children([
                labeled_field(
                    "Configuration section",
                    "Section name answered on workspace/configuration (e.g. rust-analyzer, python, gopls).",
                    this.section.clone(),
                    theme,
                    true,
                )
                .boxed(),
                Column::new()
                    .gaps(LayoutSpacing::all(6))
                    .children([
                        Text::new("Settings (JSON)")
                            .text_style(
                                fonts::ui()
                                    .font_size(12)
                                    .font_weight(FontWeight::Bold)
                                    .color(theme.text),
                            )
                            .boxed(),
                        Text::new("Optional JSON object sent as initializationOptions and workspace/configuration.")
                            .text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .color(theme.text.with_alpha(0.6)),
                            )
                            .wrapped()
                            .boxed(),
                        SizedBox::new()
                            .width(Dimension::Percent(100.0))
                            .height(176)
                            .box_child(
                                Container::new()
                                    .decoration([
                                        BorderRadius::all(6).notype(),
                                        theme.sidebar.notype(),
                                        divider_border(theme).notype(),
                                    ])
                                    .child(
                                        TextField::new()
                                            .controller(this.config_json.clone())
                                            .text_style(code_style(12, theme.text))
                                            .decoration(Color::Transparent)
                                            .padding(LayoutSpacing::new().left(10).right(10).top(8)),
                                    ),
                            )
                            .boxed(),
                        Text::new(json_status)
                            .text_style(fonts::ui().font_size(11).color(json_color))
                            .wrapped()
                            .boxed(),
                    ])
                    .boxed(),
            ]),
        ),
    )
}

fn labeled_field(
    label: &'static str,
    hint: &'static str,
    controller: TextEditingController,
    theme: CodeTheme,
    monospace: bool,
) -> impl Widget + use<> {
    Column::new()
        .gaps(LayoutSpacing::all(5))
        .children([
            Text::new(label)
                .text_style(
                    fonts::ui()
                        .font_size(12)
                        .font_weight(FontWeight::Bold)
                        .color(theme.text),
                )
                .boxed(),
            Text::new(hint)
                .text_style(
                    fonts::ui()
                        .font_size(11)
                        .color(theme.text.with_alpha(0.6)),
                )
                .wrapped()
                .boxed(),
            input_box(controller, theme, monospace).boxed(),
        ])
}
