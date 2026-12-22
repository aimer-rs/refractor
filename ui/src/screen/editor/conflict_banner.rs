//! Top banner shown above [`super::pane::EditorPane`] when the active document has merge conflicts,
//! offering a one-click jump into the 3-pane conflict resolver.

use std::path::PathBuf;

use aimer::input::button::Button;
use aimer::style::{BorderRadius, BoxDecoration, LayoutSpacing, TextOverflow, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded, FontWeight,
    Icons, ProviderHandle, Row, StatelessWidget, Widget, list,
};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_workspace::workspace::Workspace;

/// Slim banner above the text editor for files with unresolved merge conflicts.
#[derive(Clone, StatelessWidget)]
pub struct ConflictBanner {
    path: PathBuf,
}

impl ConflictBanner {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl StatelessWidget for ConflictBanner {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let path = self.path.clone();

        let resolve_btn = Button::new()
            .no_decor()
            .on_press(move || {
                store.update(|space| space.open_conflict_resolver(&path));
            })
            .build(move |state| {
                let bg = if state.is_hovered {
                    theme.marker.darken(0.10)
                } else {
                    theme.marker.darken(0.20)
                };
                Container::new()
                    .height(22)
                    .padding(pad(0, 10, 0, 10))
                    .decoration(
                        BoxDecoration::new()
                            .background_color(bg)
                            .border_radius(BorderRadius::all(4)),
                    )
                    .child(
                        Center::new().child(
                            Text::new("Resolve Conflicts").text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .font_weight(FontWeight::Bold)
                                    .color(Color::WHITE)
                                    .text_overflow(TextOverflow::Clip),
                            ),
                        ),
                    )
            });

        Column::new().children([
            Container::new()
                .width(Dimension::Percent(100.0))
                .height(32)
                .color(theme.error_line.with_alpha(0.10))
                .padding(pad(0, 12, 0, 12))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(8))
                        .children(list![
                            icon(Icons::TRIANGLE_ALERT, 14, theme.error_line),
                            Expanded::new().child(
                                Text::new("This file has unresolved merge conflicts").text_style(
                                    fonts::ui()
                                        .font_size(12)
                                        .font_weight(FontWeight::Bold)
                                        .color(theme.text)
                                        .text_overflow(TextOverflow::Ellipsis),
                                ),
                            ),
                            resolve_btn,
                        ]),
                )
                .boxed(),
            rule::horizontal(theme.divider).boxed(),
        ])
    }
}
