//! Publishes the store of the workspace that is shown to the screen under it.

use std::cell::Cell;
use std::rc::Rc;

use aimer::{
    AnyWidget, BuildContext, Provider, ProviderContext, State, StateUpdater, StateView,
    StatefulWidget, Venus, Widget, ZeroSizedBox,
};
use refractor_workspace::open_workspaces::OpenWorkspaces;

/// Builds the screen under the store of the shown workspace, and anew for each workspace.
///
/// A widget's state is kept from one build to the next by its place or its key, and may hold the handle of the workspace
/// it was made under. So when another workspace is to be shown, one frame is built with nothing in it, which drops every
/// state, and the screen is made again in the next. It is made by a function, because a `ChildBuilder` keeps the element
/// it built, and the states with it.
#[derive(Clone, StatefulWidget)]
pub struct WorkspaceHost {
    screen: Rc<dyn Fn() -> AnyWidget>,
}

impl WorkspaceHost {
    pub fn new(screen: impl Fn() -> AnyWidget + 'static) -> Self {
        Self {
            screen: Rc::new(screen),
        }
    }
}

struct WorkspaceHostState {
    screen: Rc<dyn Fn() -> AnyWidget>,
    /// The number of the store the screen was last built under; `None` when nothing is built.
    mounted: Rc<Cell<Option<u64>>>,
    /// Set by the empty frame, for the keyboard to be given to the screen that follows it.
    switched: Rc<Cell<bool>>,
    updater: Option<StateUpdater<Self>>,
}

impl State<WorkspaceHost> for WorkspaceHostState {
    fn create(widget: WorkspaceHost) -> Self {
        Self {
            screen: widget.screen,
            mounted: Rc::default(),
            switched: Rc::default(),
            updater: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater);
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.screen = new.screen;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let shown = ctx.select::<OpenWorkspaces, u64>(|open| open.shown_id());
        let screen: AnyWidget = match this.mounted.get() {
            Some(mounted) if mounted != shown => {
                this.mounted.set(None);
                this.switched.set(true);
                if let (Some(updater), Some(venus)) = (this.updater.clone(), Venus::current()) {
                    venus.spawn(async move {
                        let _ = updater.try_set_state(|_| {});
                        aimer::events::window::request_animation_frame();
                    });
                }
                ZeroSizedBox.boxed()
            }
            _ => {
                this.mounted.set(Some(shown));
                let store = ctx.read::<OpenWorkspaces>().shown_store();
                if this.switched.replace(false)
                    && let Some(venus) = Venus::current()
                {
                    // Asked for after this build: a request made before the editor is in the tree finds nothing.
                    let handle = store.handle();
                    venus.spawn(async move {
                        let _ = handle.try_update(|space| space.focus_editor());
                    });
                }
                Provider::new()
                    .store(store)
                    .child((this.screen)())
                    .boxed()
            }
        };
        screen
    }
}

#[cfg(test)]
#[path = "../tests/workspace_host.rs"]
mod tests;
