use super::breadcrumb::Breadcrumb;
use super::diff_view::DiffView;
use super::find_bar::FindOverlay;
use super::image_preview::ImagePreview;
use super::git_log_panel::{
    GitLogPanel, PANEL_HEIGHT as GIT_LOG_HEIGHT, PANEL_MAX as GIT_LOG_MAX,
    PANEL_MIN as GIT_LOG_MIN,
};
use super::pane::EditorPane;
use super::problems_panel::{PANEL_HEIGHT, PANEL_MAX, PANEL_MIN, ProblemsPanel};
use super::tab_bar::TabBar;
use super::svg_preview::SvgPreview;
use super::terminal_panel::TerminalPanel;
use refractor_text::document::Document;
use crate::components::rule;
use crate::fonts;
use crate::screen::settings::SettingsPage;
use crate::theme::CodeTheme;
use refractor_workspace::workspace::Workspace;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::{LayoutSpacing, TextAlign, Theme};
use aimer::{
    AnyWidget, BuildContext, Column, Container, Dimension, Direction, Expanded, ProviderContext,
    ProviderHandle, Resizable, Row, SizedBox, Stack, StatelessWidget, Text, Widget,
};
use std::path::PathBuf;
use std::rc::Rc;

/// How far the language server's mark floats from the top and the right of the editor, in logical pixels.

/// The right side: the tabs of the open files, and the one being edited under them with where it is,
/// or a note that nothing is open.
///
/// Only which document is shown is watched here, so typing does not rebuild it. The text and the
/// caret are the document's, and the text area follows them itself.
#[derive(Clone, StatelessWidget)]
pub struct EditorArea;

impl StatelessWidget for EditorArea {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let shown = ctx.select::<Workspace, Option<(Rc<Document>, PathBuf)>>(|space| {
            space
                .active_document()
                .map(|document| (Rc::clone(document), space.relative(&document.path)))
        });
        // Whether the picture of an SVG file is shown beside its text.
        let svg_preview = ctx.select::<Workspace, bool>(|space| {
            space
                .active_document()
                .is_some_and(|document| space.svg_preview_open(document.id))
        });
        let settings = ctx.select::<Workspace, bool>(|space| space.settings_active());
        let diff_active = ctx.select::<Workspace, bool>(|space| space.diff_active());
        // The panel of problems is of a file, so it is not shown under the settings or diff view.
        let problems_open = ctx.select::<Workspace, bool>(|space| space.problems_open)
            && !settings
            && !diff_active;
        let terminal_open = ctx.select::<Workspace, bool>(|space| space.terminal_open);
        let git_log_open = ctx.select::<Workspace, bool>(|space| space.git_log_open);
        // The tab that is shown, which is how a file that was left is known: it loses the focus, as the settings may say it is saved for.
        {
            let space = ProviderHandle::<Workspace>::of(ctx);
            let (auto_save, documents) = {
                let space = space.read();
                (space.auto_save(), space.documents.clone())
            };
            let shown_tab = if settings {
                Some(Workspace::SETTINGS_TAB)
            } else if diff_active {
                Some(Workspace::DIFF_TAB)
            } else {
                shown.as_ref().map(|(document, _)| document.id)
            };
            auto_save.switched(shown_tab, documents);
        }
        let store = ProviderHandle::<Workspace>::of(ctx);
        let find = store.read().find_state();
        let mut content_column: Vec<AnyWidget> = Vec::new();
        let body: AnyWidget = match shown {
            _ if settings => SettingsPage.notype(),
            _ if diff_active => DiffView.notype(),
            Some((document, path)) => {
                content_column.push(Breadcrumb::new(Rc::clone(&document), path).boxed());
                if document.is_image() {
                    // A picture has no text: it is shown, and there is nothing to find in it.
                    ImagePreview::new(document.id, document.path.clone()).notype()
                } else {
                    // The Find bar and LSP badge float over the top-right corner of the text; opening
                    // Find smoothly pushes the LSP badge down so it is never obscured.
                    let text = Stack::new()
                        .add_child(EditorPane::new(Rc::clone(&document)))
                        .add_child(FindOverlay::new(find));
                    if svg_preview {
                        // The picture the text draws, beside it, as wide as the text.
                        Row::new()
                            .children([
                                Expanded::new()
                                    .child(
                                        SizedBox::new()
                                            .height(Dimension::Percent(100.0))
                                            .box_child(text),
                                    )
                                    .boxed(),
                                rule::vertical(theme.divider).boxed(),
                                Expanded::new()
                                    .child(
                                        SizedBox::new()
                                            .height(Dimension::Percent(100.0))
                                            .box_child(SvgPreview::new(document)),
                                    )
                                    .boxed(),
                            ])
                            .notype()
                    } else {
                        text.notype()
                    }
                }
            }
            None => SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .box_child(
                    Container::new()
                        .padding(LayoutSpacing::all(40))
                        .child(
                            Text::new("Open a file from the sidebar")
                                .text_align(TextAlign::MidCenter)
                                .text_style(fonts::ui().font_size(14).color(theme.muted)),
                        ),
                ),
        };
        content_column.push(Expanded::new().child(body).boxed());
        if problems_open {
            // The panel of problems, under the editor, whose top edge is dragged to resize.
            content_column.push(
                Container::new()
                    .color(theme.editor)
                    .child(
                        Resizable::new()
                            .height(PANEL_HEIGHT)
                            .width(f32::MAX)
                            .min_height(PANEL_MIN)
                            .max_height(PANEL_MAX)
                            .handle_thickness(10.0)
                            .handle_outset(4.0)
                            .direction(Direction::TOP)
                            .child(ProblemsPanel),
                    )
                    .boxed(),
            );
        }
        if terminal_open {
            // Standalone terminal panel under the editor, whose top edge is dragged to resize.
            content_column.push(
                Container::new()
                    .color(theme.editor)
                    .child(
                        Resizable::new()
                            .height(TerminalPanel::PANEL_HEIGHT)
                            .width(f32::MAX)
                            .min_height(TerminalPanel::PANEL_MIN)
                            .max_height(TerminalPanel::PANEL_MAX)
                            .handle_thickness(10.0)
                            .handle_outset(4.0)
                            .direction(Direction::TOP)
                            .child(TerminalPanel),
                    )
                    .boxed(),
            );
        }
        if git_log_open {
            // Standalone Git Log bottom panel, whose top edge is dragged to resize.
            content_column.push(
                Container::new()
                    .color(theme.editor)
                    .child(
                        Resizable::new()
                            .height(GIT_LOG_HEIGHT)
                            .width(f32::MAX)
                            .min_height(GIT_LOG_MIN)
                            .max_height(GIT_LOG_MAX)
                            .handle_thickness(10.0)
                            .handle_outset(4.0)
                            .direction(Direction::TOP)
                            .child(GitLogPanel),
                    )
                    .boxed(),
            );
        }
        // Keep `TabBar` outside this `GestureDetector` so presses in the empty titlebar strip
        // remain unclaimed and can drag the window.
        let clear_store = store.clone();
        let editor_body = GestureDetector::new()
            .on_gesture(move |event: GestureEvent| {
                if matches!(event, GestureEvent::TapDown { .. })
                    && !clear_store.read().selected_entries.is_empty()
                {
                    clear_store.update(|space| space.clear_selection());
                }
            })
            .child(Column::new().children(content_column));
        Container::new().color(theme.editor).child(
            Column::new().children([TabBar.boxed(), Expanded::new().child(editor_body).boxed()]),
        )
    }
}
