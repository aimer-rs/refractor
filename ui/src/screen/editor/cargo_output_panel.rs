//! Standalone resizable read-only Cargo output panel under the editor, displaying integrated
//! `cargo check` output from `rust-analyzer` with ANSI colors and clickable file links.

use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow,
    Theme,
};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded, Icons,
    ProviderContext, ProviderHandle, Row, SizedBox, StatelessWidget, Widget,
};

use refractor_base::settings::Settings;
use refractor_workspace::workspace::{Workspace, notifier, run_cargo_check};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::terminal_theme::terminal_theme;
use crate::theme::CodeTheme;

use super::cargo_output_view::CargoOutputView;

/// Standalone bottom panel hosting read-only output from integrated Cargo commands.
#[derive(Clone, StatelessWidget)]
pub struct CargoOutputPanel;

impl CargoOutputPanel {
    const TAB_HEIGHT: u32 = 28;
    const PADDING: f32 = 8.0;
    pub const PANEL_HEIGHT: f32 = 240.0;
    pub const PANEL_MIN: f32 = 100.0;
    pub const PANEL_MAX: f32 = 640.0;
}

impl StatelessWidget for CargoOutputPanel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let font_size = ctx.select::<Settings, u32>(|settings| settings.font_size());
        let title =
            ctx.select::<Workspace, String>(|space| space.cargo_output().title().to_owned());
        let store = ProviderHandle::<Workspace>::of(ctx);
        let settings = ProviderHandle::<Settings>::of(ctx);

        let (output, workspace_root) = {
            let space = store.read();
            (space.cargo_output().clone(), space.root.clone())
        };

        let active_tab = cargo_tab(title, theme, store);

        let tab_bar = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Self::TAB_HEIGHT)
            .box_child(
                Container::new().color(theme.bar).child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .children([
                            active_tab.boxed(),
                            Expanded::new().child(SizedBox::new()).boxed(),
                            Container::new()
                                .padding(pad(0, 4, 0, 4))
                                .child(rerun_button(store, settings, theme))
                                .boxed(),
                            Container::new()
                                .padding(pad(0, 8, 0, 0))
                                .child(close_panel_button(store, theme))
                                .boxed(),
                        ]),
                ),
            );

        let nav_store = store;
        let viewport = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(CargoOutputView::new(
                output,
                workspace_root,
                fonts::code_family(),
                font_size as f32,
                Self::PADDING,
                terminal_theme(&theme),
                theme.link,
                theme.link_hover,
                move |link| {
                    let notify = notifier(&nav_store);
                    nav_store.update(|space| {
                        let opened = match link.line {
                            Some(line) => {
                                let col = link.column.unwrap_or(1).saturating_sub(1);
                                space.go_to_line(&link.path, line, col, 0, notify)
                            }
                            None => space.open(&link.path, notify),
                        };
                        if opened.is_ok() {
                            space.focus_editor();
                        }
                    });
                },
            ));

        Container::new()
            .color(theme.editor)
            .child(Column::new().children([
                rule::horizontal(theme.divider).boxed(),
                tab_bar.boxed(),
                rule::horizontal(theme.divider).boxed(),
                Expanded::new().child(viewport).boxed(),
            ]))
    }
}

/// Active tab styled identically to terminal tabs (`terminal_panel.rs`): `theme.marker.blend(theme.bar, 0.9)`
/// background, `2px` `theme.marker` bottom border, leading package icon, inline close button,
/// and a right-hand vertical divider.
fn cargo_tab(title: String, theme: CodeTheme, store: ProviderHandle<Workspace>) -> impl Widget {
    let look = BoxDecoration::new()
        .background_color(theme.marker.blend(theme.bar, 0.9))
        .border(
            BoxBorder::new().bottom(
                BorderSlice::new()
                    .color(theme.marker)
                    .style(BorderStyle::Solid)
                    .stroke(2.0),
            ),
        );

    let label = Container::new()
        .padding(pad(0, 2, 0, 10))
        .child(
            Row::new()
                .vertical_alignment(BoxAlignment::Center)
                .gaps(LayoutSpacing::all(5))
                .children([
                    icon(Icons::PACKAGE, 12, theme.text).boxed(),
                    Text::new(title)
                        .text_style(
                            fonts::ui()
                                .font_size(12)
                                .color(theme.text)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .boxed(),
                ]),
        );

    let close_button = Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.close_cargo_output()))
        .build(move |state| {
            let fg = if state.is_hovered {
                theme.text
            } else {
                theme.muted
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
        .height(CargoOutputPanel::TAB_HEIGHT)
        .box_child(
            Container::new()
                .padding(LayoutSpacing::new().bottom(0))
                .box_decoration(look)
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .children([label.boxed(), close_button.boxed()]),
                ),
        );

    SizedBox::new()
        .height(CargoOutputPanel::TAB_HEIGHT)
        .box_child(Row::new().children([tab_box.boxed(), rule::vertical(theme.divider).boxed()]))
}

/// Re-runs `cargo check` via `rust-analyzer`.
fn rerun_button(
    store: ProviderHandle<Workspace>,
    settings: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || {
            let auto_navigate = settings
                .read()
                .cargo_auto_navigate_first_error();
            run_cargo_check(&store, auto_navigate);
        })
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
                    Icons::PLAY,
                    13,
                    if state.is_hovered {
                        theme.marker
                    } else {
                        theme.muted
                    },
                )))
        })
}

/// Hides the Cargo output panel.
fn close_panel_button(store: ProviderHandle<Workspace>, theme: CodeTheme) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.close_cargo_output()))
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
