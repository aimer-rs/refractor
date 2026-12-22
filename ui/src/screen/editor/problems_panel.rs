//! The panel under the editor that lists the problems the language server found in the active file
//! (`File`, `CmdOrCtrl+P`) or across the entire workspace (`Project`, `CmdOrCtrl+Shift+P`), worst
//! first. A click on a problem opens its file (if needed) and jumps the caret to it.

use std::path::{Path, PathBuf};

use crate::components::icon::{icon, material};
use crate::components::pad::pad;
use crate::components::rule;
use crate::file_icons::file_icon;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, FontWeight, LayoutSpacing,
    TextOverflow, Theme,
};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Column, Container, Dimension, Expanded,
    Icons, ProviderContext, ProviderHandle, Row, Scrollable, SizedBox, StatelessWidget, Widget,
    ZeroSizedBox,
};
use refractor_lsp::{FileProblems, Problem, ProjectProblem, Status, Summary, Weight};
use refractor_workspace::workspace::{ProblemsTab, Workspace, notifier};

/// How tall the header of the panel is, and each row of the list.
const HEADER_HEIGHT: u32 = 30;
const ROW_HEIGHT: u32 = 26;
const FILE_HEADER_HEIGHT: u32 = 26;
/// How tall the panel starts, and the limits of dragging its top edge, in logical pixels.
pub const PANEL_HEIGHT: f32 = 220.0;
pub const PANEL_MIN: f32 = 90.0;
pub const PANEL_MAX: f32 = 640.0;

/// The icon and the color a weight is drawn in.
fn mark_of(weight: Weight, theme: &CodeTheme) -> (&'static aimer::svg::StaticSvg, Color) {
    match weight {
        Weight::Error => (Icons::CIRCLE_X, theme.warning),
        Weight::Warning => (Icons::TRIANGLE_ALERT, theme.caution),
        Weight::Weak => (Icons::INFO, theme.muted),
    }
}

/// How many problems of each weight a list has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Tally {
    errors: usize,
    warnings: usize,
    weak: usize,
}

impl Tally {
    fn from_tuple((errors, warnings, weak): (usize, usize, usize)) -> Self {
        Self {
            errors,
            warnings,
            weak,
        }
    }

    fn total(self) -> usize {
        self.errors + self.warnings + self.weak
    }
}

#[cfg(test)]
fn tally(problems: &[Problem]) -> Tally {
    let count = |weight| {
        problems
            .iter()
            .filter(|problem| problem.weight == weight)
            .count()
    };
    Tally {
        errors: count(Weight::Error),
        warnings: count(Weight::Warning),
        weak: count(Weight::Weak),
    }
}

fn tally_project_problems(problems: &[ProjectProblem]) -> Tally {
    let mut counts = Tally::default();
    for problem in problems {
        match problem.weight {
            Weight::Error => counts.errors += 1,
            Weight::Warning => counts.warnings += 1,
            Weight::Weak => counts.weak += 1,
        }
    }
    counts
}

/// What the File tab says when it has no problems to list: that there are none when the server has
/// looked, and otherwise why it has nothing to say yet.
fn empty_text(summary: Option<&Summary>) -> String {
    let Some(summary) = summary else {
        return "The language server does not look at this file".to_owned();
    };
    match (&summary.status, &summary.progress) {
        (Some(Status::Ready), None) => "No problems found".to_owned(),
        _ => summary
            .label()
            .unwrap_or_else(|| "The language server does not look at this file".to_owned()),
    }
}

/// What the Project tab says when it has no problems to list.
fn empty_project_text(summary: Option<&Summary>) -> String {
    let Some(summary) = summary else {
        return "No language server is running".to_owned();
    };
    match (&summary.status, &summary.progress) {
        (Some(Status::Ready), None) => "No problems found in project".to_owned(),
        _ => summary
            .label()
            .unwrap_or_else(|| "No language server is running".to_owned()),
    }
}

/// Splits `path` into `(file_name, parent_dir_display)` relative to `root` when possible.
fn relative_parts(path: &Path, root: &Path) -> (String, Option<String>) {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let name = rel
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string_lossy().into_owned());
    let dir = rel
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    (name, dir)
}

