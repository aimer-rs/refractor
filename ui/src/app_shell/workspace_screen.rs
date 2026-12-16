//! The screen of one workspace: its editor, or the welcome screen, with what is said to the user over it.

use aimer::{
    AnyWidget, BuildContext, ProviderContext, StatelessWidget, Widget,
};
use refractor_workspace::workspace::Workspace;

use super::menu_commands::MenuCommands;
use crate::notifications::NotificationLayer;
use crate::screen::editor::EditorScreen;
use crate::screen::workspaces::WorkspacesScreen;

/// Made under the store of the shown workspace (see [`WorkspaceHost`](super::workspace_host::WorkspaceHost)).
#[derive(Clone, StatelessWidget)]
pub struct WorkspaceScreen;

impl StatelessWidget for WorkspaceScreen {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let has_workspace = ctx.select::<Workspace, bool>(|space| space.has_workspace);
        let screen: AnyWidget = if has_workspace {
            EditorScreen.boxed()
        } else {
            WorkspacesScreen.boxed()
        };
        let notifications = NotificationLayer::new(screen);
        #[cfg(target_os = "windows")]
        let content: AnyWidget = aimer::Stack::new()
            .add_child(notifications)
            .add_child(
                aimer::Positioned::new()
                    .top(0.0)
                    .right(0.0)
                    .child(crate::components::window_caption_buttons::WindowCaptionButtons::new()),
            )
            .boxed();
        #[cfg(not(target_os = "windows"))]
        let content: AnyWidget = notifications.boxed();
        MenuCommands::new(content)
    }
}
