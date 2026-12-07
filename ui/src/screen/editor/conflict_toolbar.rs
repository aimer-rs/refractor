//! Top toolbar and 3-column subheader for [`super::conflict_view::ConflictView`].

use std::path::Path;
use std::rc::Rc;

use aimer::input::button::Button;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow,
};
use aimer::{
    AnyWidget, BoxAlignment, Center, Color, Column, Container, Dimension, Expanded, FontWeight,
    Icons, ProviderHandle, Row, SizedBox, StaticSvg, Text, Widget, list,
};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::screen::editor::conflict_canvas::{MERGE_LEFT_GUTTER_WIDTH, MERGE_RIGHT_GUTTER_WIDTH};
use crate::screen::editor::diff_toolbar::{SUBHEADER_HEIGHT, TOOLBAR_HEIGHT};
use crate::theme::CodeTheme;
use refractor_workspace::workspace::Workspace;

const BTN_HEIGHT: u32 = 26;

/// Callbacks wired from [`super::conflict_view::ConflictView`] into the conflict toolbar.
#[derive(Clone)]
pub struct ConflictToolbarActions {
    pub on_prev_conflict: Rc<dyn Fn()>,
    pub on_next_conflict: Rc<dyn Fn()>,
    pub on_accept_non_conflicting: Rc<dyn Fn()>,
    pub on_accept_all_left: Rc<dyn Fn()>,
    pub on_accept_all_right: Rc<dyn Fn()>,
    pub on_jump_to_source: Rc<dyn Fn()>,
    pub on_apply: Rc<dyn Fn()>,
}

/// Top toolbar for the 3-pane merge conflict resolver.
pub fn conflict_toolbar(
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    file_index: usize,
    file_count: usize,
    unresolved_count: usize,
    total_conflicts: usize,
    actions: ConflictToolbarActions,
) -> impl Widget {
    let has_conflicts = total_conflicts > 0;
    let has_multi_files = file_count > 1;

    let prev_conflict = icon_btn(
        Icons::ARROW_UP,
        has_conflicts,
        theme,
        Rc::clone(&actions.on_prev_conflict),
    );
    let next_conflict = icon_btn(
        Icons::ARROW_DOWN,
        has_conflicts,
        theme,
        Rc::clone(&actions.on_next_conflict),
    );

    let (status_label, status_color, status_bg) = if unresolved_count > 0 {
        (
            if unresolved_count == 1 {
                "1 conflict left".to_string()
            } else {
                format!("{unresolved_count} conflicts left")
            },
            theme.error_line,
            theme.error_line.with_alpha(0.14),
        )
    } else {
        (
            "All conflicts resolved".to_string(),
            theme.success,
            theme.success.with_alpha(0.14),
        )
    };

    let status_pill = Container::new()
        .height(24)
        .padding(pad(0, 8, 0, 8))
        .decoration(
            BoxDecoration::new()
                .background_color(status_bg)
                .border_radius(BorderRadius::all(4)),
        )
        .child(
            Center::new().child(
                Text::new(status_label).text_style(
                    fonts::ui()
                        .font_size(11)
                        .font_weight(FontWeight::Bold)
                        .color(status_color)
                        .text_overflow(TextOverflow::Clip),
                ),
            ),
        );

    let jump_btn = icon_btn(
        Icons::FILE_CODE,
        true,
        theme,
        Rc::clone(&actions.on_jump_to_source),
    );

    let prev_file_store = store.clone();
    let prev_file = icon_btn(
        Icons::CHEVRON_LEFT,
        has_multi_files,
        theme,
        Rc::new(move || prev_file_store.update(|s| s.diff_step_file(-1))),
    );
    let next_file_store = store;
    let next_file = icon_btn(
        Icons::CHEVRON_RIGHT,
        has_multi_files,
        theme,
        Rc::new(move || next_file_store.update(|s| s.diff_step_file(1))),
    );

    let file_counter = Text::new(if file_count > 0 {
        format!("{} / {}", file_index + 1, file_count)
    } else {
        "0 / 0".to_string()
    })
    .text_style(
        fonts::ui()
            .font_size(11)
            .color(theme.muted)
            .text_overflow(TextOverflow::Clip),
    );

    let accept_non_conflicting = action_btn(
        "Non-Conflicting",
        theme,
        Rc::clone(&actions.on_accept_non_conflicting),
    );
    let accept_all_left = action_btn(
        "Accept All Left",
        theme,
        Rc::clone(&actions.on_accept_all_left),
    );
    let accept_all_right = action_btn(
        "Accept All Right",
        theme,
        Rc::clone(&actions.on_accept_all_right),
    );

    let apply_btn = {
        let on_apply = Rc::clone(&actions.on_apply);
        let fill = if unresolved_count == 0 {
            theme.marker.darken(0.20)
        } else {
            theme.marker.darken(0.35)
        };
        let hover_fill = theme.marker.darken(0.10);
        Button::new()
            .no_decor()
            .on_press(move || on_apply())
            .build(move |state| {
                let bg = if state.is_hovered { hover_fill } else { fill };
                Container::new()
                    .height(BTN_HEIGHT)
                    .padding(pad(0, 12, 0, 12))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(BorderRadius::all(5)),
                    )
                    .child(
                        Center::new().child(
                            Text::new("Apply").text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .font_weight(FontWeight::Bold)
                                    .color(Color::WHITE)
                                    .text_overflow(TextOverflow::Clip),
                            ),
                        ),
                    )
            })
    };

    Column::new().children([
        Container::new()
            .width(Dimension::Percent(100.0))
            .height(TOOLBAR_HEIGHT)
            .color(theme.bar)
            .padding(pad(0, 10, 0, 8))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(6))
                    .children(list![
                        prev_conflict,
                        next_conflict,
                        status_pill,
                        toolbar_sep(theme),
                        jump_btn,
                        toolbar_sep(theme),
                        prev_file,
                        file_counter,
                        next_file,
                        Expanded::new().child(SizedBox::new().width(1)),
                        accept_non_conflicting,
                        accept_all_left,
                        accept_all_right,
                        toolbar_sep(theme),
                        apply_btn,
                    ]),
            )
            .boxed(),
        rule::horizontal(theme.divider).boxed(),
    ])
}

