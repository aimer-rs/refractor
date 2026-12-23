use refractor_base::language::Language;

use super::*;
use crate::syntax::SyntaxPalette;

/// Types `typed` where the `|` of `text` is, and gives the text with a `|` where the caret is.
fn typed(text: &str, typed: &str) -> String {
    after(text, |controller, syntax| {
        if !AutoTag::apply_typed(controller, syntax, typed) {
            let caret = controller.value().selection().range();
            controller.replace_range(caret, typed);
        }
    })
}

fn after(text: &str, act: impl FnOnce(&TextEditingController, &SyntaxHighlighter)) -> String {
    let at = text.find('|').expect("the caret");
    let controller = TextEditingController::with_text(&text.replacen('|', "", 1));
    controller.select_bytes(at, at);
    let syntax = SyntaxHighlighter::for_language(Language::Html, SyntaxPalette::dark())
        .expect("the grammar is built in");
    act(&controller, &syntax);
    let mut now = controller.value().text().to_string();
    now.insert(controller.value().selection().range().end, '|');
    now
}

#[test]
fn the_end_of_a_start_tag_puts_the_closing_tag_after_the_caret() {
    assert_eq!(typed("<div|", ">"), "<div>|</div>");
    assert_eq!(typed("<my-el a=\"1\" b|\n", ">"), "<my-el a=\"1\" b>|</my-el>\n");
    assert_eq!(typed("<ul>\r\n  <li|\r\n</ul>", ">"), "<ul>\r\n  <li>|</li>\r\n</ul>");
    assert_eq!(typed("<a\n  href='x'\n|", ">"), "<a\n  href='x'\n>|</a>");
    assert_eq!(typed("<p>\u{e9}e\u{301}</p><DIV|", ">"), "<p>\u{e9}e\u{301}</p><DIV>|</DIV>");
    assert_eq!(typed("<script|", ">"), "<script>|</script>");
}

#[test]
fn what_is_not_the_end_of_a_start_tag_is_typed_as_it_is() {
    for text in [
        "|",
        "a |",
        "</div|",
        "<br|",
        "<IMG src=\"a\"|",
        "<path /|",
        "<!DOCTYPE html|",
        "<!-- <b|",
        "<!-- <b| -->",
        "<a title=\"x |\"",
        "<a title=\"x <b|\"",
        "<a title='x <b|'",
        "<div>|",
        "1 < 2 |",
        "<script>if (a<b|)</script>",
        "<script>a<b|",
        "<style>a|</style>",
        "<b|word",
        "<b|</b>",
    ] {
        assert_eq!(typed(text, ">"), text.replacen('|', ">|", 1), "{text:?}");
    }
    assert_eq!(typed("|", "<"), "<|");
}

#[test]
fn a_tag_is_found_after_an_attribute_that_has_a_bracket_in_it_and_after_a_script() {
    assert_eq!(typed("<a title=\"1 > 0\"|", ">"), "<a title=\"1 > 0\">|</a>");
    assert_eq!(typed("<script>a<b</script><i|", ">"), "<script>a<b</script><i>|</i>");
    assert_eq!(typed("<!-- <b --><i|", ">"), "<!-- <b --><i>|</i>");
    assert_eq!(typed("<p>don't <i|", ">"), "<p>don't <i>|</i>");
}

#[test]
fn a_comparison_in_a_script_that_is_longer_than_what_is_read_is_not_a_tag() {
    let long = "let x = 1;\n".repeat(AutoTag::LOOKBEHIND / 8);
    let text = format!("<script>\n{long}if (a<b && c| 2) {{}}\n</script>");
    assert_eq!(typed(&text, ">"), text.replacen('|', ">|", 1));
    let text = format!("<!--\n{long}<b| \n-->");
    assert_eq!(typed(&text, ">"), text.replacen('|', ">|", 1));
}

#[test]
fn one_undo_takes_the_whole_of_it_back() {
    let now = after("<div|", |controller, syntax| {
        assert!(AutoTag::apply_typed(controller, syntax, ">"));
        controller.undo();
    });
    assert_eq!(now, "<div|");
}

