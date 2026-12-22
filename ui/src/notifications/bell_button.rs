//! The bell at the right of the status bar: it opens the notification center, and says how many notifications have not been seen
//! there.

use aimer::decoration::Decoration;
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BorderRadius, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Color, Container, Icons, Key, ProviderHandle, Row, State,
    StateView, StatefulWidget, Widget,
};
use refractor_workspace::workspace::Workspace;

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// The button of the notification center.
#[derive(Clone, StatefulWidget)]
pub struct BellButton {
    key: Option<Key>,
    open: bool,
    unread: usize,
}

impl BellButton {
    pub fn new(open: bool, unread: usize) -> Self {
        Self {
            key: Some(Key::from("status-bar-notifications-button")),
            open,
            unread,
        }
    }

    /// What is written beside the bell for `unread` notifications that were not seen: nothing for none, and no more than `9+`.
    fn badge(unread: usize) -> Option<String> {
        match unread {
            0 => None,
            1..=9 => Some(unread.to_string()),
            _ => Some("9+".to_owned()),
        }
    }
}

struct BellButtonState {
    open: bool,
    unread: usize,
    hovered: bool,
}

impl State<BellButton> for BellButtonState {
    fn create(widget: BellButton) -> Self {
        Self {
            open: widget.open,
            unread: widget.unread,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.open = new.open;
        self.unread = new.unread;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (fg, bg) = if this.open {
            (theme.marker, theme.marker.with_alpha(0.16))
        } else if this.unread > 0 {
            (
                theme.marker,
                if this.hovered {
                    theme.hover.with_alpha(0.05)
                } else {
                    Color::Transparent
                },
            )
        } else {
            (
                theme.muted,
                if this.hovered {
                    theme.hover.with_alpha(0.05)
                } else {
                    Color::Transparent
                },
            )
        };
        let mut content = vec![icon(Icons::BELL, 13, fg).boxed()];
        if let Some(badge) = BellButton::badge(this.unread) {
            content.push(
                Text::new(badge)
                    .text_style(fonts::ui().font_size(12).color(fg))
                    .boxed(),
            );
        }
        let enter = this.clone();
        let exit = this.clone();
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            store.update(|space| space.toggle_notifications());
                        }
                    })
                    .child(
                        Container::new()
                            .margin(pad(4, 0, 4, 0))
                            .padding(pad(2, 6, 2, 6))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children(content),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_badge_is_the_count_of_what_was_not_seen_and_says_nothing_for_none_or_for_more_than_nine()
    {
        assert_eq!(BellButton::badge(0), None);
        assert_eq!(BellButton::badge(1).as_deref(), Some("1"));
        assert_eq!(BellButton::badge(9).as_deref(), Some("9"));
        assert_eq!(BellButton::badge(10).as_deref(), Some("9+"));
        assert_eq!(BellButton::badge(500).as_deref(), Some("9+"));
    }
}
