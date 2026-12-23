//! The colors of HTML, CSS and JavaScript, and of the two that are written inside the first.

use std::time::Instant;

use aimer::Color;
use aimer::input::input::{TextEditingController, TextSnapshot};

use super::{AppLanguage, SyntaxHighlighter, SyntaxPalette};

fn highlighter(language: AppLanguage) -> SyntaxHighlighter {
    SyntaxHighlighter::for_language(language, SyntaxPalette::dark()).expect("the grammar is built in")
}

/// The color that the first `needle` of `source` has.
fn color_of(language: AppLanguage, source: &str, needle: &str) -> Option<Color> {
    let text = TextSnapshot::from_text(source);
    let at = source.find(needle).expect("the text has it");
    highlighter(language)
        .ranges(&text, 0..text.len())
        .iter()
        .find(|run| run.range.contains(&at))
        .and_then(|run| run.style.color)
}

#[test]
fn css_has_the_colors_of_its_selectors_properties_values_and_comments() {
    let palette = SyntaxPalette::dark();
    let css = "/* note */\n@media print {\n  .btn { color: #fff; width: 10px; content: \"x\"; }\n}";
    let color = |needle| color_of(AppLanguage::Css, css, needle);
    assert_eq!(color("/* note"), Some(palette.comment));
    assert_eq!(color("@media"), Some(palette.keyword));
    assert_eq!(color("color"), Some(palette.property));
    assert_eq!(color("10"), Some(palette.number));
    assert_eq!(color("\"x\""), Some(palette.string));
}

#[test]
fn javascript_has_the_colors_of_its_keywords_strings_and_comments() {
    let palette = SyntaxPalette::dark();
    let js = "// note\r\nconst name = 'caf\u{e9}';\r\nfunction go() { return 42; }";
    let color = |needle| color_of(AppLanguage::Javascript, js, needle);
    assert_eq!(color("// note"), Some(palette.comment));
    assert_eq!(color("const"), Some(palette.keyword));
    assert_eq!(color("'caf"), Some(palette.string));
    assert_eq!(color("go"), Some(palette.function));
    assert_eq!(color("42"), Some(palette.number));
}

#[test]
fn html_has_the_colors_of_css_and_javascript_where_they_are_written() {
    let palette = SyntaxPalette::dark();
    let html = "<!-- note -->\n<p class=\"box\">\u{e9}</p>\n<style>\nb { color: red }\n</style>\n<script>\nconst n = 7;\n</script>";
    let color = |needle| color_of(AppLanguage::Html, html, needle);
    assert_eq!(color("<!-- note"), Some(palette.comment));
    assert_eq!(color("class"), Some(palette.attribute));
    assert_eq!(color("color"), Some(palette.property));
    assert_eq!(color("const"), Some(palette.keyword));
    assert_eq!(color("7"), Some(palette.number));
}

#[test]
fn an_empty_text_and_one_that_is_cut_short_are_no_trouble() {
    for language in [AppLanguage::Html, AppLanguage::Css, AppLanguage::Javascript] {
        for source in ["", "<", "<style>a {", "<script>`${", "/*", "a { b: \"", "<!--"] {
            let text = TextSnapshot::from_text(source);
            let _ = highlighter(language).ranges(&text, 0..text.len());
        }
    }
}

/// The name of `source` that the first `needle` in it begins, which the server can be asked about.
fn name_at(language: AppLanguage, source: &str, needle: &str) -> Option<String> {
    let text = TextSnapshot::from_text(source);
    let at = source.find(needle).expect("the text has it");
    highlighter(language)
        .link_at(&text, at)
        .map(|name| source[name].to_owned())
}