#[test]
fn a_selection_is_replaced_by_what_is_typed() {
    let controller = TextEditingController::with_text("<div x");
    controller.select_bytes(4, 6);
    let syntax = SyntaxHighlighter::for_language(Language::Html, SyntaxPalette::dark())
        .expect("the grammar is built in");
    assert!(!AutoTag::apply_typed(&controller, &syntax, ">"));
}

#[test]
fn return_between_the_tags_puts_the_closing_one_on_its_own_line() {
    let split = |text: &str| {
        after(text, |controller, syntax| {
            AutoTag::apply_return(controller, syntax, 2);
        })
    };
    assert_eq!(split("<div>|</div>"), "<div>\n  |\n</div>");
    assert_eq!(split("  <ul a='1'>|</ul>\n"), "  <ul a='1'>\n    |\n  </ul>\n");
    assert_eq!(split("\t<ul>|</ul>"), "\t<ul>\n\t\t|\n\t</ul>");
    for text in ["</b>|</div>", "<b>|</body>", "|</b>", "<br>|</p>", "|"] {
        assert_eq!(split(text), text);
    }
}

#[test]
fn return_after_a_start_tag_goes_on_a_level_deeper_than_the_line_the_tag_begins_on() {
    let split = |text: &str| {
        after(text, |controller, syntax| {
            AutoTag::apply_return(controller, syntax, 2);
        })
    };
    assert_eq!(split("<body>|"), "<body>\n  |");
    assert_eq!(split("<body>|\n</body>"), "<body>\n  |\n</body>");
    assert_eq!(split("  <p>|text</p>"), "  <p>\n    |text</p>");
    assert_eq!(split("  <ul>|<li>"), "  <ul>\n    |<li>");
    assert_eq!(split("  <div\n      class=\"a\"\n      id=b>|\n"), "  <div\n      class=\"a\"\n      id=b>\n    |\n");
    assert_eq!(split("<div\n    id=b>|</div>"), "<div\n    id=b>\n  |\n</div>");
    assert_eq!(split("\t<style>|\n"), "\t<style>\n\t\t|\n");
    // The page itself is an element as any other.
    assert_eq!(split("<html lang=\"en\">|"), "<html lang=\"en\">\n  |");
    assert_eq!(split("<html>|</html>"), "<html>\n  |\n</html>");
    for text in ["<br>|", "<i/>|", "<b>x</b>|", "<!-- <b>|", "<script>a<b>|</script>", "<b |>", "x > |"] {
        assert_eq!(split(text), text);
    }
}

#[test]
fn a_closing_tag_that_is_typed_on_its_own_line_goes_as_deep_as_the_tag_it_closes() {
    let page = "<body>\n  <div>\n    <p>x</p>\n    ";
    assert_eq!(typed(&format!("{page}<|"), "/"), "<body>\n  <div>\n    <p>x</p>\n  </|");
    assert_eq!(typed(&format!("{page}<|\n</body>"), "/"), "<body>\n  <div>\n    <p>x</p>\n  </|\n</body>");
    // The name says which, where it is not the innermost.
    assert_eq!(typed("<ul>\n  <li>one\n  </ul|", ">"), "<ul>\n  <li>one\n</ul>|");
    assert_eq!(typed(&format!("{page}</DIV|"), ">"), "<body>\n  <div>\n    <p>x</p>\n  </DIV>|");
    assert_eq!(typed("<div>\n<b>\u{e9}</b>\n\t\t<|", "/"), "<div>\n<b>\u{e9}</b>\n</|");
    assert_eq!(typed("<div>\n    <br>\n    <|", "/"), "<div>\n    <br>\n</|", "past one that holds nothing");
}

#[test]
fn a_closing_tag_that_closes_nothing_or_is_not_alone_on_its_line_stays_where_it_is() {
    for (text, key) in [
        ("  <|", "/"),
        ("<div>\n  x<|", "/"),
        ("<div>\n  <p>x</p>\n  </b|", ">"),
        ("<div>\n</div>\n  <|", "/"),
        ("<!-- <div>\n  <|\n-->", "/"),
        ("<div>\n<|", "/"),
        ("<img |", "/"),
        ("|", "/"),
    ] {
        assert_eq!(typed(text, key), text.replacen('|', &format!("{key}|"), 1), "{text:?}");
    }
}
