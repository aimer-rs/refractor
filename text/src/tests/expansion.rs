use super::*;
use crate::syntax::SyntaxPalette;

fn rust() -> SyntaxHighlighter {
    SyntaxHighlighter::rust(SyntaxPalette::dark())
}

fn at(text: &str, needle: &str) -> usize {
    text.find(needle).expect("in the text")
}

/// The blocks of `text` with the macros that start at each needle expanded to `to`: what lines each replaces, and what it says.
fn blocks(text: &str, needles: &[&str], to: &[&str]) -> Vec<(String, String, String, usize)> {
    let (snapshot, syntax, expansions) =
        (TextSnapshot::from_text(text), rust(), Expansions::default());
    let parts: Vec<String> = to
        .iter()
        .map(|part| (*part).to_owned())
        .collect();
    for needle in needles {
        expansions.show(&snapshot, &syntax, at(text, needle), &parts);
    }
    expansions
        .blocks(&snapshot, &syntax)
        .into_iter()
        .map(|block| {
            (
                text[block.lines].to_owned(),
                block.title,
                block.code,
                block.indent,
            )
        })
        .collect()
}

fn one(
    lines: &str,
    title: &str,
    code: &str,
    indent: usize,
) -> Vec<(String, String, String, usize)> {
    vec![(lines.to_owned(), title.to_owned(), code.to_owned(), indent)]
}

#[test]
fn what_shares_the_lines_of_a_call_is_kept_round_its_expansion() {
    assert_eq!(
        blocks(
            "fn f() {\r\n    let é = vec![1];\r\n}",
            &["vec!"],
            &["into_vec(\n    [1],\n)\n"]
        ),
        one(
            "    let é = vec![1];",
            "// Macro expansion of vec![..]",
            "let é = into_vec(\n    [1],\n);",
            4
        )
    );
    assert_eq!(
        blocks("make!(\n    one\n)", &["make!"], &["fn one() {}"]),
        one(
            "make!(\n    one\n)",
            "// Macro expansion of make!(..)",
            "fn one() {}",
            0
        ),
        "many lines, and no final line break"
    );
}

#[test]
fn a_derive_stands_for_its_attribute_with_all_that_its_traits_give() {
    assert_eq!(
        blocks(
            "#[derive(A, B)]\nstruct S;",
            &["#["],
            &["impl A for S {}\n", "impl B for S {}\n"]
        ),
        one(
            "#[derive(A, B)]",
            "// Macro expansion of #[derive(A, B)]",
            "impl A for S {}\nimpl B for S {}",
            0
        )
    );
    assert_eq!(
        blocks("#[derive(A)] struct S;\n", &["#["], &["impl A for S {}"]),
        one(
            "#[derive(A)] struct S;",
            "// Macro expansion of #[derive(A)]",
            "impl A for S {}\nstruct S;",
            0
        ),
        "an item on the same line is not lost"
    );
}

#[test]
fn an_attribute_macro_stands_for_the_item_too() {
    assert_eq!(
        blocks(
            "mod m {\n\t#[twice]\n\tfn f() {\n\t}\n}\n",
            &["#["],
            &["fn f() {}\nfn g() {}"]
        ),
        one(
            "\t#[twice]\n\tfn f() {\n\t}",
            "// Macro expansion of #[twice]",
            "fn f() {}\nfn g() {}",
            1
        )
    );
}

#[test]
fn the_header_writes_the_macro_with_the_brackets_it_was_given() {
    let header = |source: &str, at: &str| blocks(source, &[at], &["x"])[0].1.clone();
    assert_eq!(
        header("thread_local! {\n    static A: u8 = 0;\n}", "thread_local!"),
        "// Macro expansion of thread_local!{..}"
    );
    assert_eq!(
        header("fn f() { a::b!(); }", "a::b!"),
        "// Macro expansion of a::b!(..)"
    );
    assert_eq!(
        header(
            "#[tokio::main(flavor = \"current_thread\")]\nasync fn main() {}",
            "#["
        ),
        "// Macro expansion of #[tokio::main(..)]"
    );
}

#[test]
fn no_line_is_in_two_blocks() {
    let both = blocks("fn f() { a!(); b!(); }", &["a!", "b!"], &["x"]);
    assert_eq!(
        both,
        one(
            "fn f() { a!(); b!(); }",
            "// Macro expansion of b!(..)",
            "fn f() { a!(); x; }",
            0
        ),
        "the one asked for last"
    );
    let nested = blocks("#[twice]\nfn f() {\n    a!();\n}", &["a!", "#["], &["x"]);
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].1, "// Macro expansion of #[twice]");
    let apart = blocks("a!();\nb!();\n", &["b!", "a!"], &["x"]);
    assert_eq!(
        apart
            .iter()
            .map(|block| block.1.as_str())
            .collect::<Vec<_>>(),
        [
            "// Macro expansion of a!(..)",
            "// Macro expansion of b!(..)"
        ]
    );
}

