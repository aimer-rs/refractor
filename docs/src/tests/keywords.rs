use super::*;

#[test]
fn every_keyword_has_a_card_that_names_it_says_what_it_does_and_shows_it_used() {
    for word in WORDS {
        let card = builtin(word).unwrap_or_else(|| panic!("`{word}` has a card"));
        let head = format!("```rust\nKeyword {word}\n```\n\n");
        let rest = card
            .strip_prefix(&head)
            .unwrap_or_else(|| panic!("the card of `{word}` begins with what it is, `Keyword` and the word, in a block of code: {card:?}"));
        let (said, example) = rest
            .split_once("\n\n```rust\n")
            .unwrap_or_else(|| panic!("the card of `{word}` has an example after what it says"));
        assert!(
            said.split_whitespace().count() >= 8,
            "`{word}` says what it does, in words: {said:?}"
        );
        assert!(
            !said.contains("```"),
            "`{word}`: what is said is no block of code"
        );
        let example = example
            .strip_suffix("\n```")
            .unwrap_or_else(|| {
                panic!("the example of `{word}` ends the card with its block closed")
            });
        assert!(
            example
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|part| part == word),
            "the example of `{word}` uses it: {example:?}"
        );
        assert!(
            !example.contains("```"),
            "`{word}`: one example, in one block"
        );
    }
}

#[test]
fn what_is_not_a_keyword_has_no_card() {
    for word in [
        "", "constant", "Self", "true", "false", "_", "r#type", "CONST", " const", "const ",
        "yield", "try", "fn main",
    ] {
        assert!(docs(word).is_none(), "{word:?}");
        assert!(!is_keyword(word), "{word:?}");
    }
}

#[test]
fn the_words_are_each_once_and_all_are_keywords() {
    let mut seen = std::collections::HashSet::new();
    for word in WORDS {
        assert!(seen.insert(word), "`{word}` is in the list twice");
        assert!(is_keyword(word));
        assert!(
            word.bytes()
                .all(|byte| byte.is_ascii_lowercase()),
            "`{word}` is written in lower case"
        );
    }
}

/// A `keyword_docs.rs` that has `fn` and `true`, and not `if`.
fn library() -> &'static StdDocs {
    let source = "#[doc(keyword = \"fn\")]\n/// From the library.\nmod a {}\n#[doc(keyword = \"true\")]\n/// Not a keyword of the list.\nmod b {}\n";
    Box::leak(Box::new(StdDocs::parse(source)))
}

#[test]
fn the_words_of_the_library_are_the_card_and_what_is_written_here_is_what_there_is_without_them() {
    let library = library();
    assert_eq!(
        docs_with(Some(library), "fn"),
        Some("```rust\nKeyword fn\n```\n\nFrom the library.")
    );
    assert_eq!(
        docs_with(Some(library), "if"),
        builtin("if"),
        "the library has none for it"
    );
    assert_eq!(
        docs_with(None, "fn"),
        builtin("fn"),
        "no sources of the library"
    );
    assert!(docs_with(None, "fn").is_some());
}

#[test]
fn a_word_that_is_not_in_the_list_has_no_card_whatever_the_library_says_of_it() {
    assert_eq!(docs_with(Some(library()), "true"), None);
    assert_eq!(docs_with(Some(library()), ""), None);
    assert_eq!(docs_with(None, "true"), None);
}