/// The panel: an editor-style tabbed header (`File` / `Project`) with problem counts and a close
/// button, and under that the scrollable problem list.
#[derive(Clone, StatelessWidget)]
pub struct ProblemsPanel;

impl StatelessWidget for ProblemsPanel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let active_tab = ctx.select::<Workspace, ProblemsTab>(|space| space.problems_tab);
        let file_counts = Tally::from_tuple(
            ctx.select::<Workspace, (usize, usize, usize)>(|space| space.file_problem_counts()),
        );
        let project_counts =
            Tally::from_tuple(ctx.select::<Workspace, (usize, usize, usize)>(|space| {
                space.project_problem_counts()
            }));

        let active_counts = match active_tab {
            ProblemsTab::File => file_counts,
            ProblemsTab::Project => project_counts,
        };

        let small = fonts::ui().font_size(12).color(theme.muted);
        let mut header: Vec<AnyWidget> = vec![
            scope_tab(
                "File",
                file_counts.total(),
                active_tab == ProblemsTab::File,
                ProblemsTab::File,
                theme,
                store,
            )
            .notype(),
            scope_tab(
                "Project",
                project_counts.total(),
                active_tab == ProblemsTab::Project,
                ProblemsTab::Project,
                theme,
                store,
            )
            .notype(),
        ];

        let mut tallies: Vec<AnyWidget> = Vec::new();
        for (weight, count) in [
            (Weight::Error, active_counts.errors),
            (Weight::Warning, active_counts.warnings),
            (Weight::Weak, active_counts.weak),
        ] {
            if count > 0 {
                let (glyph, color) = mark_of(weight, &theme);
                tallies.push(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(4))
                        .children([
                            icon(glyph, 13, color).boxed(),
                            Text::new(count.to_string())
                                .text_style(small.clone())
                                .boxed(),
                        ])
                        .notype(),
                );
            }
        }
        if !tallies.is_empty() {
            header.push(
                Container::new()
                    .padding(pad(0, 0, 0, 12))
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(10))
                            .children(tallies),
                    )
                    .notype(),
            );
        }
        header.push(Expanded::new().child(ZeroSizedBox).notype());
        header.push(
            Container::new()
                .padding(pad(0, 8, 0, 4))
                .child(close_button(store, theme))
                .notype(),
        );

        let list: AnyWidget = match active_tab {
            ProblemsTab::File => {
                let problems = ctx.select::<Workspace, Vec<Problem>>(Workspace::problems);
                let summary = ctx.select::<Workspace, Option<Summary>>(Workspace::lsp_summary);
                if problems.is_empty() {
                    empty_view(empty_text(summary.as_ref()), theme)
                } else {
                    let rows: Vec<AnyWidget> = problems
                        .into_iter()
                        .map(|problem| ProblemRow { problem }.notype())
                        .collect();

                    // let list  = Column::new().list(problems).builder(|problem | ProblemRow {problem});
                    Scrollable::new()
                        .vertical_scroll_bar(None)
                        .box_child(
                            Container::new()
                                .padding(pad(2, 0, 8, 0))
                                .child(Column::new().children(rows)),
                        )
                }
            }
            ProblemsTab::Project => {
                let files =
                    ctx.select::<Workspace, Vec<FileProblems>>(|space| space.project_problems());
                let summary =
                    ctx.select::<Workspace, Option<Summary>>(|space| space.lsp_workspace_summary());
                let root = ctx.select::<Workspace, PathBuf>(|space| space.root.clone());
                if files.is_empty() {
                    empty_view(empty_project_text(summary.as_ref()), theme)
                } else {
                    let mut rows: Vec<AnyWidget> = Vec::new();
                    for group in files {
                        let group_counts = tally_project_problems(&group.problems);
                        rows.push(
                            FileGroupHeader {
                                path: group.path,
                                root: root.clone(),
                                counts: group_counts,
                            }
                            .notype(),
                        );
                        for problem in group.problems {
                            rows.push(ProjectProblemRow { problem }.notype());
                        }
                    }
                    Scrollable::new()
                        .vertical_scroll_bar(None)
                        .box_child(
                            Container::new()
                                .padding(pad(2, 0, 8, 0))
                                .child(Column::new().children(rows)),
                        )
                }
            }
        };

        Container::new().color(theme.editor).child(
            Column::new().children([
                rule::horizontal(theme.divider).boxed(),
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(HEADER_HEIGHT)
                    .box_child(
                        Container::new().color(theme.bar).child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .children(header),
                        ),
                    )
                    .boxed(),
                rule::horizontal(theme.divider).boxed(),
                Expanded::new().child(list).boxed(),
            ]),
        )
    }
}

