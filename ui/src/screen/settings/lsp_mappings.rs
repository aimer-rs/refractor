//! File pattern -> LSP `languageId` mappings table for the Language Servers settings section.

use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::style::{BorderRadius, FontWeight, LayoutSpacing};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, Color, Column, Container, Expanded, Icons, Row, Scrollable, SizedBox,
    StateUpdater, StateView, Widget, ZeroSizedBox,
};
use refractor_base::settings::FilePatternMapping;

use super::lsp_section::{LspSettingsSectionState, code_style, divider_border, subtle_button};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;

/// Width of the trailing per-row delete button column in logical pixels.
const ACTION_COL_WIDTH: u32 = 34;

pub(super) fn mappings_tab_body(
    this: &StateView<LspSettingsSectionState>,
    updater: StateUpdater<LspSettingsSectionState>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let add_mapping_btn = {
        let updater = updater.clone();
        subtle_button(
            move |_| {
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(5))
                    .children([
                        icon(Icons::PLUS, 12, theme.marker).boxed(),
                        Text::new("Add pattern")
                            .text_style(fonts::ui().font_size(11).color(theme.text))
                            .boxed(),
                    ])
                    .boxed()
            },
            Some(divider_border(theme)),
            theme,
            move || {
                updater.set_state(|state| {
                    state.commit_active_mapping_edit();
                    state.mappings.push(FilePatternMapping {
                        pattern: "*.ext".to_owned(),
                        language_id: "plaintext".to_owned(),
                    });
                    let new_idx = state.mappings.len() - 1;
                    state.select_mapping_row(Some(new_idx));
                });
            },
        )
    };

    let intro_row = Row::new()
        .vertical_alignment(BoxAlignment::Center)
        .gaps(LayoutSpacing::all(12))
        .children([
            Expanded::new()
                .child(
                    Column::new()
                        .gaps(LayoutSpacing::all(2))
                        .children([
                        Text::new("File associations")
                            .text_style(
                                fonts::ui()
                                    .font_size(12)
                                    .font_weight(FontWeight::Bold)
                                    .color(theme.text),
                            )
                            .boxed(),
                        Text::new(
                            "Click any row to edit its file pattern (e.g. *.rs) or LSP languageId.",
                        )
                        .text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(theme.text.with_alpha(0.6)),
                        )
                        .wrapped()
                        .boxed(),
                    ]),
                )
                .boxed(),
            add_mapping_btn.boxed(),
        ]);

    let table_header = Column::new().children([
        Container::new()
            .color(theme.bar)
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([
                        Expanded::new()
                            .child(
                                Container::new()
                                    .padding(pad(7, 10, 7, 10))
                                    .child(
                                        Text::new("File Pattern").text_style(
                                            fonts::ui()
                                                .font_size(11)
                                                .font_weight(FontWeight::Bold)
                                                .color(theme.text.with_alpha(0.75)),
                                        ),
                                    ),
                            )
                            .boxed(),
                        col_divider(28, theme).boxed(),
                        Expanded::new()
                            .child(
                                Container::new()
                                    .padding(pad(7, 10, 7, 10))
                                    .child(
                                        Text::new("Language ID").text_style(
                                            fonts::ui()
                                                .font_size(11)
                                                .font_weight(FontWeight::Bold)
                                                .color(theme.text.with_alpha(0.75)),
                                        ),
                                    ),
                            )
                            .boxed(),
                        col_divider(28, theme).boxed(),
                        SizedBox::new()
                            .width(ACTION_COL_WIDTH)
                            .height(28)
                            .box_child(ZeroSizedBox)
                            .boxed(),
                    ]),
            )
            .boxed(),
        rule::horizontal(theme.divider).boxed(),
    ]);

    let table_body: AnyWidget = if this.mappings.is_empty() {
        Container::new()
            .padding(pad(20, 14, 20, 14))
            .child(
                Text::new("No file patterns configured yet. Click + Add pattern to associate files with this server.")
                    .text_style(fonts::ui().font_size(11).color(theme.text.with_alpha(0.55)))
                    .wrapped(),
            )
            .boxed()
    } else {
        let rows: Vec<AnyWidget> = this
            .mappings
            .iter()
            .enumerate()
            .map(|(idx, row)| mapping_row(this, idx, row, updater.clone(), theme).boxed())
            .collect();
        Scrollable::new()
            .child(Column::new().children(rows))
            .boxed()
    };

    let table_box = Container::new()
        .decoration([
            BorderRadius::all(6).notype(),
            theme.editor.notype(),
            divider_border(theme).notype(),
        ])
        .child(Column::new().children([
            table_header.boxed(),
            Expanded::new().child(table_body).boxed(),
        ]));

    Container::new()
        .padding(pad(18, 20, 20, 20))
        .child(
            Column::new()
                .gaps(LayoutSpacing::all(12))
                .children([intro_row.boxed(), Expanded::new().child(table_box).boxed()]),
        )
}

