//! Left-hand server list panel for the Language Servers settings section.

use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{BorderRadius, FontWeight, LayoutSpacing};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, Color, Column, Container, Dimension, Expanded, Icons, ProviderHandle,
    Row, Scrollable, SizedBox, StateUpdater, Widget,
};
use refractor_base::settings::Settings;
use refractor_workspace::workspace::Workspace;

use super::lsp_section::{
    LspSettingsSectionState, ServerEntry, ServerOrigin, apply_settings_and_reload, divider_border,
};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;

/// Width of the left server list column in logical pixels.
const LIST_WIDTH: u32 = 252;

pub(super) fn server_list_panel(
    entries: &[ServerEntry],
    is_draft: bool,
    selected_id: Option<&str>,
    disabled_count: usize,
    updater: StateUpdater<LspSettingsSectionState>,
    settings_store: ProviderHandle<Settings>,
    workspace_store: ProviderHandle<Workspace>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let existing_names: Vec<String> = entries
        .iter()
        .map(|e| e.config.id.clone())
        .collect();
    let add_btn = {
        let updater = updater.clone();
        Button::new()
            .no_decor()
            .on_press(move || {
                let names = existing_names.clone();
                updater.set_state(move |state| {
                    state.start_draft(&names);
                });
            })
            .build(move |state| {
                let bg = if state.is_hovered {
                    theme.hover
                } else {
                    Color::Transparent
                };
                Container::new()
                    .padding(pad(4, 9, 4, 8))
                    .decoration([
                        BorderRadius::all(5).notype(),
                        bg.notype(),
                        divider_border(theme).notype(),
                    ])
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(4))
                            .children([
                                icon(Icons::PLUS, 12, theme.text.with_alpha(0.85)).boxed(),
                                Text::new("Add")
                                    .text_style(fonts::ui().font_size(11).color(theme.text))
                                    .boxed(),
                            ]),
                    )
            })
    };

    let header = Container::new()
        .color(theme.bar)
        .padding(pad(10, 12, 10, 14))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .children([
                    Expanded::new()
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(6))
                                .children([
                                    Text::new("Servers")
                                        .text_style(
                                            fonts::ui()
                                                .font_size(12)
                                                .font_weight(FontWeight::Bold)
                                                .color(theme.text),
                                        )
                                        .boxed(),
                                    Container::new()
                                        .padding(pad(1, 6, 1, 6))
                                        .decoration([
                                            BorderRadius::all(10).notype(),
                                            theme.divider.notype(),
                                        ])
                                        .child(
                                            Text::new(entries.len().to_string()).text_style(
                                                fonts::ui()
                                                    .font_size(10)
                                                    .color(theme.text.with_alpha(0.75)),
                                            ),
                                        )
                                        .boxed(),
                                ]),
                        )
                        .boxed(),
                    add_btn.boxed(),
                ]),
        );

    let mut items: Vec<AnyWidget> = Vec::with_capacity(entries.len() + usize::from(is_draft));
    if is_draft {
        items.push(draft_row(theme).boxed());
    }
    for entry in entries {
        let is_selected =
            !is_draft && selected_id.is_some_and(|id| id.eq_ignore_ascii_case(&entry.config.id));
        items.push(server_row(entry, is_selected, updater.clone(), theme).boxed());
    }

    let mut panel_children: Vec<AnyWidget> = vec![
        header.boxed(),
        rule::horizontal(theme.divider).boxed(),
        Expanded::new()
            .child(
                Container::new().padding(pad(8, 8, 8, 8)).child(
                    Scrollable::new().child(
                        Column::new()
                            .gaps(LayoutSpacing::all(3))
                            .children(items),
                    ),
                ),
            )
            .boxed(),
    ];

    if disabled_count > 0 {
        let label = format!("Restore defaults ({disabled_count})");
        panel_children.push(rule::horizontal(theme.divider).boxed());
        panel_children.push(
            Container::new()
                .padding(pad(8, 10, 10, 10))
                .child(
                    Button::new()
                        .no_decor()
                        .on_press(move || {
                            apply_settings_and_reload(
                                &settings_store,
                                &workspace_store,
                                |settings| settings.restore_builtin_lsp_servers(),
                            );
                        })
                        .build(move |state| {
                            let bg = if state.is_hovered {
                                theme.hover
                            } else {
                                Color::Transparent
                            };
                            SizedBox::new()
                                .width(Dimension::Percent(100.0))
                                .box_child(
                                    Container::new()
                                        .padding(pad(6, 10, 6, 10))
                                        .decoration([
                                            BorderRadius::all(6).notype(),
                                            bg.notype(),
                                            divider_border(theme).notype(),
                                        ])
                                        .child(
                                            Row::new()
                                                .vertical_alignment(BoxAlignment::Center)
                                                .gaps(LayoutSpacing::all(6))
                                                .children([
                                                    icon(Icons::REFRESH_CW, 11, theme.marker)
                                                        .boxed(),
                                                    Text::new(label.clone())
                                                        .text_style(
                                                            fonts::ui()
                                                                .font_size(11)
                                                                .color(theme.text.with_alpha(0.8)),
                                                        )
                                                        .boxed(),
                                                ]),
                                        ),
                                )
                        }),
                )
                .boxed(),
        );
    }

    SizedBox::new()
        .width(LIST_WIDTH)
        .height(Dimension::Percent(100.0))
        .box_child(
            Container::new()
                .color(theme.editor)
                .child(Column::new().children(panel_children)),
        )
}

