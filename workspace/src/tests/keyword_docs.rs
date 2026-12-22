use super::*;
use refractor_base::scratch::Scratch;

const DOCS: &str = "#[doc(keyword = \"fn\")]\n/// A function.\nmod fn_keyword {}\n";
const LIBRARY: &str = "lib/rustlib/src/rust/library";

#[test]
fn the_sources_of_the_toolchain_are_found_where_the_library_keeps_its_keyword_docs() {
    let core = Scratch::new("keyword-docs-core");
    core.file(&format!("{LIBRARY}/core/src/keyword_docs.rs"), DOCS);
    let docs = std_docs_in(&core.0).expect("the keyword docs are in core");
    assert_eq!(
        docs.get("fn"),
        Some("```rust\nKeyword fn\n```\n\nA function.")
    );

    // Where the toolchain is older, they are in std.
    let std = Scratch::new("keyword-docs-std");
    std.file(&format!("{LIBRARY}/std/src/keyword_docs.rs"), DOCS);
    assert!(std_docs_in(&std.0).is_some());

    // In both, it is the one of core that is read.
    let both = Scratch::new("keyword-docs-both");
    both.file(&format!("{LIBRARY}/core/src/keyword_docs.rs"), DOCS);
    both.file(
        &format!("{LIBRARY}/std/src/keyword_docs.rs"),
        "#[doc(keyword = \"fn\")]\n/// Old.\nmod a {}\n",
    );
    assert_eq!(
        std_docs_in(&both.0).unwrap().get("fn"),
        Some("```rust\nKeyword fn\n```\n\nA function.")
    );
}

#[test]
fn a_toolchain_without_its_sources_or_with_a_file_that_says_nothing_has_no_docs_to_take() {
    let none = Scratch::new("keyword-docs-none");
    assert!(std_docs_in(&none.0).is_none(), "no sources");
    assert!(
        std_docs_in(&none.0.join("missing")).is_none(),
        "no such folder"
    );

    let empty = Scratch::new("keyword-docs-empty");
    empty.file(&format!("{LIBRARY}/core/src/keyword_docs.rs"), "");
    assert!(
        std_docs_in(&empty.0).is_none(),
        "an empty file: what is written here is kept"
    );

    let other = Scratch::new("keyword-docs-other");
    other.file(
        &format!("{LIBRARY}/core/src/keyword_docs.rs"),
        "fn main() {}\n",
    );
    assert!(
        std_docs_in(&other.0).is_none(),
        "a file that is not the docs of keywords"
    );

    // Not text at all: nothing is taken and nothing fails.
    let binary = Scratch::new("keyword-docs-binary");
    let path = binary
        .0
        .join(format!("{LIBRARY}/core/src/keyword_docs.rs"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).unwrap();
    assert!(std_docs_in(&binary.0).is_none());
}

/// The sources of the toolchain that is on this machine, where it has them: every keyword that Refractor knows has its card, and each
/// card is Markdown that stands alone, with nothing of rustdoc left in it. A machine that has not the `rust-src` component is not one
/// that this can be said of, and the test says so and passes.
#[test]
fn the_real_standard_library_has_a_clean_card_for_every_keyword() {
    let Some(sysroot) = refractor_lsp::cfg_target::sysroot(Path::new(".")) else {
        eprintln!("no rustc: the real sources are not checked");
        return;
    };
    let Some(docs) = std_docs_in(&sysroot) else {
        eprintln!("no rust-src component: the real sources are not checked");
        return;
    };
    for word in refractor_docs::keywords::WORDS {
        let card = docs
            .get(word)
            .unwrap_or_else(|| panic!("the library documents `{word}`"));
        assert!(
            card.starts_with(&format!("```rust\nKeyword {word}\n```\n\n")),
            "{word}"
        );
        let mut open = false;
        for line in card.lines() {
            if line.trim_start().starts_with("```") {
                open = !open;
                let language = line.trim_start().trim_start_matches('`');
                assert!(
                    ["rust", "text", "c", ""].contains(&language),
                    "`{word}`: a block of {language:?} that rustdoc would run"
                );
                continue;
            }
            if open {
                assert!(
                    !line.trim_start().starts_with("# "),
                    "`{word}`: a hidden line of an example is shown: {line:?}"
                );
            } else {
                assert!(
                    !line.contains("[^"),
                    "`{word}`: a note mark is left: {line:?}"
                );
                // A link a card can follow is to the web; a page of the library, `keyword.use.html`, is nowhere that a card goes.
                let mut rest = line;
                let mut outside = String::new();
                while let Some(at) = rest.find("](") {
                    outside.push_str(&rest[..at]);
                    let target = &rest[at + 2..];
                    let end = target
                        .find(')')
                        .unwrap_or_else(|| panic!("`{word}`: a link that is not closed: {line:?}"));
                    assert!(
                        target.starts_with("https://"),
                        "`{word}`: a link that is not to the web: {line:?}"
                    );
                    rest = &target[end + 1..];
                }
                outside.push_str(rest);
                assert!(
                    !outside.contains(".html"),
                    "`{word}`: a page of the library is left: {line:?}"
                );
                assert!(
                    !(line.starts_with('[') && line.contains("]: ")),
                    "`{word}`: the place of a link is left: {line:?}"
                );
                assert!(
                    !line.contains("]["),
                    "`{word}`: a link by name is left: {line:?}"
                );
            }
        }
        assert!(!open, "`{word}`: a block of code is left open");
        assert!(
            card.lines().count() > 6,
            "`{word}` has more than a line or two: {card}"
        );
    }
}
