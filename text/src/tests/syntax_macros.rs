use super::*;
use crate::syntax::{SyntaxHighlighter, SyntaxPalette};

/// The site at the `|` of `marked`, and the text without it.
fn site(marked: &str) -> (String, Option<MacroSite>) {
    let at = marked.find('|').expect("a place");
    let text = marked.replacen('|', "", 1);
    let found = SyntaxHighlighter::rust(SyntaxPalette::dark())
        .macro_at(&TextSnapshot::from_text(&text), at);
    (text, found)
}

/// The kind, name, head, replaced bytes and what is at each place asked about, as text.
fn found(marked: &str) -> (MacroKind, String, String, String, Vec<String>) {
    let (text, site) = site(marked);
    let site = site.unwrap_or_else(|| panic!("a macro in {marked:?}"));
    let asks = site
        .asks
        .iter()
        .map(|&at| {
            text[at..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect()
        })
        .collect();
    (
        site.kind,
        site.name,
        text[site.head].to_owned(),
        text[site.replaces].to_owned(),
        asks,
    )
}

/// As [`call`] for one that stands among items, whose `;` goes with it.
fn item(name: &str, head: &str, ask: &str) -> (MacroKind, String, String, String, Vec<String>) {
    let (kind, name, head, replaces, asks) = call(name, head, ask);
    (kind, name, head, format!("{replaces};"), asks)
}

fn call(name: &str, head: &str, ask: &str) -> (MacroKind, String, String, String, Vec<String>) {
    (
        MacroKind::Call,
        name.to_owned(),
        head.to_owned(),
        head.to_owned(),
        vec![ask.to_owned()],
    )
}

#[test]
fn a_call_is_found_from_anywhere_in_it_and_asked_about_at_its_name() {
    let vec = call("vec!", "vec![\"é\", 2]", "vec");
    assert_eq!(found("fn f() { let a = |vec![\"é\", 2]; }"), vec);
    assert_eq!(found("fn f() { let a = vec![\"é\", |2]; }"), vec);
    assert_eq!(found("fn f() { let a = vec![\"é\", 2|]; }"), vec);
    assert_eq!(
        found("std::print|ln!(\"x\");"),
        item("std::println!", "std::println!(\"x\")", "println")
    );
    assert_eq!(
        found("make!(|one);\r\n"),
        item("make!", "make!(one)", "make")
    );
    assert_eq!(
        found("fn f() { vec![format!(\"|\")]; }"),
        call("vec!", "vec![format!(\"\")]", "vec"),
        "what is in the arguments of a macro is not parsed"
    );
}

#[test]
fn what_is_no_use_of_a_macro_has_none() {
    for marked in [
        "fn f() { |let a = 1; }",
        "fn f() { vec![1]|; }",
        "macro_rules! ma|ke { () => {}; }",
        "// vec![|1]",
        "const A: &str = \"vec![|1]\";",
        "#![al|low(dead_code)]",
        "#[cfg_at|tr(unix, a::b)]\nfn f() {}",
        "#[c|fg(test)]\nmod tests {}",
        "#[alone|]",
        "|",
    ] {
        assert_eq!(site(marked).1, None, "{marked:?}");
    }
}

#[test]
fn an_attribute_stands_with_the_item_it_is_on() {
    let text =
        "#[tokio::ma|in]\r\n#[allow(unused)]\r\n/// Doc é.\r\nasync fn main() {\r\n}\r\nfn b() {}";
    let (kind, name, head, replaces, asks) = found(text);
    assert_eq!(
        (kind, name.as_str(), head.as_str()),
        (MacroKind::Attribute, "tokio::main", "#[tokio::main]")
    );
    assert_eq!(
        replaces,
        "#[tokio::main]\r\n#[allow(unused)]\r\n/// Doc é.\r\nasync fn main() {\r\n}"
    );
    assert_eq!(asks, ["main"]);
    assert_eq!(found("struct A;\n|#[twice] fn f() {}\n").1, "twice");
    assert_eq!(
        site("#[twice] fn |f() {}\n").1,
        None,
        "the item is not the attribute"
    );
}

#[test]
fn a_derive_asks_about_each_of_its_traits_and_stands_alone() {
    let (kind, name, head, replaces, asks) =
        found("#[derive(\n    De|bug,\n    serde::Serialize,\n    Hello\n)]\nstruct A;");
    assert_eq!(
        (kind, name.as_str()),
        (MacroKind::Derive, "derive(Debug, serde::Serialize, Hello)")
    );
    assert_eq!(head, replaces);
    assert_eq!(
        head,
        "#[derive(\n    Debug,\n    serde::Serialize,\n    Hello\n)]"
    );
    assert_eq!(asks, ["Debug", "Serialize", "Hello"]);
    assert_eq!(site("#[derive(|)]\nstruct A;").1, None, "of nothing");
}

#[test]
fn a_call_that_stands_for_items_takes_its_semicolon_with_it() {
    let replaces = |marked: &str| found(marked).3;
    assert_eq!(replaces("|make!(one);\n"), "make!(one);");
    assert_eq!(
        replaces("mod m {\n    |é::make!(one) ;\n}"),
        "é::make!(one) ;"
    );
    assert_eq!(replaces("struct S;\nimpl S { |make!(); }"), "make!();");
    assert_eq!(
        replaces("|make! {}\nfn f() {}"),
        "make! {}",
        "braces need none"
    );
    assert_eq!(
        replaces("fn f() { |make!(); }"),
        "make!()",
        "a statement keeps it"
    );
    assert_eq!(
        found("|make!(one);").2,
        "make!(one)",
        "and the use is the same"
    );
}
