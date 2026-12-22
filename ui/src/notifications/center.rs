//! The notification center: a card over the status bar, at the bottom right, that lists everything that was told, the newest first.
//! A click outside it closes it.

use aimer::input::button::Button;
use aimer::style::{FontWeight, Theme};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Container, Dimension, Expanded, ProviderContext,
    ProviderHandle, Row, Scrollable, SizedBox, Stack, StatelessWidget, Widget, ZeroSizedBox,
};
use refractor_workspace::notifications::Notification;
use refractor_workspace::workspace::Workspace;

use super::center_row::CenterRow;
use super::{BOTTOM_INSET, CENTER_WIDTH, RIGHT_INSET};
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;

/// The card of the center, with the barrier behind it.
#[derive(Clone, StatelessWidget)]
pub struct NotificationCenter;

impl NotificationCenter {
    /// The most the list is as tall as: more than fits is scrolled.
    const LIST_MAX_HEIGHT: f32 = 380.0;
    const EMPTY_HEIGHT: f32 = 96.0;
    /// What a row is as tall as before its lines of text: the padding, the date under the text, and the rule between rows.
    const ROW_CHROME: f32 = 42.0;
    const LINE_HEIGHT: f32 = 17.0;
    /// What a row that is going on has more: the bar under its row, and the gap above it.
    const BAR_HEIGHT: f32 = 13.0;
    /// How many characters of the text of a row fit in a line of it.
    const LINE_CHARS: usize = 40;

    /// About how tall `items` are, so that the list is as tall as what is in it, and no taller than it may be. The lines of the
    /// text are counted from its length, so a row may be a little taller or shorter than this says; the list scrolls for what
    /// does not fit.
    fn list_height(items: &[Notification]) -> f32 {
        let total: f32 = items
            .iter()
            .map(|item| {
                let lines = item
                    .message
                    .chars()
                    .count()
                    .div_ceil(Self::LINE_CHARS)
                    .max(1);
                let bar = if item.loading { Self::BAR_HEIGHT } else { 0.0 };
                Self::ROW_CHROME + lines as f32 * Self::LINE_HEIGHT + bar
            })
            .sum();
        total.min(Self::LIST_MAX_HEIGHT)
    }
}

impl StatelessWidget for NotificationCenter {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let items = ctx
            .select::<Workspace, Vec<Notification>>(|space| space.notifications.items().to_vec());
        // What can be cleared: what is over. What is going on stays, and is told how it ended.
        let can_clear = items.iter().any(|item| !item.loading);

        let clear = {
            let store = store;
            Button::new()
                .no_decor()
                .on_press(move || store.update(|space| space.notifications.clear()))
                .build(move |state| {
                    let color = if !can_clear {
                        theme.muted.with_alpha(0.5)
                    } else if state.is_hovered {
                        theme.marker.with_alpha(0.8)
                    } else {
                        theme.marker
                    };
                    Text::new("Clear All").text_style(fonts::ui().font_size(12).color(color))
                })
        };
        let header = Container::new()
            .width(Dimension::Percent(100.0))
            .padding(pad(8, 12, 8, 12))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .children([
                        Text::new("Notifications")
                            .text_style(
                                fonts::ui()
                                    .font_size(13)
                                    .font_weight(FontWeight::Bold)
                                    .color(theme.text),
                            )
                            .boxed(),
                        Expanded::new().child(ZeroSizedBox).boxed(),
                        clear.boxed(),
                    ]),
            );

        let body: AnyWidget = if items.is_empty() {
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Self::EMPTY_HEIGHT)
                .box_child(
                    Container::new()
                        .padding(pad(12, 14, 12, 14))
                        .child(
                            Text::new("No notifications")
                                .text_style(fonts::ui().font_size(12).color(theme.muted)),
                        ),
                )
                .boxed()
        } else {
            let height = Self::list_height(&items);
            let mut rows: Vec<AnyWidget> = Vec::new();
            for (at, item) in items.into_iter().rev().enumerate() {
                if at > 0 {
                    rows.push(rule::horizontal(theme.divider).boxed());
                }
                rows.push(CenterRow::new(item).boxed());
            }
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(height)
                .box_child(
                    Scrollable::new()
                        .vertical_scroll_bar(None)
                        .child(Column::new().children(rows)),
                )
                .boxed()
        };

        let card = Container::new()
            .width(CENTER_WIDTH)
            .fit_content()
            .decoration(Popup::frame(theme))
            .child(Column::new().children([
                header.boxed(),
                rule::horizontal(theme.divider).boxed(),
                body,
            ]));

        // Behind the card, the whole window: a press outside the card closes the center.
        let barrier = Button::new()
            .no_decor()
            .on_press(move || store.update(|space| space.close_notifications()))
            .build(|_state| {
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
            });

        Stack::new().children([
            barrier.boxed(),
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .box_child(
                    Column::new().children([
                        Expanded::new().child(ZeroSizedBox).boxed(),
                        Row::new()
                            .children([
                                Expanded::new().child(ZeroSizedBox).boxed(),
                                card.boxed(),
                                SizedBox::new().width(RIGHT_INSET).boxed(),
                            ])
                            .boxed(),
                        SizedBox::new().height(BOTTOM_INSET).boxed(),
                    ]),
                )
                .boxed(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_workspace::notifications::{Level, Notifications};

    fn notifications(messages: &[&str]) -> Vec<Notification> {
        let mut all = Notifications::default();
        for message in messages {
            all.push(Level::Info, *message);
        }
        all.items().to_vec()
    }

    #[test]
    fn the_list_is_as_tall_as_what_is_in_it_and_no_taller_than_it_may_be() {
        let one = NotificationCenter::list_height(&notifications(&["short"]));
        assert_eq!(
            one,
            NotificationCenter::ROW_CHROME + NotificationCenter::LINE_HEIGHT
        );
        let long = "x".repeat(NotificationCenter::LINE_CHARS * 2 + 1);
        let three_lines = NotificationCenter::list_height(&notifications(&[&long]));
        assert_eq!(
            three_lines,
            NotificationCenter::ROW_CHROME + 3.0 * NotificationCenter::LINE_HEIGHT
        );
        let two = NotificationCenter::list_height(&notifications(&["a", "b"]));
        assert_eq!(two, 2.0 * one, "each row is its own");
        let mut going = Notifications::default();
        going.begin("running");
        assert_eq!(
            NotificationCenter::list_height(going.items()),
            one + NotificationCenter::BAR_HEIGHT,
            "what is going on has a bar under it"
        );
        let many: Vec<&str> = vec!["a"; 100];
        assert_eq!(
            NotificationCenter::list_height(&notifications(&many)),
            NotificationCenter::LIST_MAX_HEIGHT
        );
        assert_eq!(NotificationCenter::list_height(&[]), 0.0);
        let accented = "é".repeat(NotificationCenter::LINE_CHARS);
        assert_eq!(
            NotificationCenter::list_height(&notifications(&[&accented])),
            one,
            "a line is counted in characters, not bytes"
        );
    }
}
