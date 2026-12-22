use std::path::PathBuf;
use std::rc::Rc;

use aimer::Color;
use aimer::input::TextEditingController;
use serde_json::{Value, json};

use super::*;
use crate::problem_lines::{LineColors, ProblemLines};
use refractor_base::settings::LinkedErrorVisual;
use refractor_lsp::fake::{Fake, installed, lsp_with, settle};

const FILE: &str = "/project/src/main.rs";
// CRLF, a multi-byte name, and no final line break.
const TEXT: &str =
    "fn é() {\r\n    let own = &new();\r\n    keep(move || {\r\n        own\r\n    });\r\n}";
const FREED: &str = "temporary value is freed at the end of this statement";
const STATIC: &str = "argument requires that borrow lasts for `'static`";

const COLORS: LineColors = LineColors {
    error: Color::Rgb(240, 84, 84),
    warning: Color::Rgb(240, 190, 70),
    weak: Color::Rgb(140, 150, 175),
};
const LINKED: Color = Color::Rgb(240, 100, 180);

fn at(needle: &str) -> usize {
    TEXT.find(needle).expect("in the text")
}

fn range(from: (u32, u32), to: (u32, u32)) -> Value {
    json!({"start": {"line": from.0, "character": from.1}, "end": {"line": to.0, "character": to.1}})
}

/// What rust-analyzer says of one E0716: the error with its linked places, and a hint at each of them.
fn borrow_error() -> Value {
    let (primary, freed, held) = (
        range((1, 14), (1, 20)),
        range((5, 0), (5, 1)),
        range((2, 9), (4, 5)),
    );
    let place = |range: &Value, message: &str| json!({"location": {"uri": "file:///project/src/main.rs", "range": range}, "message": message});
    let hint = |range: &Value, message: &str| json!({"range": range, "severity": 4, "message": message, "relatedInformation": [place(&primary, "original diagnostic")]});
    json!([
        {"range": primary, "severity": 1, "code": "E0716", "message": "temporary value dropped while borrowed\nnote: more", "relatedInformation": [place(&freed, FREED), place(&held, STATIC)]},
        hint(&freed, FREED),
        hint(&held, STATIC)
    ])
}

fn drawn_with(
    visual: LinkedErrorVisual,
    diagnostics: Value,
) -> (Rc<ProblemLines>, TextEditingController) {
    let venus = installed();
    let fake = Fake::new();
    let lsp = lsp_with(&fake);
    let controller = TextEditingController::with_text(TEXT);
    lsp.open(std::path::Path::new(FILE), &controller, Rc::new(|| {}));
    settle(&venus);
    let _ = fake.requests();
    fake.answer(
        1,
        json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
    );
    settle(&venus);
    let _ = fake.requests();
    let lines = Rc::new(ProblemLines::default());
    lines.set_visual(visual, LINKED);
    lines.attach(lsp, PathBuf::from(FILE), controller.clone(), COLORS);
    controller.select_bytes(0, 0);
    fake.notify(
        "textDocument/publishDiagnostics",
        json!({"uri": "file:///project/src/main.rs", "version": 1, "diagnostics": diagnostics}),
    );
    settle(&venus);
    lines.refresh();
    (lines, controller)
}

fn drawn(lines: &ProblemLines) -> Vec<(std::ops::Range<usize>, Color)> {
    lines
        .underlines()
        .expect("said")
        .items()
        .iter()
        .map(|line| (line.range(), line.color()))
        .collect()
}

#[test]
fn only_the_borrow_is_underlined_while_the_error_is_not_looked_at() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Inline, borrow_error());
    assert_eq!(
        drawn(&lines),
        [(at("&new()")..at("&new()") + 6, COLORS.error)]
    );
    assert!(lines.shown().is_none());
}

#[test]
fn with_the_visual_off_every_diagnostic_is_underlined_whole_as_before() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Off, borrow_error());
    let all = drawn(&lines);
    assert_eq!(all.len(), 3);
    assert!(
        all.contains(&(at("move")..at("});") + 1, COLORS.weak)),
        "{all:?}"
    );
    assert!(!lines.follow(Some(at("&new()"))));
    assert!(lines.shown().is_none());
}

