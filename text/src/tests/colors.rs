use super::*;

/// The colors of `text` as they are written, with what they are.
fn found(language: Language, text: &str) -> Vec<(&str, Color)> {
    WrittenColor::all_in(language, text)
        .into_iter()
        .map(|color| (&text[color.at..color.range.end], color.color))
        .collect()
}

/// The text of the only color of `text` when it is made `color`.
fn made(language: Language, text: &str, color: Color) -> String {
    let all = WrittenColor::all_in(language, text);
    let [one] = all.as_slice() else {
        panic!("one color in {text:?}, not {all:?}");
    };
    let mut text = text.to_owned();
    text.replace_range(one.range.clone(), &one.rewritten(color));
    // What is written is read again as what it was made.
    assert_eq!(WrittenColor::all_in(language, &text)[0].color, color, "{text}");
    text
}

const PINK: Color = Color::Rgb(0xFC, 0x03, 0xB1);
const HALF: Color = Color::Rgba(0xFC, 0x03, 0xB1, 0x80);

#[test]
fn the_values_of_a_sheet_have_colors_and_its_selectors_and_comments_do_not() {
    let sheet = "/* é #fff */\n#fed, a:hover #abc { color: #f00; border: 1px solid Blue }\n.red::before { content: \"#123\"; background: url(#456) rgb(1, 2, 3); }\n@media (min-width: 5px) { b { --x: hsl(0 100% 50% / 50%) } }";
    assert_eq!(
        found(Language::Css, sheet),
        [
            ("#f00", Color::RED),
            ("Blue", Color::BLUE),
            ("rgb(1, 2, 3)", Color::Rgb(1, 2, 3)),
            ("hsl(0 100% 50% / 50%)", Color::Rgba(255, 0, 0, 128)),
        ]
    );
    assert_eq!(found(Language::Css, "a { font-family: Arial Black, Tan; color: var(--red) }"), []);
    assert_eq!(found(Language::Css, "a { background: linear-gradient(red, #00f"), [("red", Color::RED), ("#00f", Color::BLUE)]);
}

#[test]
fn a_sheet_of_scss_has_nested_rules_variables_and_comments_of_a_line() {
    let sheet = "$pink: #ff0000; // not #111\n.a { &:hover .b { color: $red; } border-color: rgba($pink, 0.5) lime; #{$x}: blue }";
    assert_eq!(found(Language::Scss, sheet), [("#ff0000", Color::RED), ("lime", Color::GREEN), ("blue", Color::BLUE)]);
}

#[test]
fn a_page_has_them_in_its_styles_and_in_the_attributes_that_take_one() {
    let page = "<!-- <p style='color: red'> --><style>a { color: #f00 }</style>\n<p id=\"#abc\" class='red' style=\"color: blue; top: 0\">é #fff red</p>\n<svg><path fill = '#0f0' stroke=red d=\"\"/></svg><script>let a = '<i color=red>';</script><font color=\"currentColor\">";
    assert_eq!(
        found(Language::Html, page),
        [("#f00", Color::RED), ("blue", Color::BLUE), ("#0f0", Color::GREEN), ("red", Color::RED)]
    );
}

