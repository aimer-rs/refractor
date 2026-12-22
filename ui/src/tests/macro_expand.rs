use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use aimer::Venus;
use aimer::input::TextEditingController;
use aimer::input::input::{HoverSpot, TextSnapshot};
use serde_json::{Value, json};

use super::*;
use crate::hover::HoverCell;
use refractor_base::scratch::Scratch;
use refractor_lsp::Place;
use refractor_lsp::fake::{Fake, installed, lsp_with, settle};

/// A document with a server that is ready, an expander of it, and what the expander says to the user.
struct Setup {
    expander: Rc<MacroExpander>,
    document: Rc<Document>,
    said: Rc<RefCell<Vec<&'static str>>>,
    fake: Fake,
    venus: Rc<Venus>,
    _scratch: Scratch,
}

impl Setup {
    fn new(text: &str) -> Self {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let scratch = Scratch::new("expander");
        let path = scratch.file("main.rs", text);
        let document = Document::open(1, &path, Rc::new(|| {})).expect("opens");
        lsp.open(&path, &document.controller, Rc::new(|| {}));
        settle(&venus);
        fake.answer(
            1,
            json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "definitionProvider": true,
                                    "hoverProvider": true, "workspaceSymbolProvider": true}}),
        );
        settle(&venus);
        let _ = fake.requests();
        let said: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let into = Rc::clone(&said);
        let expander = Rc::new(MacroExpander::default());
        expander.attach(
            Rc::clone(&document),
            lsp,
            Rc::new(move |message| into.borrow_mut().push(message)),
        );
        Self {
            expander,
            document,
            said,
            fake,
            venus,
            _scratch: scratch,
        }
    }

    /// The columns that the expansion was asked for at, and the numbers of the requests, since the last time.
    fn asked(&self) -> Vec<(u64, i64)> {
        settle(&self.venus);
        self.fake
            .requests()
            .into_iter()
            .filter(|(method, ..)| method == "rust-analyzer/expandMacro")
            .map(|(_, params, id)| {
                (
                    params["position"]["character"]
                        .as_u64()
                        .expect("a column"),
                    id.expect("a request"),
                )
            })
            .collect()
    }

    fn answer(&self, result: Value) {
        let asked = self.asked();
        let [(_, id)] = asked[..] else {
            panic!("one request: {asked:?}")
        };
        self.fake.answer(id, result);
        settle(&self.venus);
    }

    fn shown(&self) -> Vec<String> {
        let syntax = self.document.syntax.as_ref().expect("Rust");
        self.document
            .expansions
            .blocks(&self.document.controller.snapshot(), syntax)
            .into_iter()
            .map(|block| block.code)
            .collect()
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = Venus::uninstall();
    }
}

fn code(text: &str) -> Value {
    json!({"name": "m", "expansion": text})
}

#[test]
fn a_macro_is_expanded_at_its_name_and_closed_from_inside_it_without_asking() {
    let setup = Setup::new("fn f() {\n    make!(one);\n}\n");
    setup.expander.toggle_at(19);
    let asked = setup.asked();
    assert_eq!(
        asked
            .iter()
            .map(|(column, _)| *column)
            .collect::<Vec<_>>(),
        [4]
    );
    setup
        .fake
        .answer(asked[0].1, code("fn one() {}\n"));
    settle(&setup.venus);
    assert_eq!(setup.shown(), ["fn one() {};"]);
    setup.expander.toggle_at(19);
    assert!(setup.shown().is_empty());
    assert!(setup.asked().is_empty());
}

#[test]
fn the_caret_just_after_a_macro_is_on_it_and_one_on_no_macro_asks_nothing() {
    let setup = Setup::new("fn f() {\n    make!(one)\n}\n");
    setup.expander.toggle_at(23);
    assert_eq!(setup.asked().len(), 1);
    setup.expander.toggle_at(0);
    assert!(setup.asked().is_empty());
    assert_eq!(setup.said.take(), [MacroExpander::NO_MACRO]);
}

#[test]
fn what_cannot_be_expanded_is_said_and_why() {
    let setup = Setup::new("#[derive(Debug)]\nstruct A;\nmake!();\n");
    setup.expander.toggle_at(0);
    setup.answer(Value::Null);
    setup.expander.toggle_at(27);
    setup.answer(Value::Null);
    setup.expander.toggle_at(27);
    let (_, id) = setup.asked()[0];
    setup.fake.fail(id);
    settle(&setup.venus);
    assert_eq!(
        setup.said.take(),
        [
            MacroExpander::NOTHING_OF_DERIVE,
            MacroExpander::NOTHING,
            MacroExpander::NOT_READY
        ]
    );
    assert!(setup.shown().is_empty());
}

