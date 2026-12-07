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
    /// Offsets closer than this are the same position: scroll offsets are snapped to pixels.
    const SAME: f32 = 0.5;
    let along = move |offset: Vec2d| match axis {
        ScrollAxis::Vertical => offset.y,
        ScrollAxis::Horizontal => offset.x,
    };
    let at = move |position: f32| match axis {
        ScrollAxis::Vertical => Vec2d { x: 0.0, y: position },
        ScrollAxis::Horizontal => Vec2d { x: position, y: 0.0 },
    };
    let set_to: Rc<Vec<Cell<f32>>> = Rc::new(scrollers.iter().map(|_| Cell::new(0.0)).collect());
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
            if (position - set_to[index].get()).abs() < SAME {
                return;
            }
            set_to[index].set(position);
            for (other, peer) in &peers {
                peer.jump_to(at(position));
                // A peer that clamps the offset reports the clamped one.
                let landed = if peer.is_attached() { along(peer.offset()) } else { position };
                set_to[*other].set(landed);
            }
            on_move(position);
        });
    }
}
