//! The toasts, stacked at the bottom right of the window, the newest at the bottom. They are not shown while the notification center
//! is open: what is told then is in the center.

use aimer::style::LayoutSpacing;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Dimension, Expanded, ProviderContext, Row,
    SizedBox, StatelessWidget, Widget, ZeroSizedBox,
};
use refractor_workspace::notifications::Notification;
use refractor_workspace::workspace::Workspace;

use super::toast_card::ToastCard;
use super::{BOTTOM_INSET, RIGHT_INSET};

/// All the toasts that are shown.
#[derive(Clone, StatelessWidget)]
pub struct ToastLayer;

impl StatelessWidget for ToastLayer {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let toasts = ctx.select::<Workspace, Vec<Notification>>(|space| {
            if space.notifications_open {
                Vec::new()
            } else {
                space.notifications.toasts()
            }
        });
        if toasts.is_empty() {
            return ZeroSizedBox.boxed();
        }
        let cards: Vec<AnyWidget> = toasts
            .into_iter()
            .map(|notification| ToastCard::new(notification).boxed())
            .collect();
        let stack = Column::new()
            .horizontal_alignment(BoxAlignment::End)
            .gaps(LayoutSpacing::all(8))
            .children(cards);
        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(
                Column::new().children([
                    Expanded::new().child(ZeroSizedBox).boxed(),
                    Row::new()
                        .children([
                            Expanded::new().child(ZeroSizedBox).boxed(),
                            stack.boxed(),
                            SizedBox::new().width(RIGHT_INSET).boxed(),
                        ])
                        .boxed(),
                    SizedBox::new().height(BOTTOM_INSET).boxed(),
                ]),
            )
            .boxed()
    }
}