fn mapping_row(
    this: &StateView<LspSettingsSectionState>,
    idx: usize,
    row: &FilePatternMapping,
    updater: StateUpdater<LspSettingsSectionState>,
    theme: CodeTheme,
) -> impl Widget + use<> {
    let is_selected = this.selected_mapping == Some(idx);
    let remove_btn = {
        let updater = updater.clone();
        Button::new()
            .no_decor()
            .on_press(move || {
                updater.set_state(move |state| {
                    state.commit_active_mapping_edit();
                    if idx < state.mappings.len() {
                        state.mappings.remove(idx);
                        let next = match state.selected_mapping {
                            Some(sel) if sel == idx => None,
                            Some(sel) if sel > idx => Some(sel - 1),
                            other => other,
                        };
                        state.select_mapping_row(next);
                    }
                });
            })
            .build(move |state| {
                let fg = if state.is_hovered {
                    theme.warning
                } else {
                    theme.text.with_alpha(0.45)
                };
                SizedBox::new()
                    .width(ACTION_COL_WIDTH)
                    .height(30)
                    .box_child(
                        Container::new()
                            .padding(pad(8, 10, 8, 10))
                            .child(icon(Icons::X, 12, fg)),
                    )
            })
    };

    let row_content: AnyWidget = if is_selected {
        let pat_ctrl = this.mapping_pattern.clone();
        let lang_ctrl = this.mapping_lang.clone();
        Container::new()
            .color(theme.marker.with_alpha(0.12))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([
                        Expanded::new()
                            .child(
                                SizedBox::new().height(30).box_child(
                                    TextField::new()
                                        .controller(pat_ctrl)
                                        .text_style(code_style(12, theme.text))
                                        .decoration(Color::Transparent)
                                        .padding(LayoutSpacing::new().left(10).right(10).top(6)),
                                ),
                            )
                            .boxed(),
                        col_divider(30, theme).boxed(),
                        Expanded::new()
                            .child(
                                SizedBox::new().height(30).box_child(
                                    TextField::new()
                                        .controller(lang_ctrl)
                                        .text_style(code_style(12, theme.text))
                                        .decoration(Color::Transparent)
                                        .padding(LayoutSpacing::new().left(10).right(10).top(6)),
                                ),
                            )
                            .boxed(),
                        col_divider(30, theme).boxed(),
                        remove_btn.boxed(),
                    ]),
            )
            .boxed()
    } else {
        let pattern = row.pattern.clone();
        let lang_id = row.language_id.clone();
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children([
                Expanded::new()
                    .child(
                        Button::new()
                            .no_decor()
                            .on_press(move || {
                                updater.set_state(move |state| {
                                    state.commit_active_mapping_edit();
                                    state.select_mapping_row(Some(idx));
                                });
                            })
                            .build(move |state| {
                                let bg = if state.is_hovered {
                                    theme.hover
                                } else {
                                    Color::Transparent
                                };
                                Container::new().color(bg).child(
                                    Row::new()
                                        .vertical_alignment(BoxAlignment::Center)
                                        .children([
                                            Expanded::new()
                                                .child(
                                                    Container::new()
                                                        .padding(pad(6, 10, 6, 10))
                                                        .child(
                                                            Text::new(pattern.clone()).text_style(
                                                                code_style(12, theme.text),
                                                            ),
                                                        ),
                                                )
                                                .boxed(),
                                            col_divider(30, theme).boxed(),
                                            Expanded::new()
                                                .child(
                                                    Container::new()
                                                        .padding(pad(6, 10, 6, 10))
                                                        .child(
                                                            Text::new(lang_id.clone()).text_style(
                                                                code_style(12, theme.text),
                                                            ),
                                                        ),
                                                )
                                                .boxed(),
                                        ]),
                                )
                            }),
                    )
                    .boxed(),
                col_divider(30, theme).boxed(),
                remove_btn.boxed(),
            ])
            .boxed()
    };

    Column::new().children([row_content, rule::horizontal(theme.divider).boxed()])
}

fn col_divider(height: u32, theme: CodeTheme) -> impl Widget + use<> {
    SizedBox::new()
        .width(1)
        .height(height)
        .box_child(
            Container::new()
                .color(theme.divider)
                .child(ZeroSizedBox),
        )
}
