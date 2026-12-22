//! Hosts the `Run Anything` launcher over the editor, triggered by pressing `Control` twice
//! (`DoubleCtrl`), or by `Cmd+Shift+:` for it to list the actions (what is typed starts with `:`), with a
//! compositor-driven `1.2 -> 1.0` scale-and-opacity enter/exit transition. `Cmd+R`, the status bar and the menu open
//! it on the workspaces to switch to.

use std::path::PathBuf;
use std::rc::Rc;

use aimer::animation::{AnimatedPaint, AnimationController, AnimationStatus, curves};
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, ProviderHandle, Shortcuts, Stack, State, StateView,
    StatefulWidget, Widget, ZeroSizedBox,
};

use super::run_anything_popup::RunAnythingPopup;
use super::search_layer::overlay_presentation;
use crate::components::popup::Popup;
use refractor_workspace::actions::{Action, Choices};
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::recent_workspaces::RecentWorkspaces;
use refractor_workspace::workspace::Workspace;

/// Wraps its child and opens [`RunAnythingPopup`] on `DoubleCtrl`, on `Cmd+Shift+:` with the actions asked for, and
/// on [`RunAnythingLayer::SWITCH_CHORD`] or a launch of the workspace's `run_launcher`.
#[derive(Clone, StatefulWidget)]
pub struct RunAnythingLayer {
    child: ChildBuilder,
}

impl RunAnythingLayer {
    /// Initial render scale on enter (interpolating `1.2 -> 1.0`, matching Search Anything).
    const SCALE_FROM: f32 = 1.2;
    /// The shortcut for the actions. A keyboard that types `:` with `Shift+;` reports the one or the other key, so both
    /// are bound.
    const ACTIONS_CHORDS: [&'static str; 2] = ["CmdOrCtrl+Shift+:", "CmdOrCtrl+Shift+;"];
    /// The shortcut for the workspaces to switch to.
    pub const SWITCH_CHORD: &'static str = "CmdOrCtrl+R";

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
    /// What the popup starts with typed: nothing for the commands, `:` for the actions.
    initial: String,
    /// The workspaces and folders that the actions can be given.
    choices: Choices,
}

struct RunAnythingLayerState {
    child: ChildBuilder,
    session: Option<OpenSession>,
    controller: AnimationController,
}

impl State<RunAnythingLayer> for RunAnythingLayerState {
    fn create(widget: RunAnythingLayer) -> Self {
        Self {
            child: widget.child,
            session: None,
            controller: AnimationController::new(Popup::ENTER_DURATION, curves::EASE_OUT),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let store = ProviderHandle::<Workspace>::of(ctx);
        let windows = ProviderHandle::<OpenWorkspaces>::try_of(ctx);
        let updater = this.updater();
        let open = move |initial: String| {
            let (root, workspace_name, recent) = {
                let space = store.read();
                (
                    space.root.clone(),
                    space.name(),
                    space.recent_commands().to_vec(),
                )
            };
            // Read when it is opened, and not at each letter typed.
            let choices = windows.map_or_else(Choices::default, |windows| {
                let recent = RecentWorkspaces::load()
                    .entries("")
                    .into_iter()
                    .map(|entry| (entry.path, entry.display_path))
                    .collect();
                let open = windows.read();
                Choices::of(open.others(), open.shown_root(), recent)
            });
            updater.set_state(move |state| {
                if state.session.is_none()
                    || state.controller.status() == AnimationStatus::Dismissed
                {
                    state.session = Some(OpenSession {
                        root,
                        workspace_name,
                        recent,
                        initial: initial.clone(),
                        choices,
                    });
                    state.controller.reset();
                    state.controller.forward_from_first_tick();
                } else {
                    // Already open (or closing): it stays, with what the shortcut asks to be typed.
                    if let Some(session) = state.session.as_mut() {
                        session.initial = initial;
                        session.choices = choices;
                    }
                    state.controller.forward();
                }
            });
            aimer::events::window::request_animation_frame();
        };

        let popup: AnyWidget = match &this.session {
            Some(session) => {
                let close_controller = this.controller.clone();
                let card = RunAnythingPopup::new(
                    session.root.clone(),
                    session.workspace_name.clone(),
                    session.recent.clone(),
                    Rc::new(move || {
                        if !matches!(
                            close_controller.status(),
                            AnimationStatus::Reverse | AnimationStatus::Dismissed
                        ) {
                            close_controller.reverse();
                            aimer::events::window::request_animation_frame();
                        }
                    }),
                )
                .choices(session.choices.clone())
                .query(&session.initial);
                let dismiss_controller = this.controller.clone();
                let dismiss_updater = this.updater();
                AnimatedPaint::new(this.controller.clone(), card)
                    .geometry_effect(move |progress, size, _origin| {
                        if dismiss_controller.status() == AnimationStatus::Dismissed {
                            dismiss_updater.try_set_state(|state| {
                                if state.controller.status() == AnimationStatus::Dismissed {
                                    state.session = None;
                                }
                            });
                        }
                        overlay_presentation(progress, size, RunAnythingLayer::SCALE_FROM)
                    })
                    .boxed()
            }
            None => ZeroSizedBox.boxed(),
        };

        let launched = open.clone();
        store
            .read()
            .run_launcher()
            .set(Rc::new(launched));
        let open_actions = open.clone();
        let open_switcher = open.clone();
        let mut shortcuts = Shortcuts::new()
            .window(true)
            .bind_str("DoubleCtrl", move || open(String::new()))
            .bind_str(RunAnythingLayer::SWITCH_CHORD, move || {
                open_switcher(Action::SWITCHER.to_owned())
            });
        for chord in RunAnythingLayer::ACTIONS_CHORDS {
            let open_actions = open_actions.clone();
            shortcuts = shortcuts.bind_str(chord, move || open_actions(Action::PREFIX.to_string()));
        }
        shortcuts.child(
            Stack::new()
                .add_child(AnyWidget::from(this.child.clone().boxed()))
                .add_child(popup),
        )
    }
}
