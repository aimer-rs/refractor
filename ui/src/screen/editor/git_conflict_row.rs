//! A conflicted file in the Conflicts section of the Git panel. It has no box to select it, since a
//! conflicted file is neither committed nor stashed: pressed, it opens in the conflict resolver.
//! Resolved, it leaves the section for Changes.

use std::path::PathBuf;
use std::rc::Rc;

use aimer::input::button::Button;
use aimer::style::{LayoutSpacing, TextOverflow, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Color, Expanded, Icons, Key, ProviderContext, ProviderHandle,
    Row as Line, StatelessWidget, Widget, list,
};

use refractor_git::GitPrompt;
use refractor_workspace::workspace::Workspace;

use super::tree_view::{chevron_spacer, row_shell_with_lead};
use crate::components::icon::{icon, material};
use crate::file_icons::file_icon;
use crate::fonts;
use crate::theme::CodeTheme;

/// A conflicted file of the Git panel, by its path relative to the root.
#[derive(Clone, StatelessWidget)]
pub(super) struct GitConflictRow {
    key: Option<Key>,
    path: PathBuf,
    prompt: Rc<GitPrompt>,
}

impl GitConflictRow {
    pub(super) fn new(path: PathBuf, prompt: Rc<GitPrompt>) -> Self {
        let key = Some(Key::from(format!("conflict:{}", path.to_string_lossy())));
        Self { key, path, prompt }
    }
}

impl StatelessWidget for GitConflictRow {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let shown = ctx.select::<Workspace, bool>({
            let path = self.path.clone();
            move |space| {
                space.diff_active()
                    && space
                        .diff_session
                        .as_ref()
                        .and_then(|session| session.current_entry())
                        .is_some_and(|entry| entry.path == path)
            }
        });

        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // The folder it is in, as the row has no tree to show it.
        let folder = self
            .path
            .parent()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default();

        let (path, prompt) = (self.path.clone(), Rc::clone(&self.prompt));
        Button::new()
            .no_decor()
            .on_press(move || {
                // The resolver's diff steps through all the changes, as from a row of Changes.
                let files: Vec<_> = prompt
                    .files()
                    .into_iter()
                    .map(|entry| entry.file)
                    .collect();
                store.update(|space| space.open_working_tree_diff(&path, files.clone()));
            })
            .build(move |state| {
                let background = if shown {
                    theme.selected
                } else if state.is_hovered {
                    theme.hover
                } else {
                    Color::Transparent
                };
                let content = Line::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(6))
                    .children(list![
                        chevron_spacer(),
                        material(file_icon(&name), 16),
                        Text::new(name.clone()).text_style(
                            fonts::ui()
                                .font_size(13)
                                .color(theme.warning)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                        Expanded::new().child(
                            Text::new(folder.clone()).text_style(
                                fonts::ui()
                                    .font_size(11)
                                    .color(theme.muted)
                                    .text_overflow(TextOverflow::Ellipsis),
                            ),
                        ),
                    ]);
                // The mark is where the rows of Changes have their box.
                let mark = icon(Icons::TRIANGLE_ALERT, 15, theme.warning);
                row_shell_with_lead(mark, 0, background, content).boxed()
            })
    }
}
