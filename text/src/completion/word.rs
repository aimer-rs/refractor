//! The word being typed at the caret: where it starts and what it is, read from the few bytes before the
//! caret so that it costs the same on a file of any size.

use super::include::IncludeString;
use aimer::input::input::TextSnapshot;

/// How far back from the caret the word is looked for. A longer run of word characters is not one that is
/// completed, and reading further would make a keystroke cost the length of the line.
const LOOKBACK: usize = 32;

/// The word before the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// The byte where the word starts, which is where the caret is when there is none.
    pub start: usize,
    /// The letters, digits and underscores before the caret, none if the caret is not after one.
    pub text: String,
    /// Whether what comes before the word is a `.` or a `::`, after which there is something to complete
    /// before a letter is typed.
    pub triggered: bool,
    /// Whether it is a version in a string, such as `1.0.` in `"^1.0.`, which is one word with its dots.
    pub version: bool,
    /// Whether it is the name of a file or folder in the string of an include macro, which is one word with all that
    /// a name has.
    pub path: bool,
}

impl Word {
    /// Whether this is a place to offer completions: a word that is begun and is no number but a version, or the place
    /// after a `.` or a `::`, and anywhere in the path of an include macro.
    pub fn is_completable(&self) -> bool {
        if self.path {
            return true;
        }
        if self.text.is_empty() {
            return self.triggered;
        }
        self.version
            || !self
                .text
                .starts_with(|c: char| c.is_ascii_digit())
    }
}

/// What a word is, and what a comment is, in a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordRules {
    /// Whether a `-` is part of a word, as in the keys of a manifest.
    pub hyphen: bool,
    /// What begins a comment, in which nothing is completed.
    pub comment: &'static str,
    /// What ends the comment, or nothing for one that ends with its line.
    pub comment_end: &'static str,
    /// The marks after which there is something to complete before a letter is typed, besides `.` and `::`.
    pub triggers: &'static [char],
    /// Whether a `:` and the blanks after it are such a mark too, as before the value of a property.
    pub after_colon: bool,
    /// Whether a version in a string is a word.
    pub versions: bool,
    /// Whether the path in the string of an include macro is completed.
    pub includes: bool,
}

impl WordRules {
    pub const RUST: Self = Self {
        hyphen: false,
        comment: "//",
        comment_end: "",
        triggers: &[],
        after_colon: false,
        versions: false,
        includes: true,
    };
    pub const TOML: Self = Self {
        hyphen: true,
        comment: "#",
        comment_end: "",
        // The start of a string, and a `/` in one, such as in a path.
        triggers: &['"', '/'],
        after_colon: false,
        versions: true,
        includes: false,
    };
    /// HTML, and the CSS and JavaScript in it: a tag, the end of one, an attribute's value, and what CSS has.
    pub const HTML: Self = Self {
        hyphen: true,
        comment: "<!--",
        comment_end: "-->",
        triggers: &['<', '/', '"', '\'', '=', '@', '#'],
        after_colon: true,
        versions: false,
        includes: false,
    };
    /// CSS and what is made of it: an at-rule, a pseudo-class, a color or a selector by name, and a value.
    pub const CSS: Self = Self {
        hyphen: true,
        comment: "/*",
        comment_end: "*/",
        triggers: &['@', '#', '!'],
        after_colon: true,
        versions: false,
        includes: false,
    };

    /// Whether `head`, the line before the word, ends in a comment.
    fn ends_in_comment(&self, head: &str) -> bool {
        head.rfind(self.comment).is_some_and(|at| {
            self.comment_end.is_empty()
                || !head[at + self.comment.len()..].contains(self.comment_end)
        })
    }
}

/// The word before `caret` as Rust has it: see [`word_before_with`].
pub fn word_before(text: &TextSnapshot, caret: usize) -> Option<Word> {
    word_before_with(text, caret, WordRules::RUST)
}