#[test]
fn an_answer_for_a_text_that_has_been_typed_in_since_is_not_shown() {
    let setup = Setup::new("make!();\n");
    setup.expander.toggle_at(0);
    setup
        .document
        .controller
        .replace_range(0..0, "// typed\n");
    setup.answer(code("x"));
    assert!(setup.shown().is_empty());
}

#[test]
fn an_open_macro_is_asked_about_again_and_follows_what_the_server_says() {
    let setup = Setup::new("make!();\n");
    setup.expander.toggle_at(0);
    setup.answer(code("old"));
    setup
        .document
        .controller
        .replace_range(9..9, "fn more() {}\n");
    setup.expander.refresh();
    setup.answer(code("new"));
    assert_eq!(
        setup.shown(),
        ["new"],
        "among items the `;` goes with the call"
    );
    // A server that cannot say leaves what is there, and one that has nothing there closes it.
    setup.expander.refresh();
    let (_, id) = setup.asked()[0];
    setup.fake.fail(id);
    settle(&setup.venus);
    assert_eq!(setup.shown(), ["new"]);
    setup.expander.refresh();
    setup.answer(Value::Null);
    assert!(setup.shown().is_empty());
    assert!(
        setup.said.take().is_empty(),
        "nothing is said of what was not asked for"
    );
}

#[test]
fn what_is_rendered_inside_an_expanded_macro_is_left_out() {
    let embed = |range: std::ops::Range<usize>| TextEmbed::new(range, 0, || aimer::ZeroSizedBox);
    let mut docs = vec![embed(0..4), embed(10..14), embed(30..40)];
    leave_out_covered(&mut docs, std::slice::from_ref(&(8..20)));
    assert_eq!(
        docs.iter()
            .map(TextEmbed::range)
            .collect::<Vec<_>>(),
        [0..4, 30..40]
    );
}

#[test]
fn a_selection_that_the_block_covers_is_let_go_and_one_that_reaches_beyond_it_is_kept() {
    let setup = Setup::new("fn f() {\n    make!(one);\n}\n");
    let select = |range: std::ops::Range<usize>| {
        setup
            .document
            .controller
            .select(range.start, range.end);
    };
    let selected = || {
        setup
            .document
            .controller
            .value()
            .selection()
            .range()
    };
    select(13..17);
    setup.expander.toggle_at(13);
    setup.answer(code("x"));
    assert_eq!(selected(), 13..13);
    setup.expander.toggle_at(13);
    select(0..17);
    setup.expander.toggle_at(13);
    setup.answer(code("x"));
    assert_eq!(selected(), 0..17);
}

#[test]
fn the_caret_stays_at_its_byte_when_a_selection_is_let_go_after_characters_of_many_bytes() {
    let text = "// é€😀 e\u{301}\r\nfn f() {\r\n    make!(one);\r\n}\r\n";
    let setup = Setup::new(text);
    let snapshot = setup.document.controller.snapshot();
    let all = snapshot.slice(0..snapshot.len()).into_owned();
    let start = all.find("make").expect("in the text");
    setup
        .document
        .controller
        .select_bytes(start, start + 4);
    setup.expander.toggle_at(start);
    setup.answer(code("x"));
    assert_eq!(
        setup
            .document
            .controller
            .value()
            .selection()
            .range(),
        start..start
    );
}

fn all_of(setup: &Setup) -> String {
    let text = setup.document.controller.snapshot();
    text.slice(0..text.len()).into_owned()
}

#[test]
fn a_macro_is_replaced_by_what_it_expands_to_then_and_one_undo_brings_it_back() {
    let text = "fn f() {\r\n    make!(é);\r\n}\r\n";
    let setup = Setup::new(text);
    let anchor = text.find("make").expect("in the text");
    setup.expander.toggle_at(anchor);
    setup.answer(code("old"));
    setup.expander.replace_at(anchor);
    setup.answer(code("a();\nb()"));
    assert_eq!(all_of(&setup), "fn f() {\r\n    a();\r\n    b();\r\n}\r\n");
    assert!(setup.shown().is_empty());
    assert!(
        setup.document.focus.request().is_some(),
        "the block that had the keyboard is gone"
    );
    assert!(setup.document.controller.undo());
    assert_eq!(all_of(&setup), text);
}

