//! Embedded terminal viewport inside the bottom panel, backed by `saltty::widget::TerminalView`.

use std::sync::Arc;

use aimer::style::Theme;
use aimer::{
    BuildContext, Container, Dimension, Key, ProviderContext, ProviderHandle, SizedBox,
    StatelessWidget, Text, Widget,
};
use saltty::widget::TerminalView;

use refractor_workspace::workspace::Workspace;
use refractor_base::settings::Settings;
use crate::ui::terminal_theme::terminal_theme;
use crate::ui::fonts;
use crate::ui::theme::CodeTheme;

/// Renders the active terminal session using JetBrains Mono and Refractor's active `CodeTheme`.
///
/// Only watches the active terminal id, font size, and theme, so PTY output never rebuilds this
/// widget; `TerminalView` paints directly from its `Arc<TerminalSession>`.
#[derive(Clone, StatelessWidget)]
pub struct TerminalPane;

impl TerminalPane {
    /// Inner padding around the terminal cell grid, in logical pixels.
    const PADDING: f32 = 8.0;
}

impl StatelessWidget for TerminalPane {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let font_size = ctx.select::<Settings, u32>(|settings| settings.font_size());
        let active_id = ctx.select::<Workspace, Option<u64>>(|space| space.active_terminal_id());
        let store = ProviderHandle::<Workspace>::of(ctx);

        let session = active_id.and_then(|id| {
            store
                .read()
                .terminals()
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| (tab.id, Arc::clone(&tab.session)))
        });

        let Some((id, session)) = session else {
            return Container::new()
                .color(theme.editor)
                .child(
                    Text::new("No active terminal session")
                        .text_style(fonts::ui().font_size(13).color(theme.muted)),
                )
                .boxed();
        };

        let title_store = store.clone();
        let exit_store = store.clone();
        let focus_node = store.read().terminal_focus();

        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(
                TerminalView::new(session)
                    .with_key(Key::from(("terminal-session", id)))
                    .focus_node(focus_node)
                    .font_family(fonts::code_family())
                    .font_size(font_size as f32)
                    .theme(terminal_theme(&theme))
                    .padding(Self::PADDING)
                    .handle_zoom_locally(false)
                    .auto_focus(false)
                    .on_title_change(move |title| {
                        let changed = title_store
                            .read()
                            .terminals()
                            .iter()
                            .find(|tab| tab.id == id)
                            .is_some_and(|tab| {
                                let trimmed = title.trim();
                                !trimmed.is_empty() && tab.title != trimmed
                            });
                        if changed {
                            title_store.update(|space| {
                                space.set_terminal_title(id, title);
                            });
                        }
                    })
                    .on_exit(move || {
                        exit_store.update(|space| space.close_terminal(id));
                    }),
            )
    }
}
