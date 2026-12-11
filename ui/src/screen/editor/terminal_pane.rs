//! Embedded terminal viewport inside the bottom panel, backed by `saltty::widget::TerminalView`.

use std::sync::Arc;

use aimer::style::Theme;
use aimer::{
    BuildContext, Container, Dimension, Key, ProviderContext, ProviderHandle, SizedBox, Stack,
    StatelessWidget, Text, Widget,
};
use saltty::widget::{ScrollMode, ScrollSettings, TerminalView};

use refractor_workspace::workspace::{Workspace, notifier};
use refractor_base::settings::Settings;
use crate::terminal_theme::terminal_theme;
use crate::fonts;
use crate::theme::CodeTheme;

use super::terminal_link_overlay::TerminalLinkOverlay;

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
        let nav_store = store.clone();
        let (focus_node, workspace_root) = {
            let space = store.read();
            (space.terminal_focus(), space.root.clone())
        };
        let overlay_session = Arc::clone(&session);

        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(
                Stack::new()
                    .add_child(
                        TerminalView::new(session)
                            .scroll_settings(ScrollSettings::new(ScrollMode::Line, 1.0))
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
                    .add_child(TerminalLinkOverlay::new(
                        overlay_session,
                        workspace_root,
                        fonts::code_family(),
                        font_size as f32,
                        Self::PADDING,
                        theme.editor,
                        theme.link,
                        theme.link_hover,
                        move |link| {
                            let notify = notifier(&nav_store);
                            nav_store.update(|space| {
                                let opened = match link.line {
                                    Some(line) => {
                                        let col = link.column.unwrap_or(1).saturating_sub(1);
                                        space.go_to_line(&link.path, line, col, 0, notify)
                                    }
                                    None => space.open(&link.path, notify),
                                };
                                if opened.is_ok() {
                                    space.focus_editor();
                                }
                            });
                        },
                    )),
            )
    }
}
