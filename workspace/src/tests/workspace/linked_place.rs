use super::*;
use refractor_base::scratch::Scratch;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

/// Opens `text` as a file of a workspace, asks for `line` and `column` of it, and says where the caret is: the line from 0 and the
/// byte of that line.
fn caret_after(text: &str, line: usize, column: usize) -> (usize, usize) {
    let scratch = Scratch::new("linked-place");
    let path = scratch.file("src/App.vue", text);
    let mut space = Workspace::new(scratch.0.clone());
    space
        .open_place(
            &Place {
                path: path.clone(),
                line,
                column,
            },
            notify(),
        )
        .expect("a file that is there opens");
    let document = space
        .documents
        .iter()
        .find(|document| document.path == path)
        .expect("open");
    assert_eq!(space.active, Some(document.id), "and is the tab shown");
    let snapshot = document.controller.snapshot();
    let caret = document.controller.value().selection().focus();
    let row = snapshot.byte_to_line(caret);
    (row, caret - snapshot.line_to_byte(row))
}

#[test]
fn the_caret_is_at_the_line_and_the_column_that_were_asked() {
    assert_eq!(caret_after("first\nsecond\nthird\n", 2, 3), (1, 2));
    assert_eq!(caret_after("first\nsecond\nthird\n", 1, 1), (0, 0));
    assert_eq!(
        caret_after("first\nsecond\nthird\n", 3, 6),
        (2, 5),
        "after the last character of a line"
    );
}

#[test]
fn the_column_counts_characters_and_not_bytes() {
    // `\u{4e2d}` is three bytes and one unit, the face is four bytes and two units.
    assert_eq!(
        caret_after("<p>\u{4e2d}\u{1f600}x</p>\n", 1, 5),
        (0, 3 + 3),
        "before the emoji"
    );
    assert_eq!(
        caret_after("<p>\u{4e2d}\u{1f600}x</p>\n", 1, 7),
        (0, 3 + 3 + 4),
        "after it, before the x"
    );
}

#[test]
fn a_place_past_the_text_is_the_nearest_end_of_it_and_never_in_the_next_line() {
    assert_eq!(
        caret_after("first\nsecond\n", 1, 99),
        (0, 5),
        "past the end of a line is its end, not the start of the next"
    );
    assert_eq!(
        caret_after("first\r\nsecond\r\n", 1, 99),
        (0, 5),
        "before the CRLF"
    );
    assert_eq!(
        caret_after("first\nsecond", 2, 99),
        (1, 6),
        "no final line break"
    );
    assert_eq!(
        caret_after("first\nsecond", 99, 1),
        (1, 0),
        "a line past the end is the last"
    );
    assert_eq!(caret_after("", 3, 4), (0, 0), "an empty file");
    assert_eq!(caret_after("\n\n", 2, 5), (1, 0), "an empty line");
}

#[test]
fn a_file_that_is_open_is_shown_and_the_caret_moves_to_the_place() {
    let scratch = Scratch::new("linked-place-open");
    let path = scratch.file("a.vue", "one\ntwo\nthree\n");
    let other = scratch.file("b.vue", "x\n");
    let mut space = Workspace::new(scratch.0.clone());
    space.open(&path, notify()).expect("opens");
    space.open(&other, notify()).expect("opens");
    space
        .open_place(
            &Place {
                path: path.clone(),
                line: 3,
                column: 2,
            },
            notify(),
        )
        .expect("opens");
    assert_eq!(space.documents.len(), 2, "not opened twice");
    let document = space
        .documents
        .iter()
        .find(|document| document.path == path)
        .expect("open");
    assert_eq!(space.active, Some(document.id));
    assert_eq!(
        document.controller.value().selection().focus(),
        "one\ntwo\nt".len()
    );
}

#[test]
fn a_file_that_is_not_there_is_an_error_and_opens_nothing() {
    let scratch = Scratch::new("linked-place-missing");
    let mut space = Workspace::new(scratch.0.clone());
    let missing = Place {
        path: scratch.0.join("gone.vue"),
        line: 1,
        column: 1,
    };
    assert!(space.open_place(&missing, notify()).is_err());
    let folder = Place {
        path: scratch.0.clone(),
        line: 1,
        column: 1,
    };
    assert!(
        space.open_place(&folder, notify()).is_err(),
        "a folder is no file"
    );
    assert!(space.documents.is_empty());
}