#[test]
fn the_names_of_a_page_and_of_a_sheet_are_what_is_asked_about() {
    let css = "/* c */ @media print { .btn, #top { color: red; } }";
    let name = |needle| name_at(AppLanguage::Css, css, needle);
    assert_eq!(name("media").as_deref(), Some("@media"));
    assert_eq!(name("btn").as_deref(), Some("btn"));
    assert_eq!(name("top").as_deref(), Some("top"));
    assert_eq!(name("color").as_deref(), Some("color"));
    assert_eq!(name("red").as_deref(), Some("red"));
    assert_eq!(name("c */"), None, "a comment names nothing");

    let html = "<p class=\"x\">\u{e9} text</p><style>b { width: 0 }</style><script>const n = go(\"s\");</script>";
    let name = |needle| name_at(AppLanguage::Html, html, needle);
    assert_eq!(name("p class").as_deref(), Some("p"));
    assert_eq!(name("class").as_deref(), Some("class"));
    assert_eq!(name("text"), None);
    assert_eq!(name("width").as_deref(), Some("width"));
    assert_eq!(name("go").as_deref(), Some("go"));
    assert_eq!(name("s\""), None, "a string names nothing");
}

/// Makes each edit of `edits` in `source`, and checks that the colors kept over them are those of a fresh parse.
fn assert_colors_follow(source: &str, edits: &[(usize, usize, &str)]) {
    let controller = TextEditingController::with_text(source);
    let kept = highlighter(AppLanguage::Html);
    let _ = kept.ranges(&controller.snapshot(), 0..source.len());
    for &(start, end, put) in edits {
        controller.replace_range(start..end, put);
        let text = controller.snapshot();
        let now = kept.ranges(&text, 0..text.len());
        let fresh = highlighter(AppLanguage::Html).ranges(&text, 0..text.len());
        assert_eq!(now, fresh, "after {put:?} at {start} in {:?}", controller.value().text());
    }
}

#[test]
fn a_comment_that_is_opened_in_a_script_colors_the_lines_after_it() {
    let html = "<p>\u{e9}</p>\n<script>\nlet a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\nlet e = 5;\n</script>\n<style>\na { color: red }\n</style>\n";
    let at = html.find("let a").expect("the script");
    let style = html.find("a {").expect("the style");
    assert_colors_follow(html, &[(at, at, "/"), (at + 1, at + 1, "*"), (at, at + 2, "")]);
    assert_colors_follow(html, &[(style, style, "/*"), (at, at, "`"), (at, at + 1, ""), (0, 0, "<b>\u{e9}</b>")]);
}

#[test]
fn a_script_that_is_made_taken_away_or_joined_to_another_has_the_right_colors() {
    let html = "<script>let a = 1;</script><b>x</b><script>let b = `2`;</script>\r\n<style>a { top: 0 }</style>";
    let first_end = html.find("</script>").expect("an end");
    let second = html.rfind("<script>").expect("a start");
    assert_colors_follow(html, &[(first_end, second + 8, " "), (first_end, first_end + 1, "</script><script>")]);
    assert_colors_follow(html, &[(0, 1, ""), (0, 0, "<")]);
    assert_colors_follow(html, &[(8, first_end, ""), (8, 8, "const x = 'y';")]);
    assert_colors_follow(html, &[(0, html.len(), ""), (0, 0, "<style>b{}</style>")]);
}

/// What a key costs in a page with a long script, on the lines that are on screen:
/// `cargo nextest run -p refractor-text --run-ignored only measure_a_key --no-capture`.
#[test]
#[ignore = "a measurement"]
fn measure_a_key_in_a_page_with_a_long_script() {
    let line = "  const total = items.map((x) => x.price * 2).filter(Boolean); // sum\n";
    for lines in [0, 150, 1500, 6000] {
        let html = format!("<p>a</p>\n<script>\n{}</script>\n<style>\n{}</style>\n", line.repeat(lines), "a { color: red; }\n".repeat(lines));
        let hl = highlighter(AppLanguage::Html);
        let controller = TextEditingController::with_text(&html);
        for (name, at) in [("markup", 4), ("script", 9 + 9 + line.len() * (lines / 2))] {
            let mut times = Vec::new();
            for _ in 0..12 {
                controller.replace_range(at..at, "x");
                let text = controller.snapshot();
                let started = Instant::now();
                let _ = hl.ranges(&text, at..(at + 4000).min(text.len()));
                times.push(started.elapsed());
            }
            times.sort();
            println!("{lines} lines, {} KB, key in {name}: median {:?}, worst {:?}", html.len() / 1024, times[6], times[11]);
        }
    }
}