#[test]
fn code_has_them_where_the_color_of_aimer_is_made_of_numbers() {
    let code = r##"use aimer::Color;
// Color::Rgb(1, 1, 1)
/* /* */ Color::RED */
const A: Color = Color::Rgb(255, 0, 0,);
fn f<'a>(x: &'a str) -> aimer_color::color::Color { let c = '"'; g("Color::RED", r#"" Color::RED"#, 'é'); aimer_color::color::Color::Rgba(0x00, 0xFF, 0, 128) }
let a = [Color::Hex(0x0000FF), Color::HexA(0xFF000080), Color::Hsl(120.0, 1.0, 0.5), Color::Gray8(9), Color::Grayscale(7, 1), Color::Transparent];
let b = (Color::Rgb(r, 0, 0), Color::Rgb(256, 0, 0), Color::Rgb(1, 2), Color::from(x), Colors::Red, MyColor::RED, Color::Hsl(1, 2, 3), Color::Basic(Colors::Red));
"##;
    assert_eq!(
        found(Language::Rust, code),
        [
            ("Color::Rgb(255, 0, 0,)", Color::RED),
            ("aimer_color::color::Color::Rgba(0x00, 0xFF, 0, 128)", Color::Rgba(0, 255, 0, 128)),
            ("Color::Hex(0x0000FF)", Color::BLUE),
            ("Color::HexA(0xFF000080)", Color::Rgba(255, 0, 0, 128)),
            ("Color::Hsl(120.0, 1.0, 0.5)", Color::GREEN),
            ("Color::Gray8(9)", Color::Gray8(9)),
            ("Color::Grayscale(7, 1)", Color::Grayscale(7, 1)),
            ("Color::Transparent", Color::Transparent),
        ]
    );
}

#[test]
fn the_color_of_another_crate_is_not_aimers() {
    assert_eq!(found(Language::Rust, "use ratatui::style::{Color, Style};\nlet a = Color::Rgb(1, 2, 3);"), []);
    assert_eq!(found(Language::Rust, "let a = ratatui::style::Color::Rgb(1, 2, 3);"), []);
    assert_eq!(found(Language::Rust, "use super::*;\nuse std::rc::Rc;\nlet a = crate::Color::Rgb(1, 2, 3);").len(), 1);
}

#[test]
fn a_color_of_css_is_written_again_as_it_was() {
    let css = |text: &str, color| {
        let made = made(Language::Css, &format!("a {{ color: {text}; }}"), color);
        made["a { color: ".len()..made.len() - "; }".len()].to_owned()
    };
    assert_eq!(css("#abcdef", PINK), "#fc03b1");
    assert_eq!(css("#ABCDEF", HALF), "#FC03B180");
    assert_eq!(css("#abc", Color::Rgb(0x11, 0x22, 0xFF)), "#12f");
    assert_eq!(css("#ABC", PINK), "#FC03B1");
    assert_eq!(css("tomato", PINK), "#fc03b1");
    assert_eq!(css("rgb(0, 0, 0)", HALF), "rgba(252, 3, 177, 0.5)");
    assert_eq!(css("rgb(0 0 0 / 10%)", HALF), "rgb(252 3 177 / 0.5)");
    assert_eq!(css("rgb(0 0 0 / 10%)", PINK), "rgb(252 3 177)");
    assert_eq!(css("hsl(0 0% 0%)", Color::RED), "hsl(0 100% 50%)");
    assert_eq!(css("hsl(0, 0%, 0%)", Color::RED), "hsl(0, 100%, 50%)");
}

#[test]
fn a_color_of_rust_is_written_again_with_the_function_it_had() {
    let rust = |text: &str, color| made(Language::Rust, text, color);
    assert_eq!(rust("x::f(Color::Rgb(0, 0, 0))", PINK), "x::f(Color::Rgb(252, 3, 177))");
    assert_eq!(rust("Color::Rgb(0, 0, 0)", HALF), "Color::Rgba(252, 3, 177, 128)");
    assert_eq!(rust("Color::Rgba(0x0, 0x0, 0x0, 0x0)", PINK), "Color::Rgba(0xFC, 0x03, 0xB1, 0xFF)");
    assert_eq!(rust("Color::Hex(0xabcdef)", PINK), "Color::Hex(0xfc03b1)");
    assert_eq!(rust("Color::Hex(0xFFABCDEF)", PINK), "Color::Hex(0xFFFC03B1)");
    assert_eq!(rust("Color::Hex(0xABCDEF)", HALF), "Color::HexA(0xFC03B180)");
    assert_eq!(rust("Color::Hsl(0.0, 0.0, 0.0)", Color::RED), "Color::Hsl(0.0, 1.0, 0.5)");
    assert_eq!(rust("Color::Gray8(1)", Color::Gray8(9)), "Color::Gray8(9)");
    assert_eq!(rust("Color::Gray8(1)", PINK), "Color::Rgb(252, 3, 177)");
    assert_eq!(rust("aimer::Color::RED", PINK), "aimer::Color::Rgb(252, 3, 177)");
}

#[test]
fn every_function_of_rust_can_say_every_color() {
    for text in ["Color::Rgb(0, 0, 0)", "Color::Hex(0)", "Color::HexA(0)", "Color::Hsl(0.0, 0.0, 0.0)", "Color::Hsla(0.0, 0.0, 0.0, 1.0)", "Color::Grayscale(1, 1)"] {
        for step in 0..400_u32 {
            // A step that is prime to what a color can be goes all over them.
            let _ = made(Language::Rust, text, Color::from_primitive(step.wrapping_mul(2_654_435_761)));
        }
    }
}

#[test]
fn a_text_that_ends_anywhere_is_read_to_its_end() {
    let texts = [
        (Language::Css, "a { color: rgb(1, 2, 3); b: \"é\\\" #{x} /* é */ url(a) $é \\é"),
        (Language::Html, "<p é='é' style=\"color: red\"><!-- é --><style>a{b:#fff}</style><script>é</script><é"),
        (Language::Rust, "use a::é; 'é' '\\'' r#\"é\"# /* é */ Color::Rgb(1, 2, 3) b\"é\" é::Color::RED // é"),
    ];
    for (language, text) in texts {
        for end in (0..=text.len()).filter(|&end| text.is_char_boundary(end)) {
            for start in (0..=end).filter(|&start| text.is_char_boundary(start)) {
                let part = &text[start..end];
                for color in WrittenColor::all_in(language, part) {
                    assert!(part.get(color.range).is_some());
                }
            }
        }
    }
    for language in [Language::Css, Language::Html, Language::Rust, Language::Toml] {
        assert_eq!(WrittenColor::all_in(language, ""), []);
    }
}

#[test]
fn a_color_says_the_notation_it_is_written_in() {
    let of = |language, text: &str| WrittenColor::all_in(language, text)[0].notation();
    assert_eq!(of(Language::Css, "a { color: hsl(0 100% 50%) }"), ColorNotation::Hsl);
    assert_eq!(of(Language::Css, "a { color: red }"), ColorNotation::Hex);
    assert_eq!(of(Language::Rust, "Color::Rgb(1, 2, 3)"), ColorNotation::Rgb);
    assert_eq!(of(Language::Rust, "Color::HexA(0x01020304)"), ColorNotation::Hex);
}
