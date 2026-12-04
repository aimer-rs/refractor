//! Formatting the active document of the workspace according to the user's [`Formatter`] setting:
//! trying the language server first and falling back to the external formatter (`Auto`), asking the
//! language server only (`Lsp`), or running the external formatter (`External`). The formatter of
//! TOML is not a program that is run: the editor has its own.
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
use refractor_lsp::{FormatEdit, Lsp, format_external};
use refractor_text::document::Document;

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

/// Formats `document` according to `formatter` (`Auto`, `Lsp`, or `External`) with `tab_spaces` spaces per indent,
/// and calls `report` with `Ok(())` when it succeeded or `Err(why)` when it could not be formatted.
pub fn format_document(
    document: Rc<Document>,
    lsp: Lsp,
    formatter: Formatter,
    tab_spaces: usize,
    report: impl FnOnce(Result<(), String>) + 'static,
) {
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
            lsp.format(&path, tab_spaces, move |edit| match edit {
                Some(edit) => {
                    let _ = edit.apply(&document.controller);
                    report(Ok(()));
                }
                None => report(Err(
                    "the language server could not format this file".to_owned()
                )),
            });
        }
        Formatter::External => {
            run_formatter(document, tab_spaces, report);
        }
        Formatter::Auto => {
            if !lsp.supports(&document.path) {
                run_formatter(document, tab_spaces, report);
                return;
            }
            let path = document.path.clone();
            lsp.format(&path, tab_spaces, move |edit| match edit {
                Some(edit) => {
                    let _ = edit.apply(&document.controller);
                    report(Ok(()));
                }
                None => run_formatter(document, tab_spaces, report),
            });
        }
    }
}

fn run_formatter(
    document: Rc<Document>,
    tab_spaces: usize,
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
                    .spawn_blocking(move || format_without_server(language, &path, text, tab_spaces))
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
        None => match format_without_server(language, &path, text, tab_spaces) {
            Ok(edit) => {
                let _ = edit.apply(&document.controller);
                report(Ok(()));
            }
            Err(why) => report(Err(why)),
        },
    }
}

/// The edits that format `text`, the file `path`, without a language server: the editor's own formatter for TOML, and
/// else the external one. It reads the whole text, so it is for a thread that nothing waits on.
fn format_without_server(
    language: Language,
    path: &Path,
    text: TextSnapshot,
    tab_spaces: usize,
) -> Result<FormatEdit, String> {
    if language != Language::Toml {
        return format_external(language, path, text, tab_spaces);
    }
    let formatted = format_toml(&text.slice(0..text.len()), tab_spaces)?;
    Ok(FormatEdit::from_formatted(text, &formatted))
}

/// Formats the currently active document of `store` (if a file tab is shown), and reports any failure in the status bar.
pub fn format_active_document(
    store: &ProviderHandle<Workspace>,
    formatter: Formatter,
    tab_spaces: usize,
) {
    let Some((document, lsp)) = store.read().active_document_for_format() else {
        return;
    };
    let store = store.clone();
    let name = document.name.clone();
    format_document(document, lsp, formatter, tab_spaces, move |result| {
        store.update(|space| space.report_format(&name, result));
    });
}

#[cfg(test)]
#[path = "../tests/workspace/format.rs"]
mod tests;