#[test]
fn nothing_is_written_over_a_text_that_changed_while_the_server_was_asked() {
    let setup = Setup::new("fn f() {\n    make!(one);\n}\n");
    setup.expander.replace_at(13);
    let asked = setup.asked();
    setup
        .document
        .controller
        .replace_range(0..0, "// new\n");
    setup.fake.answer(asked[0].1, code("x"));
    settle(&setup.venus);
    assert_eq!(all_of(&setup), "// new\nfn f() {\n    make!(one);\n}\n");
}

#[test]
fn a_derive_is_not_replaced_and_why_is_said() {
    let text = "#[derive(Hello)]\nstruct A;\n";
    let setup = Setup::new(text);
    setup.expander.replace_at(0);
    assert!(setup.asked().is_empty());
    assert_eq!(setup.said.take(), [MacroExpander::NOT_OF_DERIVE]);
    assert_eq!(all_of(&setup), text);
}

#[test]
fn a_block_that_is_collapsed_gives_the_keyboard_back_to_the_file() {
    let setup = Setup::new("fn f() {\n    make!(one);\n}\n");
    setup.expander.toggle_at(13);
    setup.answer(code("x"));
    setup.expander.collapse_at(13);
    assert!(setup.shown().is_empty());
    assert!(setup.document.focus.request().is_some());
}

/// An expander with `make!(one)` shown, what its blocks reach into the pane for, and where it was told to go.
fn linked() -> (Setup, Rc<RefCell<Vec<Place>>>, Rc<HoverCell>) {
    let setup = Setup::new("fn f() {\n    make!(one);\n}\n");
    setup.expander.toggle_at(19);
    setup.answer(code("fn one() { helper(); other::thing() }\n"));
    let went: Rc<RefCell<Vec<Place>>> = Rc::default();
    let card: Rc<HoverCell> = Rc::default();
    let into = Rc::clone(&went);
    setup.expander.link(Links {
        go: Rc::new(move |place| into.borrow_mut().push(place)),
        card: Rc::clone(&card),
        place: Rc::new(|spot| HoverSpot {
            x: spot.x + 100.0,
            ..spot
        }),
    });
    let _ = setup.fake.requests();
    (setup, went, card)
}

const SHOWN: &str = "// Macro expansion of make!(..)\nfn one() { helper(); other::thing() };";

fn named(setup: &Setup, name: &str) -> (TextSnapshot, Range<usize>) {
    let start = SHOWN.find(name).expect("shown");
    let _ = setup;
    (
        TextEditingController::with_text(SHOWN).snapshot(),
        start..start + name.len(),
    )
}

fn place_of(line: u32) -> Value {
    json!({"uri": "file:///elsewhere/other.rs", "range": {"start": {"line": line, "character": 0}, "end": {"line": line, "character": 1}}})
}

fn symbol(name: &str, line: u32) -> Value {
    json!({"name": name, "kind": 12, "location": place_of(line)})
}

/// The one request since the last time: its method, parameters and number.
fn request(setup: &Setup) -> (String, Value, i64) {
    settle(&setup.venus);
    let asked: Vec<_> = setup
        .fake
        .requests()
        .into_iter()
        .filter(|(_, _, id)| id.is_some())
        .collect();
    let [(method, params, id)] = &asked[..] else {
        panic!("one request: {asked:?}")
    };
    (method.clone(), params.clone(), id.expect("a request"))
}

#[test]
fn a_name_the_macro_is_written_with_is_gone_to_from_where_it_is_written() {
    let (setup, went, _) = linked();
    let (shown, name) = named(&setup, "one");
    setup.expander.go_from(13, &shown, name);

    let (method, params, id) = request(&setup);
    assert_eq!(method, "textDocument/definition");
    assert_eq!(
        params["position"],
        json!({"line": 1, "character": 10}),
        "in the file, not in the block"
    );
    setup.fake.answer(id, json!([place_of(7)]));
    settle(&setup.venus);

    assert_eq!(
        went.borrow()
            .iter()
            .map(|place| place.at.line)
            .collect::<Vec<_>>(),
        [7]
    );
}

