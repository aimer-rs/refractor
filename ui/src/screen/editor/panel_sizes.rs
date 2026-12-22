//! The sizes the panels of the editor were last dragged to.
//!
//! A `Resizable` holds its size in its element, and the screen is built anew for each workspace. The sizes are
//! the window's, not a project's, so they are kept here for the next screen to start at.

use std::cell::Cell;

use aimer::ResolvedSize;

/// A panel that is resized by dragging its edge.
#[derive(Clone, Copy)]
pub(crate) enum Panel {
    Side,
    Problems,
    Terminal,
    CargoOutput,
    GitLog,
}

impl Panel {
    const COUNT: usize = 5;

    /// The size the panel is built with: the one it was dragged to, or `initial`.
    pub(crate) fn size(self, initial: f32) -> f32 {
        SIZES
            .with(|sizes| sizes[self as usize].get())
            .unwrap_or(initial)
    }

    /// What the panel's `on_resize` is given, to remember the side that is dragged: the width of the panel at
    /// the side, and the height of those at the bottom.
    pub(crate) fn remember(self) -> impl Fn(ResolvedSize) {
        move |size| {
            let dragged = match self {
                Self::Side => size.width,
                _ => size.height,
            };
            SIZES.with(|sizes| sizes[self as usize].set(Some(dragged)));
        }
    }
}

thread_local! {
    // Read when a panel is built and written on a drag; nothing is rebuilt for it.
    static SIZES: [Cell<Option<f32>>; Panel::COUNT] = Default::default();
}
