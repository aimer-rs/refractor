use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;

use super::*;
use crate::notifications::Level;
use refractor_base::scratch::Scratch;
use refractor_lsp::fake::{Fake, installed, lsp_of, lsp_with, settle};

const UNFORMATTED: &str = "fn main(){let x=1;}\n";
const FORMATTED_4: &str = "fn main() {\n    let x = 1;\n}\n";
const FORMATTED_2: &str = "fn main() {\n  let x = 1;\n}\n";

const STYLE_2: FormatStyle = FormatStyle {
    tab_spaces: 2,
    line_width: 20,
};
const STYLE_4: FormatStyle = FormatStyle {
    tab_spaces: 4,
    line_width: 20,
};

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

fn wait_all(venus: &Rc<aimer::Venus>) {
    for _ in 0..200 {
        if venus.task_count() == 0 && !venus.has_ready_work() {
            return;
        }
        venus.run_microtasks();
        std::thread::sleep(aimer::time::Duration::from_millis(2));
    }
}

#[test]
fn auto_mode_uses_the_language_server_when_it_answers() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-lsp");
    let file = scratch.file("main.rs", UNFORMATTED);
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();

    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        Rc::clone(&doc),
        lsp,
        Formatter::Auto,
        STYLE_4,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );

    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "textDocument/formatting");
    fake.answer(
        requests[0].2.unwrap(),
        json!([
            {
                "range": {"start": {"line": 0, "character": 9}, "end": {"line": 0, "character": 9}},
                "newText": " ",
            },
            {
                "range": {"start": {"line": 0, "character": 10}, "end": {"line": 0, "character": 18}},
                "newText": "\n    let x = 1;\n",
            },
        ]),
    );
    settle(&venus);

    assert_eq!(doc.controller.value().text(), FORMATTED_4);
    assert_eq!(*outcomes.borrow(), vec![Ok(())]);
}

#[test]
fn auto_mode_falls_back_to_the_external_formatter_when_the_server_fails_or_is_not_running() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-fallback");
    let file = scratch.file("main.rs", UNFORMATTED);
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();

    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        Rc::clone(&doc),
        lsp,
        Formatter::Auto,
        STYLE_2,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );

    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "textDocument/formatting");
    // The server fails the formatting request; Auto mode must fall back to rustfmt.
    fake.fail(requests[0].2.unwrap());
    wait_all(&venus);

    assert_eq!(doc.controller.value().text(), FORMATTED_2);
    assert_eq!(*outcomes.borrow(), vec![Ok(())]);
}

#[test]
fn lsp_only_mode_formats_with_the_server_and_does_not_fall_back_when_it_fails() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-lsp-only");
    let file = scratch.file("main.rs", UNFORMATTED);
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();

    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        Rc::clone(&doc),
        lsp,
        Formatter::Lsp,
        STYLE_2,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );

    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    fake.fail(requests[0].2.unwrap());
    wait_all(&venus);

    assert_eq!(
        doc.controller.value().text(),
        UNFORMATTED,
        "LSP-only mode does not run the external formatter when the server fails"
    );
    assert!(outcomes.borrow()[0].is_err());
}

#[test]
fn external_only_mode_runs_the_external_formatter_without_asking_the_server() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-ext-only");
    let file = scratch.file("main.rs", UNFORMATTED);
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();

    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        Rc::clone(&doc),
        lsp,
        Formatter::External,
        STYLE_4,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );
    wait_all(&venus);

    assert!(
        fake.requests()
            .iter()
            .all(|(method, _, _)| method != "textDocument/formatting"),
        "External mode does not ask the language server to format"
    );
    assert_eq!(doc.controller.value().text(), FORMATTED_4);
    assert_eq!(*outcomes.borrow(), vec![Ok(())]);
}

#[test]
fn only_the_active_file_is_formatted_and_nothing_runs_when_settings_or_no_file_is_active() {
    let scratch = Scratch::new("ws-active-only");
    let first = scratch.file("first.rs", UNFORMATTED);
    let second = scratch.file("second.rs", UNFORMATTED);
    let mut space = Workspace::new(scratch.0.clone());

    // No file open.
    assert!(space.active_document_for_format().is_none());

    space.open(&first, notify()).unwrap();
    space.open(&second, notify()).unwrap();
    assert_eq!(
        space
            .active_document_for_format()
            .map(|(doc, _)| doc.path.clone()),
        Some(second.clone())
    );

    // When the settings tab is active, no document is formatted.
    space.open_settings();
    assert!(space.active_document_for_format().is_none());

    // Activating the second file again targets only `second.rs` and leaves `first.rs` untouched.
    let second_id = space
        .documents
        .iter()
        .find(|doc| doc.path == second)
        .unwrap()
        .id;
    space.activate(second_id);
    let (active_doc, active_lsp) = space
        .active_document_for_format()
        .expect("active document");
    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        active_doc,
        active_lsp,
        Formatter::External,
        STYLE_4,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );
    assert_eq!(*outcomes.borrow(), vec![Ok(())]);
    let first_doc = space
        .documents
        .iter()
        .find(|doc| doc.path == first)
        .unwrap();
    let second_doc = space
        .documents
        .iter()
        .find(|doc| doc.path == second)
        .unwrap();
    assert_eq!(
        first_doc.controller.value().text(),
        UNFORMATTED,
        "inactive file is untouched"
    );
    assert_eq!(
        second_doc.controller.value().text(),
        FORMATTED_4,
        "only the active file is formatted"
    );

    space.report_format("second.rs", Err("syntax error".to_owned()));
    let said = space
        .notifications
        .latest()
        .expect("the failure is told");
    assert_eq!(said.message, "Could not format second.rs: syntax error");
    assert_eq!(said.level, Level::Error);
    space.report_format("second.rs", Ok(()));
    assert_eq!(
        space.notifications.items().len(),
        1,
        "a format that went well says nothing"
    );
}