#[test]
fn a_name_only_of_the_expansion_is_looked_for_by_name() {
    let (setup, went, _) = linked();
    let (shown, name) = named(&setup, "helper");

    for (found, gone, said) in [
        (
            json!([symbol("helper", 3), symbol("helpers", 4)]),
            vec![3],
            vec![],
        ),
        (
            json!([symbol("helper", 3), symbol("helper", 4)]),
            vec![],
            vec![MacroExpander::SEVERAL],
        ),
        (json!([]), vec![], vec![MacroExpander::NO_DEFINITION]),
    ] {
        went.borrow_mut().clear();
        setup.said.borrow_mut().clear();
        setup.expander.go_from(13, &shown, name.clone());
        let (method, params, id) = request(&setup);
        assert_eq!(
            (method.as_str(), params["query"].as_str()),
            ("workspace/symbol", Some("helper#*"))
        );
        setup.fake.answer(id, found);
        settle(&setup.venus);

        assert_eq!(
            went.borrow()
                .iter()
                .map(|place| place.at.line)
                .collect::<Vec<_>>(),
            gone
        );
        assert_eq!(*setup.said.borrow(), said);
    }
}

#[test]
fn a_rest_on_a_name_shows_a_card_of_it_beside_it() {
    let (setup, _, card) = linked();
    let (shown, name) = named(&setup, "helper");
    let spot = HoverSpot {
        range: name,
        x: 1.0,
        y: 2.0,
        width: 3.0,
        height: 4.0,
        extent: None,
    };

    setup
        .expander
        .hover_from(13, &shown, Some(spot.clone()));
    let (_, _, id) = request(&setup);
    setup
        .fake
        .answer(id, json!([symbol("helper", 3)]));
    settle(&setup.venus);

    card.with(|card| {
        let card = card.expect("a card");
        assert_eq!(card.spot.x, 101.0, "moved to the pane's terms");
        assert!(
            card.markdown.contains("helper") && card.markdown.contains("other.rs"),
            "{}",
            card.markdown
        );
    });

    // A name of the file has the words of the server.
    let (shown, name) = named(&setup, "one");
    setup.expander.hover_from(
        13,
        &shown,
        Some(HoverSpot {
            range: name,
            ..spot
        }),
    );
    let (method, _, id) = request(&setup);
    assert_eq!(method, "textDocument/hover");
    setup.fake.answer(
        id,
        json!({"contents": {"kind": "markdown", "value": "what one is"}}),
    );
    settle(&setup.venus);
    card.with(|card| assert_eq!(card.expect("a card").markdown, "what one is"));
}

#[test]
fn a_name_that_shares_a_line_with_the_macro_is_gone_to_from_the_file() {
    let setup =
        Setup::new("fn f() {\n    let items = make!(\n        one\n    ); done(items);\n}\n");
    setup.expander.toggle_at(25);
    setup.answer(code("0"));
    setup.expander.link(Links {
        go: Rc::new(|_| {}),
        card: Rc::default(),
        place: Rc::new(|spot| spot),
    });
    let _ = setup.fake.requests();
    let shown = TextEditingController::with_text("let items = 0; done(items);").snapshot();

    for (name, position) in [
        ("items", json!({"line": 1, "character": 8})),
        ("done", json!({"line": 3, "character": 7})),
    ] {
        let start = shown
            .slice(0..shown.len())
            .find(name)
            .expect("shown");
        setup
            .expander
            .go_from(25, &shown, start..start + name.len());

        let (method, params, _) = request(&setup);
        assert_eq!(
            (method.as_str(), &params["position"]),
            ("textDocument/definition", &position),
            "{name}"
        );
    }
}

#[test]
fn a_definition_on_a_line_that_a_block_hides_is_shown_as_written() {
    let (setup, went, _) = linked();
    let (shown, name) = named(&setup, "one");
    let here = url_of(&setup.document.path);

    for (line, still_shown) in [(0, 1), (1, 0)] {
        setup.expander.go_from(13, &shown, name.clone());
        let (_, _, id) = request(&setup);
        let range =
            json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 1}});
        setup
            .fake
            .answer(id, json!([{"uri": here, "range": range}]));
        settle(&setup.venus);

        assert_eq!(setup.shown().len(), still_shown, "gone to line {line}");
    }
    assert_eq!(went.borrow().len(), 2);
}

fn url_of(path: &std::path::Path) -> String {
    format!("file://{}", path.display())
}
