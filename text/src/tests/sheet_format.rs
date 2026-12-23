use super::*;

#[test]
fn a_gap_of_several_blank_lines_becomes_one() {
    assert_eq!(
        SheetFormat::tidied("a {\n    top: 0;\n}\n\n\n\n/* \u{e9} */\n\n\nb {}\n").as_deref(),
        Some("a {\n    top: 0;\n}\n\n/* \u{e9} */\n\nb {}\n")
    );
    assert_eq!(SheetFormat::tidied("a {}\r\n\r\n  \r\nb {}").as_deref(), Some("a {}\r\n\r\nb {}"));
    assert_eq!(SheetFormat::tidied("// don't\n\n\na {}").as_deref(), Some("// don't\n\na {}"));
    assert_eq!(SheetFormat::tidied("a { content: \"/*\" }\n\n\nb {}").as_deref(), Some("a { content: \"/*\" }\n\nb {}"));
}

#[test]
fn a_comment_a_string_and_a_gap_of_one_line_are_left_as_they_are() {
    for sheet in ["", "\n", "a {}", "a {}\n\nb {}\n", "/* a\n\n\n b */\n", "a { content: \"x\\\n\\\n\\\n\" }\n"] {
        assert_eq!(SheetFormat::tidied(sheet), None, "{sheet:?}");
    }
}
