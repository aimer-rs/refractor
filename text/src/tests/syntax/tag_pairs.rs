use aimer::input::input::TextSnapshot;

use super::*;
use crate::syntax::{AppLanguage, SyntaxHighlighter, SyntaxPalette};

type Look = fn(&SyntaxHighlighter, &TextSnapshot, usize) -> Option<Pair>;

/// The two halves of the pair that `look` finds at the `|` of `text`, with the bytes they start at, and how deep it is.
fn found(language: AppLanguage, text: &str, look: Look) -> Option<(String, usize, String, usize, usize)> {
    let caret = text.find('|').expect("a | marks the caret");
    let text = text.replacen('|', "", 1);
    let syntax = SyntaxHighlighter::for_language(language, SyntaxPalette::dark()).expect("built in");
    look(&syntax, &TextSnapshot::from_text(&text), caret).map(|pair| {
        let (open, close) = (text[pair.open.clone()].to_owned(), text[pair.close.clone()].to_owned());
        (open, pair.open.start, close, pair.close.start, pair.depth)
    })
}

fn beside(text: &str) -> Option<(String, usize, String, usize, usize)> {
    found(AppLanguage::Html, text, SyntaxHighlighter::pair_beside)
}

fn around(text: &str) -> Option<(String, usize, String, usize, usize)> {
    found(AppLanguage::Html, text, SyntaxHighlighter::pair_around)
}

fn pair(open: &str, at: usize, close: &str, end: usize, depth: usize) -> Option<(String, usize, String, usize, usize)> {
    Some((open.to_owned(), at, close.to_owned(), end, depth))
}

#[test]
fn a_caret_anywhere_in_a_tag_or_at_its_edge_is_beside_the_two_whole_tags() {
    let div = pair("<div class=\"a\">", 0, "</div>", 16, 0);
    for text in [
        "|<div class=\"a\">x</div>",
        "<d|iv class=\"a\">x</div>",
        "<div class=\"|a\">x</div>",
        "<div class=\"a\">|x</div>",
        "<div class=\"a\">x|</div>",
        "<div class=\"a\">x</di|v>",
        "<div class=\"a\">x</div>|",
    ] {
        assert_eq!(beside(text), div, "{text}");
    }
    assert_eq!(beside("<p>\u{e9}e\u{301}</p|>"), pair("<p>", 0, "</p>", 8, 0), "after letters of more than a byte");
    assert_eq!(beside("<ul\r\n  id=x|\r\n>\r\n</ul>"), pair("<ul\r\n  id=x\r\n>", 0, "</ul>", 16, 0), "a tag of several lines");
}

#[test]
fn of_tags_of_the_same_name_the_one_that_goes_with_it_is_found_and_how_deep() {
    assert_eq!(beside("<b><b>x</b|></b>"), pair("<b>", 3, "</b>", 7, 1));
    assert_eq!(beside("<b><b>x</b></b|>"), pair("<b>", 0, "</b>", 11, 0));
    assert_eq!(beside("<b><i></i>|</b>"), pair("<i>", 3, "</i>", 6, 1), "the one before the caret");
}

#[test]
fn a_tag_with_no_other_half_and_a_place_in_no_tag_are_beside_nothing() {
    for text in [
        "|",
        "x|",
        "<p>a|b</p>",
        "<br|>",
        "<div><img src=a|></div>",
        "<li|>one",
        "<i|/>",
        "</b|>",
        "<!-- <b|></b> -->",
    ] {
        assert_eq!(beside(text), None, "{text}");
    }
}

#[test]
fn the_innermost_element_that_holds_the_caret_is_around_it() {
    assert_eq!(around("<div>\n<p>a|b</p>\n</div>"), pair("<p>", 6, "</p>", 11, 1));
    assert_eq!(around("<div>\n|\n<p>ab</p></div>"), pair("<div>", 0, "</div>", 16, 0));
    assert_eq!(around("<ul>\n<li>on|e\n</ul>"), pair("<ul>", 0, "</ul>", 13, 0), "past one that is not closed");
    assert_eq!(around("<div><br>|</div>"), pair("<div>", 0, "</div>", 9, 0));
    assert_eq!(around("<p>a</p>|"), None);
    assert_eq!(around("|"), None);
}

#[test]
fn a_bracket_in_a_style_or_a_script_is_found_before_the_tag_that_holds_it() {
    let style = "<style>\nb { top: 0 }\n</style>";
    assert_eq!(beside(&style.replacen("{", "{|", 1)), pair("{", 10, "}", 19, 0));
    assert_eq!(around(&style.replacen("top", "t|op", 1)), pair("{", 10, "}", 19, 0));
    assert_eq!(around(&style.replacen("b ", "b| ", 1)), pair("<style>", 0, "</style>", 21, 0));
    assert_eq!(beside(&style.replacen("</sty", "</sty|", 1)), pair("<style>", 0, "</style>", 21, 0));
    assert_eq!(around("<script>f(a, [1|])</script>"), pair("[", 13, "]", 15, 1));
}

#[test]
fn the_tags_of_jsx_go_together_too_and_so_do_its_braces() {
    let look = |text: &str, look: Look| found(AppLanguage::Javascript, text, look);
    let jsx = "x = <App.Bar id={a}>{b}</App.Bar>;";
    let tags = pair("<App.Bar id={a}>", 4, "</App.Bar>", 23, 0);
    assert_eq!(look(&jsx.replacen(" id", " i|d", 1), SyntaxHighlighter::pair_beside), tags);
    assert_eq!(look(&jsx.replacen("{b", "{|b", 1), SyntaxHighlighter::pair_around), pair("{", 20, "}", 22, 0));
    assert_eq!(look("x = <>a|b</>;", SyntaxHighlighter::pair_around), pair("<>", 4, "</>", 8, 0));
}

#[test]
fn the_tags_follow_the_text_as_it_is_edited() {
    let syntax = SyntaxHighlighter::for_language(AppLanguage::Html, SyntaxPalette::dark()).expect("built in");
    let at = |text: &str, caret| {
        syntax
            .pair_beside(&TextSnapshot::from_text(text), caret)
            .map(|pair| (pair.open, pair.close))
    };
    assert_eq!(at("<p>a</p>", 2), Some((0..3, 4..8)));
    assert_eq!(at("<p>a b</p>", 2), Some((0..3, 6..10)));
    assert_eq!(at("<p>a b</", 2), None);
}