#[test]
fn looking_at_a_place_shows_them_all_in_the_order_of_the_text() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Inline, borrow_error());
    assert!(
        lines.follow(Some(at("move"))),
        "it is another thing to show"
    );
    assert!(
        !lines.follow(Some(at("&new()"))),
        "another place of the same error is not"
    );
    let shown = lines.shown().expect("shown");
    let places: Vec<_> = shown
        .places
        .iter()
        .map(|place| (place.line, place.kind, place.origin))
        .collect();
    assert_eq!(
        places,
        [
            (1, PlaceKind::Borrow, true),
            (2, PlaceKind::Requirement, false),
            (5, PlaceKind::End, false)
        ]
    );
    assert_eq!(shown.lines(), 1..=5);
    assert_eq!(
        shown.labels(true),
        [
            (
                1,
                "\u{2460} temporary value dropped while borrowed".to_owned()
            ),
            (2, format!("\u{2461} {STATIC}")),
            (5, format!("\u{2462} {FREED}")),
        ]
    );
    assert_eq!(shown.labels(false)[1], (2, STATIC.to_owned()));
    // The linked places are underlined for as long as it is shown, each on its first line.
    let all = drawn(&lines);
    assert_eq!(all.len(), 3);
    assert!(
        all.contains(&(at("move")..at("{\r\n        own") + 1, LINKED)),
        "{all:?}"
    );
    assert!(
        all.contains(&(TEXT.len() - 1..TEXT.len(), LINKED)),
        "{all:?}"
    );
    assert!(lines.follow(None), "and gone when it is looked at no more");
    assert!(lines.shown().is_none());
    assert_eq!(drawn(&lines).len(), 1);
}

#[test]
fn the_caret_on_a_place_or_at_its_end_shows_it_and_the_pointer_comes_before_the_caret() {
    let (lines, controller) = drawn_with(LinkedErrorVisual::Gutter, borrow_error());
    controller.select_bytes(0, 0);
    assert!(!lines.follow(None));
    let end = at("&new()") + 6;
    controller.select_bytes(end, end);
    assert!(lines.follow(None));
    assert!(lines.shown().is_some());
    assert!(
        !lines.follow(Some(0)),
        "a pointer on nothing leaves the caret's"
    );
}

#[test]
fn the_error_is_found_at_each_place_and_not_inside_the_block_below_it() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Inline, borrow_error());
    for byte in [at("&new()"), at("move"), TEXT.len() - 1] {
        let found = lines.at(byte);
        assert_eq!(found.len(), 1, "{byte}");
        assert!(
            found[0]
                .message
                .starts_with("temporary value dropped"),
            "{found:?}"
        );
        assert!(found[0].range.contains(&byte), "{found:?}");
    }
    assert!(
        lines.at(at("own\r\n    });")).is_empty(),
        "a name in the block has its own card"
    );
}

#[test]
fn the_places_follow_the_text_typed_above_them() {
    let (lines, controller) = drawn_with(LinkedErrorVisual::Inline, borrow_error());
    controller.set_text(format!("// é\r\n{TEXT}"));
    assert!(lines.follow(Some(at("move") + "// é\r\n".len())));
    let shown = lines.shown().expect("shown");
    assert_eq!(shown.lines(), 2..=6);
}

#[test]
fn an_error_whose_places_are_all_where_it_is_is_drawn_as_any_other() {
    let same = range((1, 14), (1, 20));
    let (lines, _controller) = drawn_with(
        LinkedErrorVisual::Inline,
        json!([{"range": same, "severity": 1, "message": "m", "relatedInformation": [{"location": {"uri": "file:///project/src/main.rs", "range": same}, "message": "same place"}]}]),
    );
    assert!(!lines.follow(Some(at("&new()"))));
    assert_eq!(drawn(&lines).len(), 1);
}

// What rustc says, of the errors a borrow or a move makes.
#[test]
fn what_a_place_does_is_told_by_what_rustc_says_of_a_linked_place() {
    use PlaceKind::*;
    for (message, kind) in [
        ("mutable borrow occurs here", MutableBorrow),
        ("second mutable borrow occurs here", MutableBorrow),
        ("first mutable borrow occurs here", MutableBorrow),
        ("immutable borrow occurs here", SharedBorrow),
        ("borrow of `s` occurs here", Borrow),
        ("`n` is borrowed here", Borrow),
        ("binding `s` declared here", Binding),
        ("first assignment to `n`", Binding),
        (
            "move occurs because `s` has type `String`, which does not implement the `Copy` trait",
            Binding,
        ),
        ("value moved here", Move),
        ("move out of `s` occurs here", Move),
        ("borrow later used here", Use),
        ("immutable borrow later used here", Use),
        ("value borrowed here after move", Use),
        ("value used here after move", Use),
        (
            "`n` is assigned to here but it was already borrowed",
            Assign,
        ),
        (
            "coercion requires that borrow lasts for `'static`",
            Requirement,
        ),
        (
            "argument requires that `x` is borrowed for `'static`",
            Requirement,
        ),
        ("`x` dropped here while still borrowed", End),
        ("temporary value is freed at the end of this statement", End),
        ("expected due to this", Other),
        // A name in the message says nothing of what the place does.
        ("`moved_borrow_freed` has this type", Other),
        ("", Other),
    ] {
        assert_eq!(PlaceKind::of_linked(message), kind, "{message}");
    }
}