/// What formatting the file `name` with `text` in the `formatter` way, with no language server for it, leaves in it and says.
fn formatted_with(formatter: Formatter, name: &str, text: &str) -> (String, Result<(), String>) {
    let venus = installed();
    let scratch = Scratch::new("ws-format-toml");
    let file = scratch.file(name, text);
    let doc = Document::open(1, &file, notify()).unwrap();
    let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
    let recorded = Rc::clone(&outcomes);
    format_document(
        Rc::clone(&doc),
        lsp_with(&Fake::new()),
        formatter,
        STYLE_2,
        move |result| {
            recorded.borrow_mut().push(result);
        },
    );
    wait_all(&venus);
    let outcome = outcomes.borrow()[0].clone();
    (doc.controller.value().text().into_owned(), outcome)
}

#[test]
fn a_toml_file_is_formatted_by_the_editor_itself() {
    for formatter in [Formatter::Auto, Formatter::External] {
        let (text, outcome) = formatted_with(formatter, "Cargo.toml", "[a]\nb=[\n1]\n");
        assert_eq!(
            (text.as_str(), outcome),
            ("[a]\nb = [\n  1,\n]\n", Ok(())),
            "{formatter:?}"
        );
    }
    let (text, outcome) = formatted_with(Formatter::Auto, "broken.toml", "b=\n");
    assert_eq!(text, "b=\n", "what cannot be read is left as it is");
    assert!(
        outcome
            .unwrap_err()
            .starts_with("invalid TOML at line 1")
    );
    let (text, outcome) = formatted_with(Formatter::Lsp, "Cargo.toml", "a=1\n");
    assert_eq!(text, "a=1\n", "only a server is asked");
    assert!(outcome.is_err());
}

#[test]
fn a_markdown_file_is_formatted_by_the_editor_itself_at_the_line_width() {
    for formatter in [Formatter::Auto, Formatter::External] {
        let (text, outcome) = formatted_with(formatter, "a.md", "*  one two three four five\n");
        assert_eq!(
            (text.as_str(), outcome),
            ("- one two three four\n  five\n", Ok(())),
            "{formatter:?}"
        );
    }
    let unreadable = "<script></script>\n\n*  a\n";
    let (text, outcome) = formatted_with(Formatter::Auto, "b.md", unreadable);
    assert_eq!(text, unreadable, "what cannot be checked is left as it is");
    assert!(
        outcome
            .unwrap_err()
            .starts_with("it cannot be checked")
    );
    let (text, outcome) = formatted_with(Formatter::Auto, "c.mdx", "*  a\n");
    assert_eq!(text, "*  a\n");
    assert_eq!(outcome.unwrap_err(), "MDX is not formatted");
}

#[test]
fn a_page_is_formatted_with_its_own_indent_and_the_ends_of_its_scripts_are_done_too() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-page");
    let file = scratch.file("a.html", "<b>\n  <script>\n  a()\n// c\n\n  </script>\n</b>");
    let fake = Fake::new();
    let lsp = lsp_of(&fake, "vscode-html-language-server");
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();
    format_document(Rc::clone(&doc), lsp, Formatter::Auto, STYLE_4, |result| {
        assert_eq!(result, Ok(()));
    });
    let requests = fake.requests();
    assert_eq!(requests[0].1["options"]["tabSize"], 2, "the page's, and not the setting's");
    fake.answer(
        requests[0].2.unwrap(),
        json!([{
            "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 2}},
            "newText": "    ",
        }]),
    );
    settle(&venus);
    assert_eq!(
        doc.controller.value().text(),
        "<b>\n  <script>\n    a()\n    // c\n  </script>\n</b>"
    );
}

#[test]
fn a_stylesheet_is_formatted_with_one_blank_line_for_a_gap() {
    let venus = installed();
    let scratch = Scratch::new("ws-format-sheet");
    let file = scratch.file("a.css", "a{}\n\n\n\nb {}\n");
    let fake = Fake::new();
    let lsp = lsp_of(&fake, "vscode-css-language-server");
    let doc = Document::open(1, &file, notify()).unwrap();
    lsp.open(&file, &doc.controller, notify());
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();
    format_document(Rc::clone(&doc), lsp, Formatter::Auto, STYLE_4, |result| {
        assert_eq!(result, Ok(()));
    });
    fake.answer(
        fake.requests()[0].2.unwrap(),
        json!([{
            "range": {"start": {"line": 0, "character": 1}, "end": {"line": 0, "character": 1}},
            "newText": " ",
        }]),
    );
    settle(&venus);
    assert_eq!(doc.controller.value().text(), "a {}\n\nb {}\n");
}
