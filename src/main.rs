#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]


mod fonts;
use std::any::type_name;
use std::borrow::Cow;

use aimer::console::info;
use aimer::clipboard::macos_windowing::MacosWindowing;
use aimer::quiver::window_attr::WindowAttr;
use aimer::*;
use refractor_base::settings::Settings;
use refractor_ui::app_shell::AppShell;
use refractor_workspace::open_workspaces::OpenWorkspaces;
use refractor_workspace::workspace::Workspace;

// this is the entry point of the app
#[aimer::main]
fn main() {
    
    
    
    let settings = Settings::load();
    let mut workspace = Workspace::initial();
    workspace.reconfigure_lsp(&settings, std::rc::Rc::new(|| {}));
    let workspace_path = workspace.root.as_path().to_string_lossy();

    let mut window_attr = WindowAttr::new()
        .title("Refractor")
        .inner_size(1100, 720)
        .min_inner_size(640, 400)
        .extend_into_titlebar(cfg!(target_os = "windows"))
        .titlebar_drag_height(AppShell::TITLEBAR_HEIGHT);

    if !workspace_path.is_empty() {
        let remember_key = format!(
            "refractor-main{}-{}",
            if cfg!(debug_assertions) { "-debug" } else { "" },
            workspace_path
        );
        window_attr = window_attr.remember(remember_key);
    }
    fonts::register();
    refractor_ui::app_shell::menu_commands::install();

    AimerApp::new()
        .window(window_attr)
        .setup(|| {
            // The title bar is drawn over the page, so the editor's own title strip runs to the top.
            MacosWindowing::new()
                .titlebar_transparent(true)
                // In full screen macOS shows the titlebar over the top of the page when the pointer reaches the top: the
                // lights float over the editor's own strip there, with no gray bar behind them.
                .fullscreen_titlebar_transparent(true)
                .title_hidden(true)
                .fullsize_content_view(true)
                .traffic_light_position(16.0, 14.0)
                .has_shadow(true)
                .titlebar_drag_height(50.0)
                .accepts_first_mouse(true)
                .install();
        })
        .child(
            // The settings are outside the workspace: the shell reads the theme from them, and the tabs read the
            // rest of them, and the workspace has no use for them.
            Provider::new()
                .create(move || settings.clone())
                // The workspaces are a map from folder to store; the shell publishes the store of the one that is shown.
                .create(move || OpenWorkspaces::new(workspace.clone()))
                .child(AppShell),
        )
        .run()
}
