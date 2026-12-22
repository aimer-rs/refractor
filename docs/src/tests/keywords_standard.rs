use super::*;

/// A card of `source` as the standard library writes it, for the word `word`.
fn card(source: &str, word: &str) -> String {
    let source = format!(
        "#[doc(keyword = \"{word}\")]\n{}\nmod keyword {{}}\n",
        source
            .lines()
            .map(|line| format!("/// {line}").trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    );
    StdDocs::parse(&source)
        .get(word)
        .unwrap_or_else(|| panic!("a card for {word}"))
        .to_owned()
}

fn body(card: &str) -> &str {
    card.split_once("\n```\n\n")
        .expect("the word, then the words")
        .1
}

#[test]
fn each_keyword_the_source_documents_has_a_card_that_begins_with_the_word() {
    let source = "// the header\n\n#[doc(keyword = \"fn\")]\n//\n/// A function.\n///\n/// More of it.\nmod fn_keyword {}\n\n#[doc(keyword = \"if\")]\n/// A condition.\nmod if_keyword {}\n\n// these two lines with `#[doc(keyword = \"Self\")]` are not one\n#[doc(keyword = \"bare\")]\nmod no_docs {}\n";
    let docs = StdDocs::parse(source);
    assert_eq!(
        docs.get("fn"),
        Some("```rust\nKeyword fn\n```\n\nA function.\n\nMore of it.")
    );
    assert_eq!(
        docs.get("if"),
        Some("```rust\nKeyword if\n```\n\nA condition.")
    );
    assert_eq!(
        docs.get("bare"),
        None,
        "a keyword that has no words has no card"
    );
    assert_eq!(docs.get("Self"), None, "a word in a comment is no keyword");
    assert_eq!(docs.len(), 2);
    assert!(StdDocs::parse("").is_empty());
    assert!(StdDocs::parse("fn main() {}\n").is_empty());
}

#[test]
fn the_lines_of_an_example_that_rustdoc_hides_are_not_shown_and_an_escaped_one_is() {
    let card = card(
        "Text.\n\n```\n# #[allow(unused)]\nuse std::fmt;\n#\n# fn hidden() {}\n    # let indented = 1;\n#[derive(Debug)]\nstruct S;\n#![allow(dead_code)]\n## not hidden\n```\n\n# A heading\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "Text.\n\n```rust\nuse std::fmt;\n#[derive(Debug)]\nstruct S;\n#![allow(dead_code)]\n# not hidden\n```\n\n# A heading"
    );
}

#[test]
fn every_block_of_code_that_is_rust_is_called_so_and_another_language_keeps_its_name() {
    let card = card(
        "```\na\n```\n```rust,compile_fail,E0382\nb\n```\n```ignore-wasm\nc\n```\n```no_run\nd\n```\n```compile_fail,edition2018\ne\n```\n```rust,edition2015\nf\n```\n```text\ng\n```\n",
        "x",
    );
    let fences: Vec<&str> = body(&card)
        .lines()
        .filter(|line| line.starts_with("```") && line.len() > 3)
        .collect();
    assert_eq!(
        fences,
        ["```rust"; 6]
            .iter()
            .chain(["```text"].iter())
            .copied()
            .collect::<Vec<_>>()
    );
    assert_eq!(
        body(&card).matches("```").count(),
        14,
        "each block is opened and closed"
    );
}

#[test]
fn a_link_is_one_the_card_can_follow_or_is_the_words_it_is_made_of() {
    let card = card(
        "See [`impl`] and [`use`][`crate`] and [`cast`][const-cast] and [the same][mut-cast].\nAlso the [Reference][r] and [a book][book] and [no definition] and [`Plain`].\nA slice `&[u8]` and `v[0]` and [text](https://example.com/x) stay.\n\n[`impl`]: keyword.impl.html\n[`crate`]: keyword.crate.html\n[`use`]: keyword.use.html\n[const-cast]: pointer::cast\n[mut-cast]: primitive.pointer.html#method.cast-1\n[r]: ../reference/paths.html#qualified-paths\n[book]: https://doc.rust-lang.org/book/\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "See `impl` and `use` and `cast` and the same.\nAlso the [Reference](https://doc.rust-lang.org/reference/paths.html#qualified-paths) and [a book](https://doc.rust-lang.org/book/) and [no definition] and `Plain`.\nA slice `&[u8]` and `v[0]` and [text](https://example.com/x) stay."
    );
}

#[test]
fn a_link_whose_words_run_over_a_line_is_still_one() {
    let card = card(
        "For [higher-ranked trait\nbounds] see [`Fn`].\n\n[higher-ranked trait bounds]: ../reference/x.html\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "For [higher-ranked trait\nbounds](https://doc.rust-lang.org/reference/x.html) see `Fn`."
    );
}

#[test]
fn a_footnote_is_a_note_after_the_text_that_pointed_to_it() {
    let card = card(
        "Qualified[^a] and *compatible*[^1].\n\n[^a]: Never use it\nwith `Into`.\n\n[^1]: Formerly *object safe*.\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "Qualified and *compatible*.\n\n*Note:* Never use it\nwith `Into`.\n\n*Note:* Formerly *object safe*."
    );
}

#[test]
fn text_in_wide_characters_and_with_stray_brackets_is_kept_as_it_is() {
    let card = card(
        "Caf\u{e9} [ unclosed and \u{4e16}\u{754c} ] and [x and `a [b` and ```[c```.\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "Caf\u{e9} [ unclosed and \u{4e16}\u{754c} ] and [x and `a [b` and ```[c```."
    );
}

#[test]
fn the_place_of_a_link_may_be_on_the_line_after_its_name() {
    let card = card(
        "See [Reference on \"break and loop values\"] and [other].\n\n[Reference on \"break and loop values\"]:\n../reference/expressions/loop-expr.html#values\n[other]: https://example.com/\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "See [Reference on \"break and loop values\"](https://doc.rust-lang.org/reference/expressions/loop-expr.html#values) and [other](https://example.com/)."
    );
}

#[test]
fn the_place_of_a_link_may_follow_the_colon_with_no_space() {
    let card = card(
        "See the [reference] and [b].\n\n[reference]:../reference/visibility.html?highlight=pub#visibility\n[b]:   https://example.com/b\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "See the [reference](https://doc.rust-lang.org/reference/visibility.html?highlight=pub#visibility) and [b](https://example.com/b)."
    );
}

#[test]
fn a_link_with_its_place_beside_it_follows_the_same_rule_as_one_that_was_told_it_elsewhere() {
    let card = card(
        "The [`Cow`](../std/borrow/enum.Cow.html) and [t](https://example.com/x) and [`x`](keyword.x.html) and [y](struct.Y.html) and [z](#frag).\n",
        "x",
    );
    assert_eq!(
        body(&card),
        "The [`Cow`](https://doc.rust-lang.org/std/borrow/enum.Cow.html) and [t](https://example.com/x) and `x` and y and [z](#frag)."
    );
}