#[test]
fn a_block_moves_with_what_is_typed_before_it_and_goes_when_its_start_does() {
    let (syntax, expansions) = (rust(), Expansions::default());
    let text = TextSnapshot::from_text("fn f() {}\nvec![1];\n");
    expansions.show(&text, &syntax, 10, &["x".to_owned()]);
    let longer = text.with_replaced(0..0, "// é\n");
    assert_eq!(expansions.anchors(&longer), [16]);
    assert_eq!(expansions.blocks(&longer, &syntax).len(), 1);
    let gone = longer.with_replaced(16..24, "");
    assert!(expansions.blocks(&gone, &syntax).is_empty());
    assert!(expansions.is_empty());
}

#[test]
fn a_block_is_hidden_when_asked_and_nothing_else_is() {
    let (syntax, expansions) = (rust(), Expansions::default());
    let text = TextSnapshot::from_text("a!();\nb!();\n");
    expansions.show(&text, &syntax, 0, &["x".to_owned()]);
    assert!(!expansions.hide(&text, 6));
    assert!(expansions.hide(&text, 0));
    assert!(expansions.is_empty());
    // A place that is no macro is not expanded.
    expansions.show(&text, &syntax, 5, &["x".to_owned()]);
    assert!(expansions.is_empty());
}

#[test]
fn the_lines_of_a_block_cannot_be_edited_and_the_others_can() {
    let (syntax, expansions) = (rust(), Expansions::default());
    // Lines: "", the macro on bytes 3..8, and "z".
    let text = TextSnapshot::from_text("é\n\na!();\r\nz\n");
    let start = 4;
    let end = start + "a!();".len();
    expansions.show(&text, &syntax, start, &["x".to_owned()]);
    let protects = |range: Range<usize>| expansions.protects(&text, &syntax, range);
    for inside in [
        start..start,
        end..end,
        start + 1..start + 2,
        start - 1..start + 1,
        end..end + 2,
        0..text.len(),
    ] {
        assert!(protects(inside.clone()), "{inside:?}");
    }
    for outside in [
        0..0,
        3..3,
        end + 2..end + 2,
        0..2,
        3..start,
        end + 2..end + 3,
    ] {
        assert!(!protects(outside.clone()), "{outside:?}");
    }
    assert!(!Expansions::default().protects(&text, &syntax, 0..text.len()));
    // Taking the line break before the block would join its first line to a line that has text.
    let text = TextSnapshot::from_text("//z\na!();");
    let expansions = Expansions::default();
    expansions.show(&text, &syntax, 4, &["x".to_owned()]);
    assert!(expansions.protects(&text, &syntax, 3..4));
}

#[test]
fn the_keys_that_delete_are_refused_where_they_would_take_a_line_break_of_a_block() {
    let (syntax, expansions) = (rust(), Expansions::default());
    let text = TextSnapshot::from_text("//z\r\na!();\r\n//é\r\n");
    let (start, end) = (5, 10);
    expansions.show(&text, &syntax, start, &["x".to_owned()]);
    let refused = |caret: usize, backwards: bool| {
        expansions.refuses_deletion(&text, &syntax, caret..caret, backwards)
    };
    assert!(
        refused(3, false),
        "Delete at the end of the line before joins the block to it"
    );
    assert!(
        refused(end + 2, true),
        "Backspace at the start of the line after"
    );
    assert!(!refused(3, true));
    assert!(!refused(end + 2, false));
    assert!(!refused(0, true));
    assert!(!refused(text.len(), false));
    assert!(expansions.refuses_deletion(&text, &syntax, 0..start + 1, true));
}

#[test]
fn a_block_is_found_by_the_line_it_starts_on_and_comes_back_with_its_macro() {
    let (syntax, expansions) = (rust(), Expansions::default());
    let text = TextSnapshot::from_text("fn f() {}\nmake!(\n    a\n);\n");
    expansions.show(&text, &syntax, 10, &["x".to_owned()]);
    assert_eq!(expansions.starting_on(&text, &syntax, 1), Some(10));
    assert_eq!(expansions.starting_on(&text, &syntax, 2), None);
    // Commented out for a moment, the text parses to no macro there: it is not forgotten for that.
    let commented = text.with_replaced(10..10, "//");
    assert!(
        expansions
            .blocks(&commented, &syntax)
            .is_empty()
    );
    assert!(!expansions.protects(&commented, &syntax, 0..commented.len()));
    let mended = commented.with_replaced(10..12, "");
    assert_eq!(expansions.starting_on(&mended, &syntax, 1), Some(10));
}
