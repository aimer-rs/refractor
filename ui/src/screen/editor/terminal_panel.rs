//! Standalone resizable terminal panel under the editor, with an editor-style tab bar for
//! switching between, creating, and closing multiple terminal sessions.

use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow,
    Theme,
};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded, Icons,
    ProviderContext, ProviderHandle, Row, ScrollAxis, ScrollBehavior, Scrollable, SizedBox,
    StatelessWidget, Widget,
};

use super::terminal_pane::TerminalPane;
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_workspace::workspace::Workspace;

/// Standalone bottom panel hosting multiple terminal sessions in a compact editor-style tab bar.
#[derive(Clone, StatelessWidget)]
pub struct TerminalPanel;

impl TerminalPanel {
    /// Height of the terminal tab strip, compact relative to the top editor tab bar.
    const TAB_HEIGHT: u32 = 28;
    /// Initial height and resize bounds for the terminal panel, in logical pixels.
    pub const PANEL_HEIGHT: f32 = 240.0;
    pub const PANEL_MIN: f32 = 100.0;
    pub const PANEL_MAX: f32 = 640.0;
    /// Maximum characters shown in a terminal tab title before ellipsis truncation.
    const TITLE_MAX_CHARS: usize = 22;
}

impl StatelessWidget for TerminalPanel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let tabs = ctx.select::<Workspace, Vec<(u64, String)>>(|space| {
            space
                .terminals()
                .iter()
                .map(|tab| (tab.id, tab.title.clone()))
                .collect()
        });
        let active_id = ctx.select::<Workspace, Option<u64>>(|space| space.active_terminal_id());

        let mut tab_widgets: Vec<aimer::AnyWidget> = tabs
            .into_iter()
            .map(|(id, title)| terminal_tab(id, title, active_id == Some(id), theme, store).boxed())
            .collect();
        tab_widgets.push(new_terminal_button(store, theme).boxed());

        let tab_bar = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Self::TAB_HEIGHT)
            .box_child(
                Container::new().color(theme.bar).child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .children([
                            Expanded::new()
                                .child(
                                    Scrollable::new()
                                        .axis(ScrollAxis::Horizontal)
                                        .horizontal_scroll_bar(None)
                                        .scroll_behavior(ScrollBehavior::no_bounce())
                                        .child(Row::new().children(tab_widgets)),
                                )
                                .boxed(),
                            Container::new()
                                .padding(pad(0, 8, 0, 4))
                                .child(close_panel_button(store, theme))
                                .boxed(),
                        ]),
                ),
            );

        Container::new()
            .color(theme.editor)
            .child(Column::new().children([
                rule::horizontal(theme.divider).boxed(),
                tab_bar.boxed(),
                rule::horizontal(theme.divider).boxed(),
                Expanded::new().child(TerminalPane).boxed(),
            ]))
    }
}

/// One terminal session tab styled identically to the editor tabs (`src/ui/screen/editor/tab.rs`):
/// `theme.bar` base, `theme.marker.blend(theme.bar, 0.9)` + `2px` `theme.marker` bottom border
/// when active, leading terminal icon, close button, and a right-hand vertical divider.
fn terminal_tab(
    id: u64,
    title: String,
    active: bool,
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
) -> impl Widget {
    let select_store = store;
    let close_store = store;
    let label = truncate_title(&title, TerminalPanel::TITLE_MAX_CHARS);
    let color = if active { theme.text } else { theme.muted };
    let base_bg = if active {
        theme.marker.blend(theme.bar, 0.9)
    } else {
        theme.bar
    };

    let mut look = BoxDecoration::new().background_color(base_bg);
    if active {
        look = look.border(
            BoxBorder::new().bottom(
                BorderSlice::new()
                    .color(theme.marker)
                    .style(BorderStyle::Solid)
                    .stroke(2.0),
            ),
        );
    }

    let select_button = Button::new()
        .no_decor()
        .on_press(move || select_store.update(|space| space.select_terminal(id)))
        .build(move |state| {
            let fg = if active || state.is_hovered {
                theme.text
            } else {
                color
            };
            Container::new()
                .padding(pad(0, 2, 0, 10))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(5))
                        .children([
                            icon(Icons::TERMINAL, 12, fg).boxed(),
                            Text::new(label.clone())
                                .text_style(
                                    fonts::ui()
                                        .font_size(12)
                                        .color(fg)
                                        .text_overflow(TextOverflow::Ellipsis),
                                )
                                .boxed(),
                        ]),
                )
        });

    let close_button = Button::new()
        .no_decor()
        .on_press(move || close_store.update(|space| space.request_close_terminal(id)))
        .build(move |state| {
            let fg = if state.is_hovered {
                theme.text
            } else if active {
                theme.muted
            } else {
                Color::Transparent
            };
            Container::new().padding(pad(0, 8, 0, 4)).child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([SizedBox::new()
                        .width(12)
                        .height(12)
                        .box_child(icon(Icons::X, 11, fg))
                        .boxed()]),
            )
        });

    let tab_box = SizedBox::new()
        .height(TerminalPanel::TAB_HEIGHT)
        .box_child(
            Container::new()
                .padding(LayoutSpacing::new().bottom(if active { 0 } else { 2 }))
                .box_decoration(look)
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .children([select_button.boxed(), close_button.boxed()]),
                ),
        );

    SizedBox::new()
        .height(TerminalPanel::TAB_HEIGHT)
        .box_child(Row::new().children([tab_box.boxed(), rule::vertical(theme.divider).boxed()]))
}

/// The `+` button beside the terminal tabs that spawns a new terminal session.
fn new_terminal_button(store: ProviderHandle<Workspace>, theme: CodeTheme) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.new_terminal()))
        .build(move |state| {
            SizedBox::new()
                .height(TerminalPanel::TAB_HEIGHT)
                .box_child(
                    Center::new().child(
                        Container::new()
                            .margin(pad(0, 4, 0, 4))
                            .padding(pad(3, 5, 3, 5))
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
                                Icons::PLUS,
                                13,
                                if state.is_hovered {
                                    theme.marker
                                } else {
                                    theme.muted
                                },
                            ))),
                    ),
                )
        })
}

/// The button at the far right of the tab bar that hides the terminal panel.
fn close_panel_button(store: ProviderHandle<Workspace>, theme: CodeTheme) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.close_terminal_panel()))
        .build(move |state| {
            Container::new()
                .padding(pad(3, 4, 3, 4))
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
                    14,
                    if state.is_hovered {
                        theme.text
                    } else {
                        theme.muted
                    },
                )))
        })
}

/// Truncates `title` to at most `max_chars` Unicode scalar values, appending `…` if shortened.
fn truncate_title(title: &str, max_chars: usize) -> String {
    let count = title.chars().count();
    if count <= max_chars {
        return title.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = title.chars().take(keep).collect();
    out.push('\u{2026}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_title_preserves_short_and_truncates_multibyte_safely() {
        assert_eq!(truncate_title("zsh", 24), "zsh");
        assert_eq!(truncate_title("你好世界测试", 4), "你好世\u{2026}");
    }
}
