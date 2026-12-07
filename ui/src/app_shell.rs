mod file_opener;
pub mod menu_commands;

use self::file_opener::FileOpener;
use self::menu_commands::MenuCommands;
use crate::components::window_caption_buttons::WindowCaptionButtons;
use crate::notifications::NotificationLayer;
use crate::screen::editor::EditorScreen;
use crate::screen::workspaces::WorkspacesScreen;
use crate::theme::CodeTheme;
use aimer::animation::curves;
use aimer::style::AnimatedTheme;
use aimer::time::Duration;
use aimer::*;
use refractor_base::settings::{Settings, ThemeMode};
use refractor_workspace::workspace::Workspace;

/// Provides the theme to the tree, and opens the files the app is asked to open.
#[derive(Clone, StatelessWidget)]
pub struct AppShell;

impl AppShell {
    /// Logical height of the top titlebar strip (tab bar / sidebar header plus its 1px divider).
    pub const TITLEBAR_HEIGHT: f32 = WindowCaptionButtons::TITLEBAR_HEIGHT;
}

impl StatelessWidget for AppShell {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        // The theme is the user's choice, and the change of it fades over the duration below.
        let mode = ctx.select::<Settings, ThemeMode>(|settings| settings.theme());
        let has_workspace = ctx.select::<Workspace, bool>(|space| space.has_workspace);
        let screen: AnyWidget = if has_workspace {
            EditorScreen.boxed()
        } else {
            WorkspacesScreen.boxed()
        };
        let notifications = NotificationLayer::new(screen);
        #[cfg(target_os = "windows")]
        let content: AnyWidget = Stack::new()
            .add_child(notifications)
            .add_child(
                Positioned::new()
                    .top(0.0)
                    .right(0.0)
                    .child(WindowCaptionButtons::new()),
            )
            .boxed();
        #[cfg(not(target_os = "windows"))]
        let content: AnyWidget = notifications.boxed();
        AnimatedTheme::new()
            .data(CodeTheme::for_mode(mode))
            .duration(Duration::from_millis(300))
            .curve(curves::EASE_IN_OUT)
            .child(MenuCommands::new(FileOpener::new(content)))
    }
}
