use aimer::input::input::TextSnapshot;

use super::*;
use crate::syntax::SyntaxPalette;

/// The text with the macro that starts at `needle` written out as `parts`, or nothing where it cannot be.
fn written_out(text: &str, needle: &str, parts: &[&str]) -> Option<String> {
    let (snapshot, syntax) = (
        TextSnapshot::from_text(text),
        SyntaxHighlighter::rust(SyntaxPalette::dark()),
    );
    let anchor = text.find(needle).expect("in the text");
    let parts: Vec<String> = parts
        .iter()
        .map(|part| (*part).to_owned())
        .collect();
    let (lines, with) = replacement(&snapshot, &syntax, anchor, &parts)?;
    Some(format!(
        "{}{with}{}",
        &text[..lines.start],
        &text[lines.end..]
    ))
}

#[test]
fn every_line_of_the_expansion_is_indented_as_the_macro_was_and_what_is_round_it_stays() {
    assert_eq!(
        written_out(
            "fn f() {\n    let é = vec![1];\n}\n",
            "vec!",
            &["into_vec(\n    [1],\n\n)\n"]
        )
        .as_deref(),
        Some("fn f() {\n    let é = into_vec(\n        [1],\n\n    );\n}\n"),
        "a blank line gets no spaces"
    );
    assert_eq!(
        written_out(
            "mod m {\n\t#[twice]\n\tfn f() {\n\t}\n}",
            "#[",
            &["fn f() {}\nfn g() {}"]
        )
        .as_deref(),
        Some("mod m {\n\tfn f() {}\n\tfn g() {}\n}")
    );
    assert_eq!(
        written_out("make!(\n    one\n)", "make!", &["fn one() {}"]).as_deref(),
        Some("fn one() {}"),
        "many lines, and no final line break"
    );
}

#[test]
fn a_file_of_crlf_line_breaks_gets_no_other() {
    assert_eq!(
        written_out("fn f() {\r\n    a!();\r\n}\r\n", "a!", &["x();\ny()"]).as_deref(),
        Some("fn f() {\r\n    x();\r\n    y();\r\n}\r\n")
    );
}

#[test]
fn nothing_is_put_before_a_line_that_is_inside_a_string() {
    let expansion =
        "f(\"a\nb \\\" c\n\", br#\"d\n\" e\n\"#, '\"', '\\'', \"//\", x::<'a>());\n// \"\ng()";
    assert_eq!(
        written_out("fn f() {\n    a!();\n}", "a!", &[expansion]).as_deref(),
        Some(
            "fn f() {\n    f(\"a\nb \\\" c\n\", br#\"d\n\" e\n\"#, '\"', '\\'', \"//\", x::<'a>());\n    // \"\n    g();\n}"
        )
    );
}

#[test]
fn a_derive_is_not_written_out_and_neither_is_what_is_not_there() {
    assert_eq!(
        written_out("#[derive(A)]\nstruct S;", "#[", &["impl A for S {}"]),
        None
    );
    assert_eq!(written_out("fn f() {}", "fn", &["x"]), None);
    let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
    assert_eq!(
        replacement(&TextSnapshot::from_text(""), &syntax, 0, &["x".to_owned()]),
        None
    );
}