/// The word before `caret`, a byte offset into `text`. None where nothing is completed: in a comment.
///
/// Only the part of the line the lookback reached is known; a comment that began before it is not seen,
/// which at worst offers completions in a long comment.
pub fn word_before_with(text: &TextSnapshot, caret: usize, rules: WordRules) -> Option<Word> {
    let caret = caret.min(text.len());
    if rules.includes
        && let Some(include) = IncludeString::at(text, caret)
    {
        return Some(Word {
            start: include.start,
            text: text.slice(include.start..caret).into_owned(),
            triggered: true,
            version: false,
            path: true,
        });
    }
    let line = text.line_range(text.byte_to_line(caret));
    let mut from = caret.saturating_sub(LOOKBACK).max(line.start);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let before = text.slice(from..caret);
    let version = rules
        .versions
        .then(|| version_start(&before))
        .flatten();
    let at = version.unwrap_or_else(|| word_start(&before, rules));
    let (head, word) = before.split_at(at);
    if rules.ends_in_comment(head) {
        return None;
    }
    let triggered = head.ends_with("::")
        || (head.ends_with('.') && !head.ends_with(".."))
        || head.ends_with(rules.triggers)
        || rules.after_colon && head.trim_end_matches(' ').ends_with(':');
    Some(Word {
        start: from + at,
        text: word.to_owned(),
        triggered,
        version: version.is_some(),
        path: false,
    })
}

/// Where the version at the end of `before` starts: digits, then dots and what a version has after them, in a string that
/// has nothing before it but what compares versions and other versions.
fn version_start(before: &str) -> Option<usize> {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
    let at = before.trim_end_matches(part).len();
    let version = &before[at..];
    let after_major = version.trim_start_matches(|c: char| c.is_ascii_digit());
    let is_version = after_major.len() < version.len()
        && (after_major.is_empty() || after_major.starts_with('.'));
    // A quote is found by going back over what a requirement of several versions has, and nothing else.
    let in_string = before[..at]
        .trim_end_matches(|c: char| c.is_ascii_digit() || " .,^~=<>*-+".contains(c))
        .ends_with('"');
    (is_version && in_string).then_some(at)
}