/// Empty-state message inside the panel body.
fn empty_view(message: String, theme: CodeTheme) -> AnyWidget {
    Container::new()
        .padding(pad(12, 14, 0, 14))
        .child(Text::new(message).text_style(fonts::ui().font_size(13).color(theme.muted)))
        .notype()
}

/// One scope tab (`File` or `Project`) styled consistently with the editor tab bar (`tab.rs`):
/// `theme.bar` base, `theme.marker.blend(theme.bar, 0.9)` active background, `2px` `theme.marker`
/// bottom border when active, and a right-hand vertical `theme.divider`.
fn scope_tab(
    title: &'static str,
    count: usize,
    active: bool,
    tab: ProblemsTab,
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
) -> impl Widget {
    let base_bg = if active {
        theme.marker.blend(theme.bar, 0.9)
    } else {
        theme.bar
    };
    let mut look = BoxDecoration::new().background_color(base_bg);
    if active {
        look = look.border(
            BoxBorder::new().bottom(
                BorderSlice::new()
                    .color(theme.marker)
                    .style(BorderStyle::Solid)
                    .stroke(2.0),
            ),
        );
    }
    let button = Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.select_problems_tab(tab)))
        .build(move |state| {
            let fg = if active || state.is_hovered {
                theme.text
            } else {
                theme.muted
            };
            let mut cells: Vec<AnyWidget> = vec![
                Text::new(title)
                    .text_style(
                        fonts::ui()
                            .font_size(12)
                            .font_weight(if active {
                                FontWeight::Bold
                            } else {
                                FontWeight::Normal
                            })
                            .color(fg),
                    )
                    .notype(),
            ];
            if count > 0 {
                cells.push(
                    Text::new(count.to_string())
                        .text_style(fonts::ui().font_size(11).color(theme.muted))
                        .notype(),
                );
            }
            Container::new()
                .padding(pad(0, 12, 0, 12))
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(6))
                        .children(cells),
                )
        });

    SizedBox::new().height(HEADER_HEIGHT).box_child(
        Row::new().children([
            Container::new()
                .height(HEADER_HEIGHT)
                .decoration(look)
                .child(Center::new().child(button))
                .boxed(),
            rule::vertical(theme.divider).boxed(),
        ]),
    )
}

/// The button at the end of the header that shuts the panel.
fn close_button(store: ProviderHandle<Workspace>, theme: CodeTheme) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(move || store.update(|space| space.close_problems()))
        .build(move |state| {
            Container::new()
                .margin(LayoutSpacing::vertical(2))
                .padding(pad(4, 5, 4, 5))
                .decoration([
                    BorderRadius::all(5).notype(),
                    if state.is_hovered {
                        theme.hover
                    } else {
                        Color::Transparent
                    }
                    .notype(),
                ])
                .child(Center::new().child(icon(
                    Icons::X,
                    18,
                    if state.is_hovered {
                        theme.text
                    } else {
                        theme.muted
                    },
                )))
        })
}

/// File group header row in the Project tab: file icon, name, relative directory, and per-file
/// severity counts. Clicking opens the file.
#[derive(Clone, StatelessWidget)]
struct FileGroupHeader {
    path: PathBuf,
    root: PathBuf,
    counts: Tally,
}

