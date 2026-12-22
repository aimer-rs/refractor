use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use aimer::Venus;
use aimer::input::TextEditingController;
use serde_json::{Value, json};

use super::Runnable;
use crate::fake::{Fake, installed, lsp_with, settle};
use crate::process::Event;
use crate::protocol::uri_of;
use crate::transport::Incoming;

const FILE: &str = "/project/src/main.rs";

/// What is said when the tests of the open file are asked for and the server answers `result`, and the method asked.
fn asked(
    result: Result<Value, crate::transport::ResponseError>,
) -> (Option<Vec<Runnable>>, String) {
    let venus = installed();
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let controller = TextEditingController::with_text("mod tests {}\n");
    lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
    settle(&venus);
    let _ = fake.methods();
    fake.mailbox
        .push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(
                json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
            ),
        }));
    settle(&venus);
    let _ = fake.methods();

    let got: Rc<RefCell<Option<Option<Vec<Runnable>>>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.test_runnables(Path::new(FILE), move |said| *into.borrow_mut() = Some(said));
    let told = fake.requests();
    let (method, _, id) = told.last().expect("asked").clone();
    fake.mailbox
        .push(Event::Message(Incoming::Response {
            id: id.expect("a request"),
            result,
        }));
    settle(&venus);
    let _ = Venus::uninstall();
    (got.take().expect("answered"), method)
}

/// One runnable as rust-analyzer writes it, its name on `line` of `file`, or covering the lines `line..end` for the module
/// that the file itself is.
fn said(label: &str, file: &str, line: u32, end: u32) -> Value {
    json!({
        "label": label,
        "kind": "cargo",
        "location": {
            "targetUri": uri_of(Path::new(file)),
            "targetRange": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}},
            "targetSelectionRange": {"start": {"line": line, "character": 3}, "end": {"line": end, "character": 8}},
        },
        "args": {
            "workspaceRoot": "/project",
            "cwd": "/project/a",
            "cargoArgs": ["test", "--package", "a", "--lib"],
            "executableArgs": ["tests::é", "--exact", "--nocapture"],
        },
    })
}

#[test]
fn the_tests_named_in_the_file_are_given_with_the_arguments_that_run_them() {
    let (got, method) = asked(Ok(json!([
        said("test-mod tests", FILE, 0, 0),
        said("test tests::é", FILE, 4, 4),
        // The module the file is, a test of another file, a doc test, and what is not a test.
        said("test-mod main", FILE, 0, 9),
        said("test other", "/project/src/other.rs", 2, 2),
        said("doctest a", FILE, 6, 6),
        said("cargo test -p a --all-targets", FILE, 7, 7),
        {"label": "test no_location", "kind": "cargo", "args": {}},
    ])));
    assert_eq!(method, "experimental/runnables");
    let got = got.expect("the server answered");
    assert_eq!(
        got.iter()
            .map(|one| (one.line, one.module))
            .collect::<Vec<_>>(),
        [(0, true), (4, false)]
    );
    assert_eq!(got[1].workspace_root, Path::new("/project"));
    assert_eq!(got[1].cargo_args, ["test", "--package", "a", "--lib"]);
    assert_eq!(got[1].test_args, ["tests::é", "--exact", "--nocapture"]);
}

#[test]
fn a_server_that_cannot_say_is_told_apart_from_a_file_with_no_tests() {
    assert_eq!(asked(Ok(json!([]))).0, Some(Vec::new()));
    let failed = crate::transport::ResponseError {
        code: -32601,
        message: "unknown method".to_owned(),
    };
    assert_eq!(asked(Err(failed)).0, None);

    let venus = installed();
    let lsp = lsp_with(&Fake::new());
    let got: Rc<RefCell<Option<Option<Vec<Runnable>>>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.test_runnables(Path::new(FILE), move |said| *into.borrow_mut() = Some(said));
    let _ = Venus::uninstall();
    drop(venus);
    assert_eq!(got.take(), Some(None), "a file that is not open");
}
