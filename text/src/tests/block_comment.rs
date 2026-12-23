use super::*;
use crate::syntax::SyntaxPalette;

const HTML: BlockMarks = BlockMarks { open: "<!--", close: "-->" };
const CSS: BlockMarks = BlockMarks { open: "/*", close: "*/" };

/// Toggles the comment over what is between the `[` and the `]` of `text`, or at its `|`, and gives the text marked the same way.
fn toggled(text: &str, act: impl FnOnce(&TextEditingController)) -> String {
    let caret = text.contains('|');
    let plain: String = text.chars().filter(|c| !"[]|".contains(*c)).collect();
    let (anchor, focus) = match caret {
        true => (text.find('|').unwrap(), text.find('|').unwrap()),
        false => (text.find('[').unwrap(), text.find(']').unwrap() - 1),
    };
    let controller = TextEditingController::with_text(&plain);
    controller.select_bytes(anchor, focus);
    act(&controller);
    let value = controller.value();
    let mut now = value.text().to_string();
    let range = value.selection().range();
    if caret {
        assert!(range.is_empty());
        now.insert(range.start, '|');
    } else {
        now.insert(range.end, ']');
        now.insert(range.start, '[');
    }
    now
}

fn with(text: &str, marks: BlockMarks) -> String {
    toggled(text, |controller| {
        let selection = controller.value().selection();
        if let Some(edit) = BlockComment::toggle(
            &controller.snapshot(),
            selection.anchor(),
            selection.focus(),
            marks,
        ) {
            edit.apply(controller);
        }
    })
}

#[test]
fn a_line_is_commented_at_its_indent_and_again_is_as_it_was() {
    for (before, after, marks) in [
        ("  <p>a|b</p>\n", "  <!-- <p>a|b</p> -->\n", HTML),
        ("|a {}", "/* |a {} */", CSS),
        ("a {}|", "/* a {}| */", CSS),
        ("  \u{e9}e\u{301}|  \r\nb", "  /* \u{e9}e\u{301}| */  \r\nb", CSS),
    ] {
        assert_eq!(with(before, marks), after);
        assert_eq!(with(after, marks), before);
    }
}

#[test]
fn the_lines_of_a_selection_are_one_comment() {
    let after = with("  [<a>\n\n    <b>]\nc", HTML);
    assert_eq!(after.replace(['[', ']'], ""), "  <!-- <a>\n\n    <b> -->\nc");
    assert_eq!(with(&after, HTML).replace(['[', ']'], ""), "  <a>\n\n    <b>\nc");
    // A line that the selection only reaches the start of is not one of them.
    let after = with("[a\n]b", CSS);
    assert_eq!(after.replace(['[', ']'], ""), "/* a */\nb");
}

#[test]
fn blank_lines_and_an_empty_text_are_left_as_they_are() {
    for text in ["|", "a\n|\nb", "  | \n"] {
        assert_eq!(with(text, HTML), text);
    }
}

#[test]
fn a_comment_is_never_put_round_another() {
    for text in ["a /* b */ c|", "/* a */ b /* c */|", "[a\n/* b */\nc]", "a|*/"] {
        assert_eq!(with(text, CSS), text);
    }
}

#[test]
fn in_a_comment_of_several_lines_that_comment_is_taken_away() {
    assert_eq!(with("x\n/* a\n b|\nc */\ny", CSS), "x\na\n b|\nc\ny");
    assert_eq!(with("/* a */\nb|", CSS), "/* a */\n/* b| */", "a comment that is over is another");
    assert_eq!(with("/**/|", CSS), "|");
    assert_eq!(with("/* a|", CSS), "/* a|", "one that is not closed is left");
}

#[test]
fn one_undo_takes_the_comment_back() {
    let now = toggled("<p>|", |controller| {
        assert!(BlockComment::apply_in(controller, Language::Html, None));
        controller.undo();
    });
    assert_eq!(now, "<p>|");
}

#[test]
fn in_a_page_a_script_and_a_style_are_commented_as_their_own_languages() {
    let syntax = SyntaxHighlighter::for_language(Language::Html, SyntaxPalette::dark())
        .expect("the grammar is built in");
    let page = "<p>x</p>\n<style>\n  a {}\n</style>\n<script>\n  go();\n</script>\n";
    for (line, commented) in [
        ("<p>x</p>", "<!-- <p>x</p> -->"),
        ("a {}", "/* a {} */"),
        ("go();", "// go();"),
        ("<script>", "<!-- <script> -->"),
    ] {
        let controller = TextEditingController::with_text(page);
        let at = page.find(line).unwrap();
        controller.select_bytes(at, at);
        assert!(BlockComment::apply_in(&controller, Language::Html, Some(&syntax)));
        assert_eq!(controller.value().text().to_string(), page.replacen(line, commented, 1));
    }
}

#[test]
fn a_language_with_a_line_comment_uses_it_and_one_with_none_does_nothing() {
    let now = toggled("|x", |controller| {
        assert!(BlockComment::apply_in(controller, Language::Javascript, None));
    });
    assert_eq!(now, "// |x");
    let controller = TextEditingController::with_text("x");
    assert!(!BlockComment::apply_in(&controller, Language::Json, None));
    assert!(!BlockComment::has_comment(Language::Json));
    assert!(BlockComment::has_comment(Language::Css) && BlockComment::has_comment(Language::Html));
}