impl StatelessWidget for FileGroupHeader {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let path = self.path.clone();
        let (name, dir) = relative_parts(&self.path, &self.root);
        let counts = self.counts;
        Button::new()
            .no_decor()
            .on_press(move || {
                let notify = notifier(&store);
                store.update(|space| {
                    let _ = space.open(&path, notify);
                });
            })
            .build(move |state| {
                let background = if state.is_hovered {
                    theme.hover
                } else {
                    Color::Transparent
                };
                let small = fonts::ui().font_size(12).color(theme.muted);
                let mut cells: Vec<AnyWidget> = vec![
                    material(file_icon(&name), 14).notype(),
                    Text::new(name.clone())
                        .text_style(
                            fonts::ui()
                                .font_size(12)
                                .font_weight(FontWeight::Bold)
                                .color(theme.text),
                        )
                        .notype(),
                ];
                if let Some(dir) = &dir {
                    cells.push(
                        Expanded::new()
                            .child(
                                Text::new(dir.clone()).text_style(
                                    small
                                        .clone()
                                        .text_overflow(TextOverflow::Ellipsis),
                                ),
                            )
                            .notype(),
                    );
                } else {
                    cells.push(Expanded::new().child(ZeroSizedBox).notype());
                }
                for (weight, count) in [
                    (Weight::Error, counts.errors),
                    (Weight::Warning, counts.warnings),
                    (Weight::Weak, counts.weak),
                ] {
                    if count > 0 {
                        let (glyph, color) = mark_of(weight, &theme);
                        cells.push(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(3))
                                .children([
                                    icon(glyph, 12, color).boxed(),
                                    Text::new(count.to_string())
                                        .text_style(small.clone())
                                        .boxed(),
                                ])
                                .notype(),
                        );
                    }
                }
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(FILE_HEADER_HEIGHT)
                    .box_child(
                        Container::new()
                            .width(Dimension::Percent(100.0))
                            .padding(pad(0, 14, 0, 14))
                            .decoration([background.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(8))
                                    .children(cells),
                            ),
                    )
            })
    }
}

/// One problem of the active file: its weight, what it says, its code and where it is. A click
/// takes the caret to it.
#[derive(Clone, StatelessWidget)]
struct ProblemRow {
    problem: Problem,
}

impl StatelessWidget for ProblemRow {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let problem = self.problem.clone();
        Button::new()
            .no_decor()
            .on_press({
                let at = problem.at;
                move || {
                    // The document is read out of the workspace and gone to outside any update of it: going
                    // there is not a change of the workspace.
                    let document = store.read().active_document().cloned();
                    if let Some(document) = document {
                        document.go_to(at);
                    }
                }
            })
            .build(move |state| {
                problem_row_content(
                    problem.weight,
                    problem.headline(),
                    problem.code.as_deref(),
                    problem.line,
                    problem.column,
                    14,
                    state.is_hovered,
                    theme,
                )
            })
    }
}

/// One problem under a file group in the Project tab. Clicking opens its file (if needed) and jumps
/// to its exact diagnostic location.
#[derive(Clone, StatelessWidget)]
struct ProjectProblemRow {
    problem: ProjectProblem,
}

impl StatelessWidget for ProjectProblemRow {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let problem = self.problem.clone();
        let place = problem.place.clone();
        Button::new()
            .no_decor()
            .on_press(move || {
                let notify = notifier(&store);
                store.update(|space| {
                    let _ = space.go_to_place(&place, notify);
                });
            })
            .build(move |state| {
                problem_row_content(
                    problem.weight,
                    problem.headline(),
                    problem.code.as_deref(),
                    problem.line,
                    problem.column,
                    30,
                    state.is_hovered,
                    theme,
                )
            })
    }
}

