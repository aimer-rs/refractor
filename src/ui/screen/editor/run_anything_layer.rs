//! Hosts the `Run Anything` launcher over the editor, triggered by pressing `Control` twice
//! (`DoubleCtrl`) with a `1.2 -> 1.0` scale-and-opacity enter/exit transition.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use aimer::time::Instant;
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, Opacity, ProviderHandle, Scalable, Shortcuts, Stack,
    State, StateUpdater, StateView, StatefulWidget, Venus, Widget, ZeroSizedBox,
};

use super::progress_bar;
use super::run_anything_popup::RunAnythingPopup;
use crate::model::workspace::Workspace;
use crate::ui::components::popup::OverlayTransition;

/// Wraps its child and opens [`RunAnythingPopup`] on `DoubleCtrl`.
#[derive(Clone, StatefulWidget)]
pub struct RunAnythingLayer {
    child: ChildBuilder,
}

impl RunAnythingLayer {
    /// Initial render scale on enter (interpolating `1.2 -> 1.0`, matching Search Anything).
    const SCALE_FROM: f32 = 1.2;

    pub fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

struct OpenSession {
    root: PathBuf,
    workspace_name: String,
    recent: Vec<String>,
}

struct RunAnythingLayerState {
    child: ChildBuilder,
    session: Option<OpenSession>,
    transition: OverlayTransition,
    updater: Option<StateUpdater<Self>>,
    ticking: bool,
}

impl RunAnythingLayerState {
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
                            state.session = None;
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

impl State<RunAnythingLayer> for RunAnythingLayerState {
    fn create(widget: RunAnythingLayer) -> Self {
        Self {
            child: widget.child,
            session: None,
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
            let (root, workspace_name, recent) = {
                let space = store.read();
                (
                    space.root.clone(),
                    space.name(),
                    space.recent_commands().to_vec(),
                )
            };
            updater.set_state(move |state| {
                if state.session.is_none() || state.transition.progress() <= 0.001 {
                    state.session = Some(OpenSession {
                        root,
                        workspace_name,
                        recent,
                    });
                }
                state.transition.set_target(true, Instant::now());
                state.ensure_ticking();
            });
            aimer::events::window::request_animation_frame();
        };

        let close_updater = this.updater();
        let popup: AnyWidget = match &this.session {
            Some(session) if this.transition.is_visible() => {
                let alpha = this.transition.progress();
                let scale = this.transition.scale_from(RunAnythingLayer::SCALE_FROM);
                let card = RunAnythingPopup::new(
                    session.root.clone(),
                    session.workspace_name.clone(),
                    session.recent.clone(),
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

        Shortcuts::new()
            .window(true)
            .bind_str("DoubleCtrl", open)
            .child(
                Stack::new()
                    .add_child(AnyWidget::from(this.child.clone().boxed()))
                    .add_child(popup),
            )
    }
}
