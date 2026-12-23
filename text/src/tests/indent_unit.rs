use super::*;

fn unit(text: &str) -> usize {
    IndentUnit::new(Language::Html, 4).of(&TextSnapshot::from_text(text))
}

#[test]
fn the_level_is_the_step_that_most_lines_take() {
    assert_eq!(unit("<ul>\n  <li>\n    <b>\n    </b>\n  </li>\n</ul>"), 2);
    assert_eq!(unit("<ul>\r\n   <li>\r\n\r\n      <b>\r\n"), 3);
    assert_eq!(unit("<a\n        b>\n  <c>\n    <d>"), 2, "one line that is put in line with another");
    assert_eq!(unit("a\n  b\nc\n    d"), 2, "as many of each");
}

#[test]
fn a_text_that_does_not_say_has_the_level_of_the_settings() {
    for text in ["", "a", "a\nb\n", "   \n  \n", "/*\n * a\n */", "a\n\tb\n\t\tc", "\u{e9}\n\u{e9}"] {
        assert_eq!(unit(text), 4, "{text:?}");
    }
}

#[test]
fn it_is_read_again_only_for_another_text() {
    let unit = IndentUnit::new(Language::Html, 4);
    let text = TextSnapshot::from_text("a\n  b");
    assert_eq!(unit.of(&text), 2);
    assert_eq!(unit.of(&text.clone()), 2);
    assert_eq!(unit.of(&TextSnapshot::from_text("a\n   b")), 3);
}

#[test]
fn only_a_page_is_read_for_it() {
    let text = TextSnapshot::from_text("a\n  b");
    assert_eq!(IndentUnit::new(Language::Rust, 4).of(&text), 4);
    assert_eq!(IndentUnit::new(Language::Rust, 0).of(&text), 1);
}

#[test]
fn a_page_is_formatted_with_the_level_it_has_unless_that_is_no_width_for_one() {
    let level = |text: &str| IndentUnit::new(Language::Html, 4).for_format(&TextSnapshot::from_text(text));
    assert_eq!(level("a\n  b"), 2);
    assert_eq!(level("a\n   b"), 4);
    assert_eq!(level("a\n       b"), 4);
    assert_eq!(level(""), 4);
}
