//! Keeps the scrollers of the conflict resolver at one offset.

use std::cell::Cell;
use std::rc::Rc;

use aimer::{ScrollAxis, ScrollController, Vec2d};

/// Keeps `scrollers` at the same offset along `axis`: the one the user moves drives the others.
///
/// A scroller reports a move a frame after it happens, and that holds for the ones that were moved
/// by `jump_to` as well. Taking such a report for a user's move would send the others back to where
/// they were a frame ago, and `jump_to` on the scroller under the user's hand ends its momentum:
/// the scroll stalled and caught up in steps. So each scroller remembers the offset it was last
/// set to, and a report of that offset is the echo of the sync and nothing else.
///
/// `on_move` is told the offset of every move of the user's.
pub fn attach_scroll_sync(
    scrollers: &[ScrollController],
    axis: ScrollAxis,
    on_move: impl Fn(f32) + Clone + 'static,
) {
    let along = move |offset: Vec2d| match axis {
        ScrollAxis::Vertical => offset.y,
        ScrollAxis::Horizontal => offset.x,
        ScrollAxis::Both => {
            unreachable!("scroll sync follows one axis; callers pass Vertical or Horizontal")
        }
    };
    let at = move |position: f32| match axis {
        ScrollAxis::Vertical => Vec2d {
            x: 0.0,
            y: position,
        },
        ScrollAxis::Horizontal => Vec2d {
            x: position,
            y: 0.0,
        },
        ScrollAxis::Both => {
            unreachable!("scroll sync follows one axis; callers pass Vertical or Horizontal")
        }
    };
    let set_to: Rc<Vec<Cell<f32>>> = Rc::new(
        scrollers
            .iter()
            .map(|_| Cell::new(0.0))
            .collect(),
    );
    for (index, source) in scrollers.iter().enumerate() {
        let peers: Vec<(usize, ScrollController)> = scrollers
            .iter()
            .cloned()
            .enumerate()
            .filter(|&(other, _)| other != index)
            .collect();
        let set_to = Rc::clone(&set_to);
        let on_move = on_move.clone();
        source.on_scroll(move |offset: Vec2d| {
            let position = along(offset).max(0.0);
            if !is_a_move(position, set_to[index].get()) {
                return;
            }
            set_to[index].set(position);
            for (other, peer) in &peers {
                peer.jump_to(at(position));
                // A peer that clamps the offset reports the clamped one.
                let landed = if peer.is_attached() {
                    along(peer.offset())
                } else {
                    position
                };
                set_to[*other].set(landed);
            }
            on_move(position);
        });
    }
}

/// Whether a scroller that reports `position`, and was last set to `set_to`, was moved by the user:
/// the echo of the sync reports the very offset it was set to. Any other move is passed on, however
/// small: the panes are drawn on whole device pixels, and a few small ones at the end of a scroll,
/// dropped, left a pane a device pixel from the others where it stopped.
fn is_a_move(position: f32, set_to: f32) -> bool {
    /// Below this, a report is the offset the scroller was set to (only rounding tells them apart).
    const ECHO: f32 = 1e-3;
    (position - set_to).abs() >= ECHO
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_of_a_fraction_of_a_pixel_is_passed_on_and_the_echo_of_the_sync_is_not() {
        assert!(
            !is_a_move(120.25, 120.25),
            "the echo of the offset the scroller was set to"
        );
        // The panes are drawn on device pixels: at 2x a quarter of a logical pixel is half of
        // one, and a move that small at the end of a scroll left them a pixel apart.
        assert!(is_a_move(120.5, 120.25));
        assert!(is_a_move(120.1, 120.25));
        assert!(is_a_move(0.0, 0.05));
    }
}