#[test]
fn what_the_place_of_the_error_does_is_told_by_the_first_line_of_the_error() {
    use PlaceKind::*;
    for (message, kind) in [
        (
            "cannot borrow `v` as mutable because it is also borrowed as immutable",
            MutableBorrow,
        ),
        (
            "cannot borrow `v` as immutable because it is also borrowed as mutable",
            SharedBorrow,
        ),
        (
            "cannot borrow `v` as mutable more than once at a time",
            MutableBorrow,
        ),
        (
            "cannot borrow `v` as mutable, as it is not declared as mutable",
            MutableBorrow,
        ),
        ("cannot move out of `s` because it is borrowed", Move),
        ("cannot assign to `n` because it is borrowed", Assign),
        ("cannot assign twice to immutable variable `n`", Assign),
        ("borrow of moved value: `s`", Use),
        ("use of moved value: `s`", Use),
        ("`x` does not live long enough", Borrow),
        ("temporary value dropped while borrowed", Borrow),
        (
            "closure may outlive the current function, but it borrows `s`, which is owned by the current function",
            Borrow,
        ),
        ("mismatched types", Other),
    ] {
        assert_eq!(PlaceKind::of_error(message), kind, "{message}");
    }
}

/// What rust-analyzer says of an E0382 in a `println!`: pointers to the macro among the linked places, advice, and a hint over
/// the whole call that says the error again.
fn macro_error() -> Value {
    let (primary, call, held, advised) = (
        range((3, 8), (3, 11)),
        range((1, 4), (4, 7)),
        range((1, 8), (1, 11)),
        range((0, 3), (0, 5)),
    );
    let place = |range: &Value, message: &str| json!({"location": {"uri": "file:///project/src/main.rs", "range": range}, "message": message});
    let hint = |range: &Value, message: &str, said: &str| json!({"range": range, "severity": 4, "message": message, "relatedInformation": [place(&primary, said)]});
    let message = "borrow of moved value: `own`\nvalue borrowed here after move";
    let rendered =
        "error[E0382]: borrow of moved value: `own`\n  |\nnote: consider changing this\n  |\n";
    json!([
        {"range": primary, "severity": 1, "code": "E0382", "message": message, "data": {"rendered": rendered}, "relatedInformation": [
            place(&call, "Error originated from macro call here"),
            place(&call, "Actual error occurred here"),
            place(&held, "value moved here"),
            place(&advised, "consider changing this"),
        ]},
        hint(&call, message, "Exact error occurred here"),
        hint(&held, "value moved here", "original diagnostic"),
        hint(&advised, "consider changing this", "original diagnostic")
    ])
}

#[test]
fn a_pointer_to_a_macro_call_is_no_place_and_the_call_is_not_underlined_again() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Gutter, macro_error());
    assert_eq!(
        drawn(&lines),
        [(at("own\r\n    });")..at("own\r\n    });") + 3, COLORS.error)]
    );
    assert!(lines.follow(Some(at("own\r\n    });"))));
    let shown = lines.shown().expect("shown");
    let places: Vec<_> = shown
        .places
        .iter()
        .map(|place| (place.line, place.message.as_str()))
        .collect();
    assert_eq!(
        places,
        [
            (0, "consider changing this"),
            (1, "value moved here"),
            (3, "borrow of moved value: `own`")
        ]
    );
}

#[test]
fn advice_is_written_but_is_no_stage_of_what_happened() {
    let (lines, _controller) = drawn_with(LinkedErrorVisual::Inline, macro_error());
    lines.follow(Some(at("own\r\n    });")));
    let shown = lines.shown().expect("shown");
    assert_eq!(
        shown.lines(),
        1..=3,
        "the line does not reach up to the advice"
    );
    let stages: Vec<usize> = shown.stages().map(|place| place.line).collect();
    assert_eq!(stages, [1, 3]);
    assert_eq!(
        shown.labels(true),
        [
            (0, "consider changing this".to_owned()),
            (1, "\u{2460} value moved here".to_owned()),
            (3, "\u{2461} borrow of moved value: `own`".to_owned()),
        ],
        "advice has no number"
    );
}