/// 3-column revision header bar (`Ours` | `Result (Editable)` | `Theirs`).
pub fn conflict_subheader(
    theme: CodeTheme,
    rel_path: &Path,
    ours_label: &str,
    theirs_label: &str,
) -> impl Widget + use<> {
    let path_str = rel_path.to_string_lossy().into_owned();
    let ours_hdr = pane_header(ours_label.to_string(), Some(path_str), theme.info, theme);
    let center_hdr = pane_header(
        "Result".to_string(),
        Some("Editable".to_string()),
        theme.marker,
        theme,
    );
    let theirs_hdr = pane_header(theirs_label.to_string(), None, theme.success, theme);

    Column::new().children([
        Container::new()
            .width(Dimension::Percent(100.0))
            .height(SUBHEADER_HEIGHT)
            .color(theme.bar.blend(theme.editor, 0.35))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([
                        Expanded::new().child(ours_hdr).boxed(),
                        SizedBox::new()
                            .width(MERGE_LEFT_GUTTER_WIDTH)
                            .height(SUBHEADER_HEIGHT)
                            .boxed(),
                        Expanded::new().child(center_hdr).boxed(),
                        SizedBox::new()
                            .width(MERGE_RIGHT_GUTTER_WIDTH)
                            .height(SUBHEADER_HEIGHT)
                            .boxed(),
                        Expanded::new().child(theirs_hdr).boxed(),
                    ]),
            )
            .boxed(),
        rule::horizontal(theme.divider).boxed(),
    ])
}

fn pane_header(
    label: String,
    subtitle: Option<String>,
    accent: Color,
    theme: CodeTheme,
) -> AnyWidget {
    let mut items: Vec<AnyWidget> = vec![
        Text::new(label)
            .text_style(
                fonts::ui()
                    .font_size(11)
                    .font_weight(FontWeight::Bold)
                    .color(accent)
                    .text_overflow(TextOverflow::Clip),
            )
            .boxed(),
    ];
    if let Some(sub) = subtitle {
        items.push(
            Expanded::new()
                .child(
                    Text::new(sub).text_style(
                        fonts::ui()
                            .font_size(11)
                            .color(theme.muted)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
                )
                .boxed(),
        );
    }
    Container::new()
        .padding(pad(0, 10, 0, 12))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(8))
                .children(items),
        )
        .boxed()
}

fn icon_btn(
    glyph: &'static StaticSvg,
    enabled: bool,
    theme: CodeTheme,
    on_press: Rc<dyn Fn()>,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || {
            if enabled {
                on_press();
            }
        })
        .build(move |state| {
            let bg = if enabled && state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let fg = if enabled {
                theme.text
            } else {
                theme.muted.with_alpha(0.45)
            };
            Container::new()
                .width(BTN_HEIGHT)
                .height(BTN_HEIGHT)
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(BorderRadius::all(4)),
                )
                .child(Center::new().child(icon(glyph, 14, fg)))
        })
}

fn action_btn(label: &'static str, theme: CodeTheme, on_press: Rc<dyn Fn()>) -> impl Widget {
    let divider = theme.divider;
    let edge = move || {
        BorderSlice::new()
            .color(divider)
            .style(BorderStyle::Solid)
            .stroke(1.0)
    };
    Button::new()
        .no_decor()
        .on_press(move || on_press())
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            Container::new()
                .height(BTN_HEIGHT)
                .padding(pad(0, 8, 0, 8))
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(BorderRadius::all(4))
                        .border(
                            BoxBorder::new()
                                .top(edge())
                                .bottom(edge())
                                .left(edge())
                                .right(edge()),
                        ),
                )
                .child(
                    Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(theme.text)
                                .text_overflow(TextOverflow::Clip),
                        ),
                    ),
                )
        })
}

fn toolbar_sep(theme: CodeTheme) -> impl Widget {
    SizedBox::new().width(1).height(16).color(theme.divider)
}
