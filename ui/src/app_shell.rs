mod file_opener;
mod link_opener;
pub mod menu_commands;
mod workspace_host;
mod workspace_screen;

pub(crate) use self::file_opener::pick_folder_for_new_window;

use self::file_opener::FileOpener;
use self::workspace_host::WorkspaceHost;
use self::workspace_screen::WorkspaceScreen;
use crate::components::window_caption_buttons::WindowCaptionButtons;
use crate::theme::CodeTheme;
use aimer::animation::curves;
use aimer::style::AnimatedTheme;
use aimer::time::Duration;
use aimer::*;
use refractor_base::settings::{Settings, ThemeMode};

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
        AnimatedTheme::new()
            .data(CodeTheme::for_mode(mode))
            .duration(Duration::from_millis(300))
            .curve(curves::EASE_IN_OUT)
            .child(FileOpener::new(WorkspaceHost::new(|| {
                WorkspaceScreen.boxed()
            })))
    }
}
