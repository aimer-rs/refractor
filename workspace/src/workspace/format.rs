//! Formatting the active document of the workspace according to the user's [`Formatter`] setting:
//! trying the language server first and falling back to the external formatter (`Auto`), asking the
//! language server only (`Lsp`), or running the external formatter (`External`). The formatters of
//! TOML and Markdown are not programs that are run: the editor has its own.
//!
//! As with saving and renaming, the edits are applied to the document's controller outside of an
//! update of the workspace: changing a document's text notifies the workspace, which is an update
//! of its own.

use std::path::Path;
use std::rc::Rc;

use aimer::input::input::TextSnapshot;
use aimer::{ProviderHandle, Venus};

use super::Workspace;
use refractor_base::language::Language;
use refractor_base::settings::Formatter;
use refractor_cargo::format::format_toml;
use refractor_docs::markdown_format::format_markdown;
use refractor_lsp::{FormatEdit, Lsp, format_external};
use refractor_text::document::Document;
use refractor_text::indent_unit::IndentUnit;
use refractor_text::page_format::PageFormat;
use refractor_text::sheet_format::SheetFormat;

/// The shape that the user wants formatted text to have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatStyle {
    /// How many spaces an indent is, in code.
    pub tab_spaces: usize,
    /// The column that Markdown is wrapped at.
    pub line_width: usize,
}

impl Workspace {
    /// The document that `Code > Reformat Code` acts on, and the workspace's language server: `None`
    /// when no file is open or when the settings tab is the one shown.
    pub fn active_document_for_format(&self) -> Option<(Rc<Document>, Lsp)> {
        if self.settings_active() {
            return None;
        }
        self.active_document()
            .map(|document| (Rc::clone(document), self.lsp.clone()))
    }

    /// Records how formatting `name` went: says nothing when it succeeded, and tells the user why when it could not be
    /// formatted.
    pub fn report_format(&mut self, name: &str, result: Result<(), String>) {
        if let Err(why) = result {
            self.notify_error(format!("Could not format {name}: {why}"));
        }
    }
}

/// Formats `document` according to `formatter` (`Auto`, `Lsp`, or `External`) in the shape of `style`,
/// and calls `report` with `Ok(())` when it succeeded or `Err(why)` when it could not be formatted.
pub fn format_document(
    document: Rc<Document>,
    lsp: Lsp,
    formatter: Formatter,
    style: FormatStyle,
    report: impl FnOnce(Result<(), String>) + 'static,
) {
    if document.is_read_only() {
        report(Err("the file is read-only".to_owned()));
        return;
    }
    // A page keeps the indent it has, which is what is typed in it too.
    let style = FormatStyle {
        tab_spaces: IndentUnit::new(document.language, style.tab_spaces)
            .for_format(&document.controller.snapshot()),
        ..style
    };
    match formatter {
        Formatter::Lsp => {
            if !lsp.supports(&document.path) {
                report(Err(format!(
                    "No language server is running for {}",
                    document.language.label()
                )));
                return;
            }
            let path = document.path.clone();
            lsp.format(&path, style.tab_spaces, move |edit| match edit {
                Some(edit) => {
                    let _ = finished(edit, document.language, style).apply(&document.controller);
                    report(Ok(()));
                }
                None => report(Err(
                    "the language server could not format this file".to_owned()
                )),
            });
        }
        Formatter::External => {
            run_formatter(document, style, report);
        }
        Formatter::Auto => {
            if !lsp.supports(&document.path) {
                run_formatter(document, style, report);
                return;
            }
            let path = document.path.clone();
            lsp.format(&path, style.tab_spaces, move |edit| match edit {
                Some(edit) => {
                    let _ = finished(edit, document.language, style).apply(&document.controller);
                    report(Ok(()));
                }
                None => run_formatter(document, style, report),
            });
        }
    }
}

/// `edit`, which a language server made, with what it leaves undone in a page or a stylesheet done.
fn finished(edit: FormatEdit, language: Language, style: FormatStyle) -> FormatEdit {
    let tidied = match language {
        Language::Html => edit
            .formatted()
            .and_then(|page| PageFormat::tidied(&page, style.tab_spaces)),
        Language::Css | Language::Scss => edit
            .formatted()
            .and_then(|sheet| SheetFormat::tidied(&sheet)),
        _ => None,
    };
    match tidied {
        Some(text) => FormatEdit::from_formatted(edit.text, &text),
        None => edit,
    }
}

fn run_formatter(
    document: Rc<Document>,
    style: FormatStyle,
    report: impl FnOnce(Result<(), String>) + 'static,
) {
    let language = document.language;
    let path = document.path.clone();
    let text = document.controller.snapshot();
    match Venus::current() {
        Some(venus) => {
            let blocking = venus.clone();
            venus.spawn(async move {
                let result = blocking
                    .spawn_blocking(move || format_without_server(language, &path, text, style))
                    .await;
                match result {
                    Ok(edit) => {
                        let _ = edit.apply(&document.controller);
                        report(Ok(()));
                    }
                    Err(why) => report(Err(why)),
                }
            });
        }
        None => match format_without_server(language, &path, text, style) {
            Ok(edit) => {
                let _ = edit.apply(&document.controller);
                report(Ok(()));
            }
            Err(why) => report(Err(why)),
        },
    }
}

/// The edits that format `text`, the file `path`, without a language server: the editor's own formatter for TOML and
/// Markdown, and else the external one. It reads the whole text, so it is for a thread that nothing waits on.
fn format_without_server(
    language: Language,
    path: &Path,
    text: TextSnapshot,
    style: FormatStyle,
) -> Result<FormatEdit, String> {
    let formatted = match language {
        Language::Toml => format_toml(&text.slice(0..text.len()), style.tab_spaces)?,
        // What is between the tags and the imports of MDX is not prose to be wrapped.
        Language::Markdown
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("mdx")) =>
        {
            return Err("MDX is not formatted".to_owned());
        }
        Language::Markdown => format_markdown(&text.slice(0..text.len()), style.line_width)?,
        _ => return format_external(language, path, text, style.tab_spaces),
    };
    Ok(FormatEdit::from_formatted(text, &formatted))
}

/// Formats the currently active document of `store` (if a file tab is shown), and reports any failure in the status bar.
pub fn format_active_document(
    store: &ProviderHandle<Workspace>,
    formatter: Formatter,
    style: FormatStyle,
) {
    let Some((document, lsp)) = store.read().active_document_for_format() else {
        return;
    };
    let store = *store;
    let name = document.name.clone();
    format_document(document, lsp, formatter, style, move |result| {
        store.update(|space| space.report_format(&name, result));
    });
}

#[cfg(test)]
#[path = "../tests/workspace/format.rs"]
mod tests;
