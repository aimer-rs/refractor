//! One notification in the center: what it says, how long ago, and a button that removes it.

use aimer::input::button::Button;
use aimer::style::{LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Column, Container, Dimension, Expanded, Icons, ProviderHandle, Row,
    StatelessWidget, Widget,
};
use refractor_workspace::notifications::Notification;
use refractor_workspace::workspace::Workspace;

use super::CENTER_BAR_WIDTH;
use super::time_ago::ago;
use super::tone;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// A row of the list of the center.
#[derive(Clone, StatelessWidget)]
pub struct CenterRow {
    notification: Notification,
}

impl CenterRow {
    pub fn new(notification: Notification) -> Self {
        Self { notification }
    }
}

impl StatelessWidget for CenterRow {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let notification = &self.notification;
        let id = notification.id;
        // What is going on has no age to say: it is now.
        let when = if notification.loading {
            "in progress".to_owned()
        } else {
            ago(notification.at.elapsed())
        };

        let remove = Button::new()
            .no_decor()
            .on_press(move || store.update(|space| space.notifications.remove(id)))
            .build(move |state| tone::button_face(Icons::X, state.is_hovered, theme));

        // The mark, the text with how long ago under it, and the button in a row; and under the row, as wide as the card, the bar for
        // what is going on.
        let row = Row::new()
            .vertical_alignment(BoxAlignment::Start)
            .gaps(LayoutSpacing::all(10))
            .children([
                Container::new()
                    .padding(pad(1, 0, 0, 0))
                    .child(tone::leading(notification, &theme, 16))
                    .boxed(),
                Expanded::new()
                    .child(
                        Column::new()
                            .gaps(LayoutSpacing::vertical(2))
                            .children([
                                tone::message(
                                    notification,
                                    fonts::ui().font_size(13).color(theme.text),
                                ),
                                Text::new(when)
                                    .text_style(fonts::ui().font_size(11).color(theme.muted))
                                    .boxed(),
                            ]),
                    )
                    .boxed(),
                remove.boxed(),
            ]);
        let mut content = vec![row.boxed()];
        content.extend(tone::progress(notification, CENTER_BAR_WIDTH));

        Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(8, 12, 8, 12))
            .child(
                Column::new()
                    .gaps(LayoutSpacing::vertical(8))
                    .children(content),
            )
    }
}
