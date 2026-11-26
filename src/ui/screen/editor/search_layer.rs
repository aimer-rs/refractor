use std::cell::Cell;
use std::rc::Rc;
use aimer::time::Instant;

use super::progress_bar;
use super::search_popup::SearchPopup;
use crate::model::workspace::Workspace;
use crate::services::search::Search;
use crate::ui::components::popup::OverlayTransition;
use aimer::shortcut::ChordMods;
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, Opacity, ProviderHandle, Scalable, Shortcuts, Stack,
    State, StateUpdater, StateView, StatefulWidget, Venus, Widget, ZeroSizedBox,
};

/// Puts the search over its child: pressing `Shift` twice opens it with a scale-and-opacity
/// transition, and what it needs is made then and not before, so a window that never searches
/// pays nothing for it. While it is open the `Shift` that is held shows the preview of the hit.
///
/// The child is always the first of the layers, so that opening the search does not make it again.
#[derive(Clone, StatefulWidget)]
pub struct SearchLayer {
    child: ChildBuilder,
}

impl SearchLayer {
    /// Initial render scale for Search Anything on enter (interpolating `1.2 -> 1.0`).
    const SCALE_FROM: f32 = 1.2;

    pub fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

struct SearchLayerState {
    child: ChildBuilder,
    /// The search that is open (or fading out while closing).
    search: Option<Rc<Search>>,
    transition: OverlayTransition,
    updater: Option<StateUpdater<Self>>,
    ticking: bool,
}

impl SearchLayerState {
    fn ensure_ticking(&mut self) {
        if self.ticking || !self.transition.is_animating() {
            return;
        }
        let Some(updater) = self.updater.clone() else {
            return;
        };
        let Some(venus) = Venus::current() else {
            return;
        };
        self.ticking = true;
        let sleeper = venus.clone();
        venus.spawn(async move {
            let keep_going = Rc::new(Cell::new(true));
            loop {
                let _ = sleeper.sleep(progress_bar::frame_tick()).await;
                if !keep_going.get() {
                    break;
                }
                let flag = Rc::clone(&keep_going);
                let alive = updater.try_set_state(move |state| {
                    let still_running = state.transition.advance(Instant::now());
                    if !still_running {
                        if !state.transition.is_visible() {
                            state.search = None;
                        }
                        state.ticking = false;
                        flag.set(false);
                    }
                });
                if alive.is_none() {
                    break;
                }
                aimer::events::window::request_animation_frame();
            }
        });
    }
}

impl State<SearchLayer> for SearchLayerState {
    fn create(widget: SearchLayer) -> Self {
        Self {
            child: widget.child,
            search: None,
            transition: OverlayTransition::settled(false),
            updater: None,
            ticking: false,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let store = ProviderHandle::<Workspace>::of(ctx);
        let updater = this.updater();
        let open = move || {
            // Read here and not in the update: what the search needs of the workspace is a folder and the server.
            let (root, lsp) = {
                let space = store.read();
                (space.root.clone(), space.lsp())
            };
            updater.set_state(move |state| {
                if state.search.is_none() {
                    state.search = Some(Search::new(root, lsp));
                }
                state.transition.set_target(true, Instant::now());
                state.ensure_ticking();
            });
            aimer::events::window::request_animation_frame();
        };
        let close_updater = this.updater();
        let popup: AnyWidget = match &this.search {
            Some(search) if this.transition.is_visible() => {
                let alpha = this.transition.progress();
                let scale = this.transition.scale_from(SearchLayer::SCALE_FROM);
                let card = SearchPopup::new(
                    Rc::clone(search),
                    Rc::new(move || {
                        close_updater.set_state(|state| {
                            state.transition.set_target(false, Instant::now());
                            state.ensure_ticking();
                        });
                        aimer::events::window::request_animation_frame();
                    }),
                );
                Opacity::new()
                    .opacity(alpha)
                    .box_child(Scalable::new().scale(scale).child(card))
            }
            _ => ZeroSizedBox.boxed(),
        };
        let watched = this.search.clone();
        Shortcuts::new()
            .window(true)
            .bind_str("DoubleShift", open)
            .on_modifiers(move |held| {
                if let Some(search) = &watched {
                    search.set_shift(held.contains(ChordMods::SHIFT));
                }
            })
            .child(
                Stack::new()
                    .add_child(AnyWidget::from(this.child.clone().boxed()))
                    .add_child(popup),
            )
    }
}
