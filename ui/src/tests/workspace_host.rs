use std::cell::RefCell;
use std::rc::Rc;

use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use aimer::quiver::{HeadlessAimerApp, HeadlessOptions};
use aimer::style::AnimatedTheme;
use aimer::time::Duration;
use aimer::{
    AimerApp, AnyWidget, BuildContext, Key, Provider, ProviderHandle, ProviderStore, State,
    StateView, StatefulWidget, Widget, ZeroSizedBox,
};
use refractor_base::scratch::Scratch;
use refractor_base::settings::Settings;
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::workspace::Workspace;

use super::WorkspaceHost;
use crate::screen::editor::EditorScreen;
use crate::screen::editor::panel_sizes::Panel;
use crate::theme::CodeTheme;

type Log = Rc<RefCell<Vec<String>>>;

/// What a widget of the screen is like: it is kept by a key of its own that every workspace has, and holds on to the
/// workspace it was made under.
#[derive(Clone, StatefulWidget)]
struct Probe {
    key: Option<Key>,
    log: Log,
}

struct ProbeState {
    log: Log,
    made_for: String,
}

impl State<Probe> for ProbeState {
    fn create(widget: Probe) -> Self {
        Self {
            log: widget.log,
            made_for: String::new(),
        }
    }

    fn init_state(&mut self) {
        self.made_for = ProviderHandle::<Workspace>::of(BuildContext::current().get())
            .read()
            .name();
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.log = new.log;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let shown = ProviderHandle::<Workspace>::of(ctx)
            .read()
            .name();
        this.log
            .borrow_mut()
            .push(format!("made for {} shows {shown}", this.made_for));
        ZeroSizedBox
    }
}

#[test]
fn the_screen_is_made_anew_for_the_workspace_that_is_shown() {
    let scratch = Scratch::new("workspace-host");
    let folder = |name: &str| {
        let folder = std::fs::canonicalize(&scratch.0)
            .unwrap()
            .join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    };
    let (first, second) = (folder("first"), folder("second"));
    let registry = ProviderStore::new(OpenWorkspaces::new(Workspace::new(first.clone())));
    let windows = registry.handle();
    let log: Log = Rc::default();
    let probe = Probe {
        key: Some(Key::from("the-same-in-every-workspace")),
        log: Rc::clone(&log),
    };
    let widget: AnyWidget = Provider::new()
        .create(Settings::default)
        .store(registry.clone())
        .child(WorkspaceHost::new(move || probe.clone().boxed()))
        .boxed();
    let mut app: HeadlessAimerApp<_> = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(400, 300),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);
    assert_eq!(log.borrow().last().unwrap(), "made for first shows first");

    OpenWorkspaces::adopt(
        &windows,
        second.clone(),
        ProviderStore::new(Workspace::new(second)),
    );
    app.pump_frames(6);
    assert_eq!(log.borrow().last().unwrap(), "made for second shows second");

    OpenWorkspaces::switch_to(&windows, &first);
    app.pump_frames(6);
    assert_eq!(log.borrow().last().unwrap(), "made for first shows first");
    assert!(
        log.borrow().iter().all(|line| {
            line == "made for first shows first" || line == "made for second shows second"
        }),
        "no widget ever saw another workspace than its own: {:?}",
        log.borrow()
    );
}

#[test]
fn the_keyboard_is_in_the_editor_of_the_workspace_that_was_switched_to() {
    let scratch = Scratch::new("workspace-host-focus");
    let folder = |name: &str| {
        let folder = std::fs::canonicalize(&scratch.0)
            .unwrap()
            .join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "text\n").unwrap();
        folder
    };
    let workspace = |folder: &std::path::PathBuf| {
        let mut space = Workspace::new(folder.clone());
        space
            .open(&folder.join("a.txt"), Rc::new(|| {}))
            .unwrap();
        space
    };
    let (first, second) = (folder("first"), folder("second"));
    let registry = ProviderStore::new(OpenWorkspaces::new(workspace(&first)));
    let windows = registry.handle();
    let widget: AnyWidget = AnimatedTheme::new()
        .data(CodeTheme::dark())
        .duration(Duration::ZERO)
        .child(
            Provider::new()
                .create(Settings::default)
                .store(registry.clone())
                .child(WorkspaceHost::new(|| EditorScreen.boxed())),
        )
        .boxed();
    let mut app: HeadlessAimerApp<_> = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(1000, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);

    OpenWorkspaces::adopt(
        &windows,
        second.clone(),
        ProviderStore::new(workspace(&second)),
    );
    app.pump_frames(8);

    let focus = windows
        .read()
        .shown()
        .read()
        .active_document()
        .unwrap()
        .focus
        .clone();
    assert!(
        focus.has_focus(),
        "the editor of the second takes what is typed"
    );
    // Given up before the test ends: a node that still has the focus when its thread is torn down aborts it.
    focus.unfocus();
    app.pump_frames(3);
    app.send_window_event(WindowEvent::Focused(true));
    app.pump_frames(3);
}

#[test]
fn a_panel_keeps_the_size_it_was_dragged_to_when_the_workspace_is_switched() {
    let scratch = Scratch::new("workspace-host-sizes");
    let folder = |name: &str| {
        let folder = std::fs::canonicalize(&scratch.0)
            .unwrap()
            .join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    };
    let (first, second) = (folder("first"), folder("second"));
    let registry = ProviderStore::new(OpenWorkspaces::new(Workspace::new(first)));
    let windows = registry.handle();
    let widget: AnyWidget = AnimatedTheme::new()
        .data(CodeTheme::dark())
        .duration(Duration::ZERO)
        .child(
            Provider::new()
                .create(Settings::default)
                .store(registry.clone())
                .child(WorkspaceHost::new(|| EditorScreen.boxed())),
        )
        .boxed();
    let mut app: HeadlessAimerApp<_> = AimerApp::start_headless_with(
        widget,
        HeadlessOptions {
            size: PhysicalSize::new(1000, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(3);

    // The right edge of the file tree, dragged from where it is to where it is wanted.
    let mut drag = |app: &mut HeadlessAimerApp<_>, from: f64, to: f64| {
        let device_id = DeviceId::dummy();
        let at = |x| WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(x, 300.0),
        };
        let button = |state| WindowEvent::MouseInput {
            device_id,
            state,
            button: MouseButton::Left,
        };
        for event in [
            at(from),
            button(ElementState::Pressed),
            at(to),
            button(ElementState::Released),
        ] {
            app.send_window_event(event);
            app.pump_frames(1);
        }
    };
    drag(&mut app, 299.0, 399.0);
    assert_eq!(Panel::Side.size(300.0), 400.0, "the drag is remembered");

    OpenWorkspaces::adopt(
        &windows,
        second.clone(),
        ProviderStore::new(Workspace::new(second)),
    );
    app.pump_frames(8);
    drag(&mut app, 399.0, 449.0);

    assert_eq!(
        Panel::Side.size(300.0),
        450.0,
        "the edge was where it had been left"
    );
}