#[allow(clippy::too_many_arguments)]
fn problem_row_content(
    weight: Weight,
    headline: &str,
    code: Option<&str>,
    line: usize,
    column: usize,
    left_pad: u32,
    is_hovered: bool,
    theme: CodeTheme,
) -> AnyWidget {
    let (glyph, color) = mark_of(weight, &theme);
    let background = if is_hovered {
        theme.hover
    } else {
        Color::Transparent
    };
    let small = fonts::ui().font_size(12).color(theme.muted);
    let mut cells: Vec<AnyWidget> = vec![
        icon(glyph, 14, color).notype(),
        Expanded::new()
            .child(
                Text::new(headline.to_owned()).text_style(
                    fonts::ui()
                        .font_size(13)
                        .color(theme.text)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
            .notype(),
    ];
    if let Some(code) = code {
        cells.push(
            Text::new(code.to_owned())
                .text_style(small.clone())
                .notype(),
        );
    }
    cells.push(
        Text::new(format!("{line}:{column}"))
            .text_style(small)
            .notype(),
    );
    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(ROW_HEIGHT)
        .box_child(
            Container::new()
                .width(Dimension::Percent(100.0))
                .padding(pad(0, 14, 0, left_pad))
                .decoration([background.notype()])
                .child(
                    Row::new()
                        .vertical_alignment(BoxAlignment::Center)
                        .gaps(LayoutSpacing::all(10))
                        .children(cells),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(weight: Weight) -> Problem {
        Problem {
            weight,
            message: "m".into(),
            code: None,
            line: 1,
            column: 1,
            at: 0,
        }
    }

    fn summary(status: Option<Status>, progress: Option<&str>) -> Summary {
        Summary {
            server: String::new(),
            status,
            progress: progress.map(str::to_owned),
            progress_percentage: None,
            fill_pending: false,
            errors: 0,
            warnings: 0,
        }
    }

    #[test]
    fn the_header_counts_the_problems_of_each_weight() {
        assert_eq!(tally(&[]), Tally::default());
        let list = [
            Weight::Error,
            Weight::Weak,
            Weight::Warning,
            Weight::Error,
            Weight::Weak,
            Weight::Weak,
        ]
        .map(problem);
        assert_eq!(
            tally(&list),
            Tally {
                errors: 2,
                warnings: 1,
                weak: 3
            }
        );
    }

    #[test]
    fn an_empty_panel_says_there_are_no_problems_only_when_the_server_has_looked() {
        assert_eq!(
            empty_text(Some(&summary(Some(Status::Ready), None))),
            "No problems found"
        );
        assert_eq!(
            empty_text(Some(&summary(Some(Status::Starting), None))),
            "Language server starting\u{2026}"
        );
        assert_eq!(
            empty_text(Some(&summary(Some(Status::Ready), Some("Indexing 40%")))),
            "Language server: Indexing 40%\u{2026}",
            "a server that is still working has not said there are none"
        );
        assert_eq!(
            empty_text(Some(&summary(
                Some(Status::Failed("it exited".into())),
                None
            ))),
            "Language server failed: it exited"
        );
        assert_eq!(
            empty_text(Some(&summary(Some(Status::Stopped), None))),
            "Language server stopped"
        );
        assert_eq!(
            empty_text(Some(&summary(None, None))),
            "The language server does not look at this file"
        );
        assert_eq!(
            empty_text(None),
            "The language server does not look at this file"
        );
    }

    #[test]
    fn empty_project_tab_reports_workspace_server_state() {
        assert_eq!(
            empty_project_text(Some(&summary(Some(Status::Ready), None))),
            "No problems found in project"
        );
        assert_eq!(
            empty_project_text(Some(&summary(Some(Status::Starting), None))),
            "Language server starting\u{2026}"
        );
        assert_eq!(empty_project_text(None), "No language server is running");
    }

    #[test]
    fn relative_parts_splits_filename_and_workspace_relative_directory() {
        let root = Path::new("/workspace");
        assert_eq!(
            relative_parts(Path::new("/workspace/src/ui/panel.rs"), root),
            ("panel.rs".to_owned(), Some("src/ui".to_owned()))
        );
        assert_eq!(
            relative_parts(Path::new("/workspace/Cargo.toml"), root),
            ("Cargo.toml".to_owned(), None)
        );
        assert_eq!(
            relative_parts(Path::new("/other/lib.rs"), root),
            ("lib.rs".to_owned(), Some("/other".to_owned()))
        );
    }
}
