use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use aimer::Venus;
use aimer::input::TextEditingController;
use serde_json::{Value, json};

use super::Expanded;
use crate::fake::{Fake, installed, lsp_with, settle};
use crate::process::Event;
use crate::transport::Incoming;

const FILE: &str = "/project/src/main.rs";

/// What is said of the request for the macro at `at` of `text` when the server answers `result`, and what was asked.
fn asked(
    text: &str,
    at: usize,
    result: Result<Value, crate::transport::ResponseError>,
) -> (Vec<Expanded>, String, Value) {
    let venus = installed();
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let controller = TextEditingController::with_text(text);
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

    let got: Rc<RefCell<Vec<Expanded>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.expand_macro(Path::new(FILE), at, move |said| {
        into.borrow_mut().push(said)
    });
    let told = fake.requests();
    let (method, params, id) = told.last().expect("asked").clone();
    fake.mailbox
        .push(Event::Message(Incoming::Response {
            id: id.expect("a request"),
            result,
        }));
    settle(&venus);
    let _ = Venus::uninstall();
    (got.take(), method, params)
}

#[test]
fn the_expansion_is_asked_for_at_the_place_and_given_back() {
    let reply = json!({"name": "vec!", "expansion": "<[_]>::into_vec()\n"});
    let (got, method, params) = asked("fn é() { vec![] }\r\nfn b() {}", 10, Ok(reply));
    assert_eq!(method, "rust-analyzer/expandMacro");
    assert_eq!(params["position"], json!({"line": 0, "character": 10}));
    assert_eq!(got, [Expanded::Code("<[_]>::into_vec()\n".to_owned())]);
}

#[test]
fn a_place_with_nothing_to_expand_is_told_from_a_server_that_cannot_say() {
    assert_eq!(asked("a", 0, Ok(Value::Null)).0, [Expanded::Nothing]);
    assert_eq!(
        asked("a", 0, Ok(json!({"name": "m", "expansion": "  \n"}))).0,
        [Expanded::Nothing]
    );
    assert_eq!(
        asked("a", 0, Ok(json!({"unexpected": 1}))).0,
        [Expanded::Nothing]
    );
}

#[test]
fn a_server_that_says_an_error_is_unavailable() {
    let error = crate::transport::ResponseError {
        code: -32601,
        message: "no such method".to_owned(),
    };
    assert_eq!(asked("a", 0, Err(error)).0, [Expanded::Unavailable]);
}

/// What is said of the macros at `asks` when the server answers each in the order of `answers`, which are by the place.
fn asked_all(asks: &[usize], answers: &[(usize, Value)]) -> Vec<Result<Vec<String>, Expanded>> {
    let venus = installed();
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let controller = TextEditingController::with_text("#[derive(Aaa, Bbb, Ccc)]");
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

    let got: Rc<RefCell<Vec<Result<Vec<String>, Expanded>>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.expand_macros(Path::new(FILE), asks, move |said| {
        into.borrow_mut().push(said)
    });
    let told = fake.requests();
    for (at, result) in answers {
        let id = told
            .iter()
            .find(|(_, params, _)| params["position"]["character"] == json!(at))
            .and_then(|(_, _, id)| *id)
            .expect("asked about");
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id,
                result: Ok(result.clone()),
            }));
        settle(&venus);
    }
    let _ = Venus::uninstall();
    got.take()
}

fn code(text: &str) -> Value {
    json!({"name": "m", "expansion": text})
}

#[test]
fn many_macros_are_said_once_in_the_order_asked_leaving_out_what_has_nothing() {
    let said = asked_all(
        &[9, 14, 19],
        &[(19, code("c")), (9, code("a")), (14, Value::Null)],
    );
    assert_eq!(said, [Ok(vec!["a".to_owned(), "c".to_owned()])]);
    assert_eq!(
        asked_all(&[9, 14], &[(9, Value::Null), (14, Value::Null)]),
        [Err(Expanded::Nothing)]
    );
    assert_eq!(asked_all(&[], &[]), [Err(Expanded::Nothing)]);
}

#[test]
fn a_file_that_no_server_has_says_once_that_the_macros_are_unavailable() {
    let venus = installed();
    let lsp = lsp_with(&Fake::new());
    let got: Rc<RefCell<Vec<Result<Vec<String>, Expanded>>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.expand_macros(Path::new(FILE), &[0, 1], move |said| {
        into.borrow_mut().push(said)
    });
    assert_eq!(got.take(), [Err(Expanded::Unavailable)]);
    drop(venus);
    let _ = Venus::uninstall();
}

#[test]
fn a_file_that_no_server_has_is_answered_at_once() {
    let venus = installed();
    let lsp = lsp_with(&Fake::new());
    let got: Rc<RefCell<Vec<Expanded>>> = Rc::default();
    let into = Rc::clone(&got);
    lsp.expand_macro(Path::new(FILE), 0, move |said| into.borrow_mut().push(said));
    assert_eq!(got.take(), [Expanded::Unavailable]);
    drop(venus);
    let _ = Venus::uninstall();
}
