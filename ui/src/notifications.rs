//! The notifications as the user sees them: toasts at the bottom right for what was just said, and the notification center, which
//! keeps all of it until it is removed. The notifications themselves are in `refractor-workspace`.

mod bell_button;
mod center;
mod center_row;
mod layer;
mod time_ago;
mod toast_card;
mod toast_layer;
mod tone;

pub use self::bell_button::BellButton;
pub use self::layer::NotificationLayer;

use aimer::time::Duration;

use crate::components::popup::Popup;

/// How far a notification is from the bottom of the window: over the status bar, with a gap.
const BOTTOM_INSET: u32 = 42;
/// How far a notification is from the right of the window.
const RIGHT_INSET: u32 = 14;
/// How wide a toast, and the card of the center, are.
const TOAST_WIDTH: f32 = 340.0;
const CENTER_WIDTH: f32 = 380.0;
/// How wide the progress bar of a toast, and of a row of the center, is: the whole width of the card inside its frame and its padding
/// (12 at the left and 10 at the right for a toast, 12 on both sides for a row), so that it runs under the mark, the text and the
/// button, which stay in the row above it. A bar that is wider than the room it has is cut off at the end.
const TOAST_BAR_WIDTH: f32 = TOAST_WIDTH - 2.0 * Popup::BORDER - 12.0 - 10.0;
const CENTER_BAR_WIDTH: f32 = CENTER_WIDTH - 2.0 * Popup::BORDER - 12.0 - 12.0;
/// The time a toast that goes away by itself is shown.
const AUTO_HIDE: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_is_no_wider_than_the_room_inside_the_frame_and_the_padding_of_its_card() {
        // The room of a card is its width less the line of the frame on each side, then less the padding.
        assert_eq!(TOAST_BAR_WIDTH, 316.0);
        assert_eq!(CENTER_BAR_WIDTH, 354.0);
        assert!(TOAST_BAR_WIDTH + 2.0 * Popup::BORDER + 22.0 <= TOAST_WIDTH);
        assert!(CENTER_BAR_WIDTH + 2.0 * Popup::BORDER + 24.0 <= CENTER_WIDTH);
    }
}
