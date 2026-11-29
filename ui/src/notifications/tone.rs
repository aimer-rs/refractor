//! How a notification looks for what it says: the mark it has, and its color.

use aimer::decoration::Decoration;
use aimer::style::BorderRadius;
use aimer::{AnyWidget, Color, Container, Icons, SizedBox, StaticSvg, Widget};
use refractor_workspace::notifications::{Level, Notification};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::components::progress_bar::ProgressBar;
use crate::theme::CodeTheme;

/// The mark of a notification of `level`, and its color.
pub fn mark(level: Level, theme: &CodeTheme) -> (&'static StaticSvg, Color) {
    match level {
        Level::Info => (Icons::INFO, theme.info),
        Level::Success => (Icons::CIRCLE_CHECK, theme.success),
        Level::Warning => (Icons::TRIANGLE_ALERT, theme.caution),
        Level::Error => (Icons::CIRCLE_X, theme.warning),
    }
}

/// What stands at the left of a notification: the mark of its level. What is going on has no spinner: how far it is is told by the
/// bar under its text (see [`progress`]).
pub fn leading(notification: &Notification, theme: &CodeTheme, size: u32) -> AnyWidget {
    let (glyph, color) = mark(notification.level, theme);
    SizedBox::new()
        .width(size)
        .height(size)
        .box_child(icon(glyph, size, color))
        .boxed()
}

/// The face of a small button that holds an icon: a square as big as the icon with its padding, whatever the height of the row it is in,
/// with a rounded background while the pointer is on it.
pub fn button_face(glyph: &'static StaticSvg, hovered: bool, theme: CodeTheme) -> impl Widget {
    let color = if hovered { theme.text } else { theme.muted };
    let background = if hovered { theme.hover } else { Color::Transparent };
    SizedBox::new()
        .width(BUTTON_SIZE)
        .height(BUTTON_SIZE)
        .box_child(
            Container::new()
                .padding(pad(2, 2, 2, 2))
                .decoration([BorderRadius::all(4).notype(), background.notype()])
                .child(icon(glyph, BUTTON_ICON, color)),
        )
}

/// The size of the icon of a small button, and of the button: the icon and 2 px of padding on each side.
const BUTTON_ICON: u32 = 13;
const BUTTON_SIZE: u32 = BUTTON_ICON + 4;

/// The bar under the text of a notification that is going on, `width` wide: how far it is when that is known, and a bar that sweeps
/// when it is not. Nothing for one that is over.
pub fn progress(notification: &Notification, width: f32) -> Option<AnyWidget> {
    notification.loading.then(|| {
        ProgressBar::new(notification.progress)
            .with_width(width)
            .with_key(format!("notification-progress-{}", notification.id.number()))
            .boxed()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_workspace::notifications::Notifications;

    #[test]
    fn only_what_is_going_on_has_a_bar_under_its_text() {
        let mut notifications = Notifications::default();
        let going = notifications.begin("Pushing");
        let said = notifications.push(Level::Info, "said");
        let item = |notifications: &Notifications, id| notifications.get(id).expect("kept").clone();
        assert!(progress(&item(&notifications, going), 200.0).is_some());
        assert!(progress(&item(&notifications, said), 200.0).is_none(), "what was only said has none");
        notifications.finish(going, Level::Success, "Pushed");
        assert!(progress(&item(&notifications, going), 200.0).is_none(), "what is over has none");
    }
}