/// Where the word at the end of `before` starts: the run of letters, digits and underscores.
fn word_start(before: &str, rules: WordRules) -> usize {
    before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_' || (rules.hyphen && *c == '-'))
        .last()
        .map_or(before.len(), |(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> Option<Word> {
        word_before(&TextSnapshot::from_text(text), text.len())
    }

    fn word(text: &str) -> (usize, String, bool) {
        let found = at_end(text).expect("not in a comment");
        (found.start, found.text, found.triggered)
    }

    #[test]
    fn the_word_is_the_run_of_letters_digits_and_underscores_before_the_caret() {
        assert_eq!(word("    pu"), (4, "pu".into(), false));
        assert_eq!(
            word("let x = snake_case_9"),
            (8, "snake_case_9".into(), false)
        );
        assert_eq!(
            word("let x = "),
            (8, String::new(), false),
            "after a space there is no word"
        );
        assert_eq!(word(""), (0, String::new(), false), "the empty text");
    }

    fn in_language(text: &str, rules: WordRules) -> Option<(String, bool)> {
        word_before_with(&TextSnapshot::from_text(text), text.len(), rules)
            .map(|word| (word.text, word.triggered))
    }

    #[test]
    fn a_word_of_html_has_hyphens_and_is_offered_after_what_begins_a_tag_or_a_value() {
        let word = |text| in_language(text, WordRules::HTML);
        let is = |text: &str, triggered| Some((text.to_owned(), triggered));
        assert_eq!(word("<my-el"), is("my-el", true));
        assert_eq!(word("<"), is("", true));
        assert_eq!(word("</"), is("", true));
        assert_eq!(word("<a aria-la"), is("aria-la", false));
        assert_eq!(word("<a class=\""), is("", true));
        assert_eq!(word("<b>"), is("", false), "after a tag there is prose");
        assert_eq!(word("<a href=\"http://a.b\" cla"), is("cla", false), "an address is no comment");
        assert_eq!(word("<!-- di"), None);
        assert_eq!(word("<!-- x --> <di"), is("di", true), "the comment is over");
        assert_eq!(word("h\u{e9}<di"), is("di", true));
    }

    #[test]
    fn a_word_of_css_is_offered_after_a_colon_with_or_without_a_blank() {
        let word = |text| in_language(text, WordRules::CSS);
        let is = |text: &str, triggered| Some((text.to_owned(), triggered));
        assert_eq!(word("  align-con"), is("align-con", false));
        assert_eq!(word("a { color:"), is("", true));
        assert_eq!(word("a { color: "), is("", true));
        assert_eq!(word("@"), is("", true));
        assert_eq!(word("p::"), is("", true));
        assert_eq!(word("a { "), is("", false));
        assert_eq!(word("/* co"), None);
        assert_eq!(word("/* x */ co"), is("co", false));
        assert_eq!(word("url(http://a) co"), is("co", false));
    }

    #[test]
    fn the_word_ends_at_the_caret_and_not_at_the_end_of_the_line() {
        let text = TextSnapshot::from_text("fn main() { pub_thing }");
        let found = word_before(&text, "fn main() { pu".len()).expect("pu");
        assert_eq!((found.start, found.text.as_str()), (12, "pu"));
    }

    #[test]
    fn a_dot_or_a_double_colon_before_the_word_is_a_trigger_and_two_dots_are_not() {
        assert!(word("value.").2);
        assert!(word("value.fi").2, "and the word after it");
        assert!(word("std::").2);
        assert!(word("std::col").2);
        assert!(!word("a..").2, "a range is not a member");
        assert!(!word("a:").2, "one colon is not a path");
        assert!(!word("a, ").2);
        assert_eq!(
            word("value."),
            (6, String::new(), true),
            "the word is where the caret is"
        );
    }

    #[test]
    fn what_can_be_completed_is_a_begun_word_that_is_not_a_number_or_the_place_after_a_trigger() {
        let completable = |text: &str| at_end(text).is_some_and(|word| word.is_completable());
        assert!(completable("pu"));
        assert!(completable("_x"));
        assert!(completable("a."), "after a dot");
        assert!(completable("a::"), "after the colons");
        assert!(!completable(""), "nothing is typed");
        assert!(!completable("a "), "a space");
        assert!(!completable("1st"), "a number");
        assert!(
            !completable("x.1st"),
            "a number after a dot is a field of a tuple"
        );
    }

    #[test]
    fn a_manifest_word_has_hyphens_and_its_comment_is_a_hash() {
        let toml = |text: &str| {
            word_before_with(&TextSnapshot::from_text(text), text.len(), WordRules::TOML)
        };
        let found = toml("opt-lev").expect("a word");
        assert_eq!((found.start, found.text.as_str()), (0, "opt-lev"));
        let found = toml("[profile.rel").expect("a word");
        assert_eq!((found.start, found.text.as_str()), (9, "rel"));
        assert_eq!(toml("a = 1 # opt-l"), None);
        assert!(toml("x = \"a//b").is_some(), "// is no comment in TOML");
        assert_eq!(
            at_end("opt-lev").expect("a word").text,
            "lev",
            "as Rust has it"
        );
    }

    #[test]
    fn a_comment_has_no_word() {
        assert_eq!(at_end("let a = 1; // pu"), None);
        assert!(
            at_end("let a = 1;\npu").is_some(),
            "the line before is another line"
        );
    }

    #[test]
    fn crlf_multi_byte_text_and_long_lines_are_handled() {
        let found = at_end("let caf\u{e9} = 1;\r\nlet x = ret").expect("ret");
        assert_eq!(
            (found.text.as_str(), found.start),
            ("ret", "let caf\u{e9} = 1;\r\nlet x = ".len())
        );
        // A word after multi-byte text, where the lookback could start inside a character.
        let text = format!("{} pu", "\u{e9}".repeat(40));
        assert_eq!(at_end(&text).expect("pu after accents").start, 81);
        // A very long line costs no more than a short one, and a long word is cut at the lookback.
        let long = format!("{} pu", "a".repeat(100_000));
        assert_eq!(at_end(&long).expect("pu").start, 100_001);
        assert!(
            at_end(&"a".repeat(100_000))
                .expect("a word")
                .text
                .len()
                <= LOOKBACK
        );
    }

    #[test]
    fn a_combining_mark_does_not_end_up_in_the_word() {
        let found = at_end("pu\u{301}").expect("a place");
        assert_eq!(
            found.text, "",
            "pu followed by a mark is not a word that ends at the caret"
        );
    }
}
