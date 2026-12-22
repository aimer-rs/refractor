//! Integration tests for Windows extended titlebar caption buttons and unclaimed drag regions
//! across both `EditorScreen` and `WorkspacesScreen`.

#![cfg(target_os = "windows")]

use std::cell::Cell;
use std::rc::Rc;

use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::quiver::windows::host::{Request, WindowCommand, drain, mark_maximized, mark_open};
use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use aimer::quiver::{HeadlessOptions, WindowId};
use aimer::{AimerApp, AnyWidget, Dimension, Provider, SizedBox, Stack, Widget};
use refractor_base::scratch::Scratch;
use refractor_base::settings::Settings;
use refractor_ui::app_shell::AppShell;
use refractor_workspace::workspace::Workspace;

fn build_shell_with_fallback(space: Workspace) -> (AnyWidget, Rc<Cell<u32>>) {
    let fallback_hits = Rc::new(Cell::new(0));
    let hits = Rc::clone(&fallback_hits);
    let fallback = GestureDetector::new()
        .on_gesture(move |event: GestureEvent| {
            if matches!(event, GestureEvent::TapDown { .. }) {
                hits.set(hits.get() + 1);
            }
        })
        .child(
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0)),
        );
    let root = Provider::new()
        .create(Settings::default)
        .create(move || space.clone())
        .child(
            Stack::new()
                .add_child(fallback)
                .add_child(AppShell),
        )
        .boxed();
    (root, fallback_hits)
}

fn click<W: Widget + 'static>(app: &mut aimer::quiver::HeadlessAimerApp<W>, x: f64, y: f64) {
    let device_id = DeviceId::dummy();
    app.send_window_event(WindowEvent::CursorMoved {
        device_id,
        position: PhysicalPosition::new(x, y),
    });
    for state in [ElementState::Pressed, ElementState::Released] {
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state,
            button: MouseButton::Left,
        });
    }
    app.pump_frames(1);
}

#[test]
fn editor_screen_titlebar_keeps_drag_strips_unclaimed_and_routes_caption_buttons() {
    mark_open(WindowId::MAIN);
    mark_maximized(WindowId::MAIN, false);

    let scratch = Scratch::new("win-titlebar-editor");
    let _file = scratch.file("main.rs", "fn main() {}\n");
    let space = Workspace::new(scratch.0.clone());

    let (root, fallback_hits) = build_shell_with_fallback(space);
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(1000, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(2);
    drain();

    assert_eq!(AppShell::TITLEBAR_HEIGHT, 39.0);

    // 1. Sidebar header strip and empty tab bar strip (including drag gap before caption buttons)
    //    must fall through unclaimed so Aimer starts native window drag / double-click maximize.
    click(&mut app, 120.0, 18.0);
    click(&mut app, 600.0, 18.0);
    click(&mut app, 845.0, 18.0);
    assert_eq!(
        fallback_hits.get(),
        3,
        "empty sidebar header, tab bar, and drag gap presses must stay unclaimed"
    );

    // 2. Top-right caption buttons (x = 862..1000, 46px each) must claim clicks and emit window commands.
    //    Minimize center: 862 + 23 = 885
    //    Maximize center: 862 + 69 = 931
    //    Close center:    862 + 115 = 977
    click(&mut app, 885.0, 19.0);
    click(&mut app, 931.0, 19.0);
    click(&mut app, 977.0, 19.0);
    assert_eq!(
        fallback_hits.get(),
        3,
        "caption button clicks must be claimed and not fall through to window drag"
    );

    let commands: Vec<WindowCommand> = drain()
        .into_iter()
        .filter_map(|req| match req {
            Request::Command(WindowId::MAIN, cmd) => Some(cmd),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands,
        vec![
            WindowCommand::SetMinimized(true),
            WindowCommand::ToggleMaximized,
            WindowCommand::Close,
        ]
    );

    // 3. Flipping maximized state + resizing must keep the maximize/restore button responsive.
    mark_maximized(WindowId::MAIN, true);
    app.send_window_event(WindowEvent::Resized(PhysicalSize::new(1280, 800)));
    app.pump_frames(2);
    drain();

    // Maximize/Restore button is now at 1280 - 138 + 69 = 1211.
    click(&mut app, 1211.0, 19.0);
    let after_resize: Vec<WindowCommand> = drain()
        .into_iter()
        .filter_map(|req| match req {
            Request::Command(WindowId::MAIN, cmd) => Some(cmd),
            _ => None,
        })
        .collect();
    assert_eq!(after_resize, vec![WindowCommand::ToggleMaximized]);
    mark_maximized(WindowId::MAIN, false);
}

#[test]
fn workspaces_screen_titlebar_exposes_caption_buttons_and_unclaimed_top_drag_strip() {
    mark_open(WindowId::MAIN);
    mark_maximized(WindowId::MAIN, false);

    let space = Workspace::empty();
    let (root, fallback_hits) = build_shell_with_fallback(space);
    let mut app = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(1000, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(2);
    drain();

    // Unclaimed top strip press on welcome screen.
    click(&mut app, 400.0, 18.0);
    assert_eq!(
        fallback_hits.get(),
        1,
        "welcome screen top strip press must stay unclaimed for window drag"
    );

    // Top-right caption buttons on welcome screen.
    click(&mut app, 885.0, 19.0);
    click(&mut app, 931.0, 19.0);
    click(&mut app, 977.0, 19.0);
    assert_eq!(
        fallback_hits.get(),
        1,
        "welcome screen caption buttons must claim presses"
    );

    let commands: Vec<WindowCommand> = drain()
        .into_iter()
        .filter_map(|req| match req {
            Request::Command(WindowId::MAIN, cmd) => Some(cmd),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands,
        vec![
            WindowCommand::SetMinimized(true),
            WindowCommand::ToggleMaximized,
            WindowCommand::Close,
        ]
    );
}
