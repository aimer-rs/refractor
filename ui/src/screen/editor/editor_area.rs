use super::cargo_output_panel::CargoOutputPanel;
use super::conflict_banner::ConflictBanner;
use super::diff_view::DiffView;
use super::find_bar::FindOverlay;
use super::git_log_panel::{
    GitLogPanel, PANEL_HEIGHT as GIT_LOG_HEIGHT, PANEL_MAX as GIT_LOG_MAX, PANEL_MIN as GIT_LOG_MIN,
};
use super::image_preview::ImagePreview;
use super::pane::EditorPane;
use super::problems_panel::{PANEL_HEIGHT, PANEL_MAX, PANEL_MIN, ProblemsPanel};
use super::svg_preview::SvgPreview;
use super::tab_bar::TabBar;
use super::terminal_panel::TerminalPanel;
use crate::components::rule;
use crate::fonts;
use crate::screen::settings::SettingsPage;
use crate::theme::CodeTheme;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::style::{LayoutSpacing, TextAlign, Theme};
use aimer::{
    AnyWidget, BuildContext, Column, Container, Dimension, Direction, Expanded, ProviderContext,
    ProviderHandle, Resizable, Row, SizedBox, Stack, StatelessWidget, Text, Widget,
};
use refractor_text::document::Document;
use refractor_workspace::workspace::{ProblemsTab, Workspace};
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
        let shown = ctx.select::<Workspace, Option<Rc<Document>>>(|space| {
            space.active_document().cloned()
        });
        // Whether the picture of an SVG file is shown beside its text.
        let svg_preview = ctx.select::<Workspace, bool>(|space| {
            space
                .active_document()
                .is_some_and(|document| space.svg_preview_open(document.id))
        });
        let settings = ctx.select::<Workspace, bool>(|space| space.settings_active());
        let diff_active = ctx.select::<Workspace, bool>(|space| space.diff_active());
        let doc_is_conflicted = ctx.select::<Workspace, bool>(|space| {
            let Some(doc) = space.active_document() else {
                return false;
            };
            if doc.is_image() {
                return false;
            }
            if space.change_of(&doc.path) == Some(refractor_git::Change::Conflict) {
                return true;
            }
            snapshot_has_conflict_markers(&doc.controller.snapshot())
        });
        // File problems belong to the active editor, whereas Project problems are workspace-wide
        // and stay visible even when Settings or Diff is active.
        let (problems_open_raw, problems_tab) = ctx
            .select::<Workspace, (bool, ProblemsTab)>(|space| {
                (space.problems_open, space.problems_tab)
            });
        let problems_open =
            problems_open_raw && (problems_tab == ProblemsTab::Project || (!settings && !diff_active));
        let terminal_open = ctx.select::<Workspace, bool>(|space| space.terminal_open);
        let cargo_output_open = ctx.select::<Workspace, bool>(|space| space.cargo_output_open);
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
                shown.as_ref().map(|document| document.id)
            };
            auto_save.switched(shown_tab, documents);
        }
        let store = ProviderHandle::<Workspace>::of(ctx);
        let find = store.read().find_state();
        let mut content_column: Vec<AnyWidget> = Vec::new();
        let body: AnyWidget = match shown {
            _ if settings => SettingsPage.notype(),
            _ if diff_active => DiffView.notype(),
            Some(document) => {
                if document.is_image() {
                    // A picture has no text: it is shown, and there is nothing to find in it.
                    ImagePreview::new(document.id, document.path.clone()).notype()
                } else {
                    // The Find bar and LSP badge float over the top-right corner of the text; opening
                    // Find smoothly pushes the LSP badge down so it is never obscured.
                    let text_stack = Stack::new()
                        .add_child(EditorPane::new(Rc::clone(&document)))
                        .add_child(FindOverlay::new(find));
                    let text: AnyWidget = if doc_is_conflicted {
                        Column::new()
                            .children([
                                ConflictBanner::new(document.path.clone()).boxed(),
                                Expanded::new().child(text_stack).boxed(),
                            ])
                            .boxed()
                    } else {
                        text_stack.boxed()
                    };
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
        if cargo_output_open {
            // Standalone read-only Cargo output panel under the editor, whose top edge is dragged to resize.
            content_column.push(
                Container::new()
                    .color(theme.editor)
                    .child(
                        Resizable::new()
                            .height(CargoOutputPanel::PANEL_HEIGHT)
                            .width(f32::MAX)
                            .min_height(CargoOutputPanel::PANEL_MIN)
                            .max_height(CargoOutputPanel::PANEL_MAX)
                            .handle_thickness(10.0)
                            .handle_outset(4.0)
                            .direction(Direction::TOP)
                            .child(CargoOutputPanel),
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

/// Scans a [`aimer::input::input::TextSnapshot`] line-by-line for git conflict markers without
/// copying the whole file buffer.
fn snapshot_has_conflict_markers(snap: &aimer::input::input::TextSnapshot) -> bool {
    let mut state = 0u8;
    let lines = snap.line_count();
    for i in 0..lines {
        let range = snap.line_range(i);
        let mut end = range.end;
        if end > range.start && snap.byte_at(end - 1) == Some(b'\n') {
            end -= 1;
        }
        if end > range.start && snap.byte_at(end - 1) == Some(b'\r') {
            end -= 1;
        }
        let len = end.saturating_sub(range.start);
        if len < 7 {
            continue;
        }
        // Only inspect the first 7 bytes of each line (zero-copy prefix check).
        let prefix = snap.slice(range.start..range.start + 7);
        match state {
            0 if prefix.as_ref() == "<<<<<<<" => state = 1,
            1 if len == 7 && prefix.as_ref() == "=======" => state = 2,
            2 if prefix.as_ref() == ">>>>>>>" => return true,
            _ => {}
        }
    }
    false
}