fn draft_row(theme: CodeTheme) -> impl Widget + use<> {
    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .box_child(
            Container::new()
                .padding(pad(8, 10, 8, 10))
                .decoration([
                    BorderRadius::all(6).notype(),
                    theme.marker.with_alpha(0.22).notype(),
                ])
                .child(
                    Column::new()
                        .gaps(LayoutSpacing::all(2))
                        .children([
                            Text::new("New Language Server")
                                .text_style(
                                    fonts::ui()
                                        .font_size(12)
                                        .font_weight(FontWeight::Bold)
                                        .color(theme.text),
                                )
                                .boxed(),
                            Text::new("Unsaved draft")
                                .text_style(fonts::ui().font_size(10).color(theme.marker))
                                .boxed(),
                        ]),
                ),
        )
}

fn server_row(
    entry: &ServerEntry,
    is_selected: bool,
    updater: StateUpdater<LspSettingsSectionState>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let cfg_clone = entry.config.clone();
    let label = entry.config.id.clone();
    let subtitle = format_patterns_summary(&entry.config.extensions);
    let origin = entry.origin;

    Button::new()
        .no_decor()
        .on_press(move || {
            let next = cfg_clone.clone();
            updater.set_state(move |state| {
                state.selected_id = Some(next.id.clone());
                state.load_from_config(&next);
            });
        })
        .build(move |state| {
            let bg = if is_selected {
                theme.marker.with_alpha(0.24)
            } else if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let title_color = if is_selected {
                theme.text
            } else {
                theme.text.with_alpha(0.88)
            };

            let mut top_row: Vec<AnyWidget> = vec![
                Expanded::new()
                    .child(
                        Text::new(label.clone()).text_style(
                            fonts::ui()
                                .font_size(12)
                                .font_weight(if is_selected {
                                    FontWeight::Bold
                                } else {
                                    FontWeight::Normal
                                })
                                .color(title_color),
                        ),
                    )
                    .boxed(),
            ];
            if let Some((badge_text, badge_color)) = origin_badge(origin, theme) {
                top_row.push(
                    Container::new()
                        .padding(pad(1, 5, 1, 5))
                        .decoration([
                            BorderRadius::all(4).notype(),
                            badge_color.with_alpha(0.16).notype(),
                        ])
                        .child(
                            Text::new(badge_text)
                                .text_style(fonts::ui().font_size(9).color(badge_color)),
                        )
                        .boxed(),
                );
            }

            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .box_child(
                    Container::new()
                        .padding(pad(8, 10, 8, 10))
                        .decoration([BorderRadius::all(6).notype(), bg.notype()])
                        .child(
                            Column::new()
                                .gaps(LayoutSpacing::all(2))
                                .children([
                                    Row::new()
                                        .vertical_alignment(BoxAlignment::Center)
                                        .gaps(LayoutSpacing::all(6))
                                        .children(top_row)
                                        .boxed(),
                                    Text::new(subtitle.clone())
                                        .text_style(
                                            fonts::ui()
                                                .font_size(10)
                                                .color(theme.text.with_alpha(0.52)),
                                        )
                                        .boxed(),
                                ]),
                        ),
                )
        })
}

fn origin_badge(origin: ServerOrigin, theme: CodeTheme) -> Option<(&'static str, Color)> {
    match origin {
        ServerOrigin::Builtin => None,
        ServerOrigin::ModifiedBuiltin => Some(("Edited", theme.caution)),
        ServerOrigin::Custom => Some(("Custom", theme.marker)),
    }
}

fn format_patterns_summary(extensions: &[String]) -> String {
    if extensions.is_empty() {
        return "No file patterns".to_owned();
    }
    const MAX_SHOWN: usize = 3;
    let shown: Vec<String> = extensions
        .iter()
        .take(MAX_SHOWN)
        .map(|ext| format!("*.{ext}"))
        .collect();
    if extensions.len() > MAX_SHOWN {
        format!("{} +{}", shown.join(", "), extensions.len() - MAX_SHOWN)
    } else {
        shown.join(", ")
    }
}
