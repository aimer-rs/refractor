//! What the margin has beside each line, kept for the text, so that a frame does not read the text
//! again to find out what has not changed.

use aimer::input::input::TextSnapshot;
use refractor_lsp::cfg_target::{cfg_features_at, is_target_cfg_at};
use refractor_text::syntax::{MacroKind, SyntaxHighlighter, TestKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The button a line has in the margin, as far as its text says. Whether a doc comment is shown
/// rendered is not part of it, as that changes while the text does not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LineMark {
    /// The first line of a doc comment.
    DocComment,
    /// A `#[cfg(...)]` that names the features `names`, and perhaps a target too.
    FeatureCfg { names: Rc<[String]>, target: bool },
    /// A `#[cfg(...)]` that names a target.
    TargetCfg,
    /// The line of the name of a test, or of a module of tests.
    Test { module: bool, name: Rc<str> },
    /// A line that begins an attribute, which may be of a macro that can be expanded: the bytes of the attribute.
    Attribute { start: usize, end: usize },
    /// A line that has a `return` that leaves its function before the end of it, or a `?`.
    EarlyReturn,
}

impl LineMark {
    /// Reads the text to find what line `line` has. A line the text does not have has nothing.
    pub(super) fn find(
        syntax: &SyntaxHighlighter,
        is_rust: bool,
        text: &TextSnapshot,
        line: usize,
    ) -> Option<Self> {
        if syntax.doc_block_span_at(text, line).is_some() {
            return Some(Self::DocComment);
        }
        if !is_rust {
            return None;
        }
        let names = cfg_features_at(text, line);
        let target = is_target_cfg_at(text, line);
        if !names.is_empty() {
            return Some(Self::FeatureCfg {
                names: names.into(),
                target,
            });
        }
        if target {
            return Some(Self::TargetCfg);
        }
        if let Some(item) = syntax.test_item_at(text, line) {
            return Some(Self::Test {
                module: item.kind == TestKind::Module,
                name: text.slice(item.name).as_ref().into(),
            });
        }
        Self::attribute(syntax, text, line).or_else(|| {
            syntax
                .has_early_return(text, line)
                .then_some(Self::EarlyReturn)
        })
    }

    fn attribute(syntax: &SyntaxHighlighter, text: &TextSnapshot, line: usize) -> Option<Self> {
        if line >= text.line_count() {
            return None;
        }
        let bytes = refractor_docs::doc_comments::line_bytes(text, line);
        let written = text.slice(bytes.clone());
        let rest = written.trim_start();
        if !rest.starts_with("#[") {
            return None;
        }
        let at = bytes.start + written.len() - rest.len();
        let site = syntax
            .macro_at(text, at)
            .filter(|site| site.head.start == at && site.kind != MacroKind::Call)?;
        Some(Self::Attribute {
            start: site.head.start,
            end: site.head.end,
        })
    }
}

/// The marks of the lines of one text that have been asked about, the lines with none too: most
/// lines have none, and finding that out costs as much as finding a mark. Another text, which an edit
/// makes, forgets them all.
#[derive(Default)]
pub(super) struct GutterCache {
    kept: RefCell<Kept>,
}

#[derive(Default)]
struct Kept {
    text: Option<TextSnapshot>,
    lines: HashMap<usize, Option<LineMark>>,
}

impl GutterCache {
    /// The most lines held at once, so that scrolling through a long file does not keep them all.
    const MAX_LINES: usize = 4096;

    /// The mark of line `line` of `text`, from `find` if it has not been asked about for this text.
    /// `find` must answer from the text and the line alone.
    pub(super) fn mark_of(
        &self,
        text: &TextSnapshot,
        line: usize,
        find: impl FnOnce() -> Option<LineMark>,
    ) -> Option<LineMark> {
        let mut kept = self.kept.borrow_mut();
        // The text held here keeps its tree alive, so no other text can be taken for it.
        if !kept
            .text
            .as_ref()
            .is_some_and(|held| held.ptr_eq(text))
        {
            kept.text = Some(text.clone());
            kept.lines.clear();
        } else if let Some(mark) = kept.lines.get(&line) {
            return mark.clone();
        }
        if kept.lines.len() >= Self::MAX_LINES {
            kept.lines.clear();
        }
        let mark = find();
        kept.lines.insert(line, mark.clone());
        mark
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_text::syntax::SyntaxPalette;
    use std::cell::Cell;

    /// Asks the cache about `line`, counting in `reads` the times the text had to be read.
    fn ask(
        cache: &GutterCache,
        reads: &Cell<usize>,
        text: &TextSnapshot,
        line: usize,
        mark: Option<LineMark>,
    ) -> Option<LineMark> {
        cache.mark_of(text, line, || {
            reads.set(reads.get() + 1);
            mark
        })
    }

    #[test]
    fn a_line_is_read_once_for_a_text_whether_or_not_it_has_a_mark() {
        let (cache, reads) = (GutterCache::default(), Cell::new(0));
        let text = TextSnapshot::from_text("/// doc\nfn x() {}\n");
        let doc = Some(LineMark::DocComment);
        assert_eq!(ask(&cache, &reads, &text, 0, doc.clone()), doc);
        assert_eq!(ask(&cache, &reads, &text, 1, None), None);
        assert_eq!(reads.get(), 2);
        // A clone is the same text.
        assert_eq!(ask(&cache, &reads, &text.clone(), 0, None), doc);
        assert_eq!(ask(&cache, &reads, &text, 1, doc.clone()), None);
        assert_eq!(reads.get(), 2, "neither is read again");
    }

    #[test]
    fn an_edited_text_is_read_again() {
        let (cache, reads) = (GutterCache::default(), Cell::new(0));
        let text = TextSnapshot::from_text("/// doc\nfn x() {}\n");
        ask(&cache, &reads, &text, 0, Some(LineMark::DocComment));
        let edited = text.with_replaced(0..3, "//");
        assert_eq!(ask(&cache, &reads, &edited, 0, None), None);
        assert_eq!(reads.get(), 2);
        assert_eq!(ask(&cache, &reads, &edited, 0, None), None);
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn no_more_lines_are_held_than_the_limit() {
        let (cache, reads) = (GutterCache::default(), Cell::new(0));
        let text = TextSnapshot::from_text("");
        for line in 0..GutterCache::MAX_LINES * 2 + 1 {
            ask(&cache, &reads, &text, line, None);
            assert!(cache.kept.borrow().lines.len() <= GutterCache::MAX_LINES);
        }
    }

    #[test]
    fn the_first_line_of_a_doc_comment_and_a_target_cfg_have_a_mark() {
        let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
        // CRLF, multi-byte text, and no final line break.
        let text = TextSnapshot::from_text(
            "/// héllo\r\n/// more\r\n#[cfg(unix)]\r\n#[cfg(test)]\r\nfn x() {}\r\n/// e\u{301}",
        );
        let found: Vec<_> = (0..7)
            .map(|line| LineMark::find(&syntax, true, &text, line))
            .collect();
        let doc = Some(LineMark::DocComment);
        assert_eq!(
            found,
            [
                doc.clone(),
                None,
                Some(LineMark::TargetCfg),
                None,
                None,
                doc,
                None
            ]
        );
        let empty = TextSnapshot::from_text("");
        assert_eq!(LineMark::find(&syntax, true, &empty, 0), None);
    }

    #[test]
    fn a_cfg_that_names_a_feature_has_a_box_for_it_even_where_it_names_a_target_too() {
        let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
        let text = TextSnapshot::from_text(
            "#[cfg(feature = \"a\")]\r\n#[cfg(all(unix, feature = \"é\"))]\n#[cfg(any(\n    feature = \"a\",\n    feature = \"b\",\n))]",
        );
        let found: Vec<_> = (0..3)
            .map(|line| LineMark::find(&syntax, true, &text, line))
            .collect();
        let feature = |names: &[&str], target| {
            Some(LineMark::FeatureCfg {
                names: names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
                target,
            })
        };
        assert_eq!(
            found,
            [
                feature(&["a"], false),
                feature(&["é"], true),
                feature(&["a", "b"], false)
            ]
        );
        assert_eq!(
            LineMark::find(&syntax, false, &text, 0),
            None,
            "not a Rust file"
        );
    }

    #[test]
    fn a_line_that_begins_an_attribute_may_be_of_a_macro() {
        let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
        let text = TextSnapshot::from_text(
            "#[derive(A)]\r\n    #[é::twice]\n#[cfg_attr(unix, x)]\n#![allow(a)]\nlet a = \"#[\";",
        );
        let found: Vec<_> = (0..5)
            .map(|line| LineMark::find(&syntax, true, &text, line))
            .collect();
        let derive = Some(LineMark::Attribute { start: 0, end: 12 });
        let twice = Some(LineMark::Attribute { start: 18, end: 30 });
        assert_eq!(found, [derive, twice, None, None, None]);
    }

    #[test]
    fn a_line_that_leaves_a_function_early_has_a_mark() {
        let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
        let text = TextSnapshot::from_text(
            "fn a(x: i32) -> i32 {\r\n    if x < 0 {\r\n        return 0;\r\n    }\r\n    return x;\r\n}",
        );
        let found: Vec<_> = (0..7)
            .map(|line| LineMark::find(&syntax, true, &text, line))
            .collect();
        let early = Some(LineMark::EarlyReturn);
        assert_eq!(
            found,
            [None, None, early.clone(), None, None, None, None],
            "the last line of the function is where it ends"
        );
        // The doc comment and the attribute that come first are their own marks.
        let text = TextSnapshot::from_text(
            "/// Doc.\n#[inline]\nfn a(x: i32) -> i32 {\n    if x < 0 { return 0; }\n    x\n}\n",
        );
        assert_eq!(
            LineMark::find(&syntax, true, &text, 0),
            Some(LineMark::DocComment)
        );
        assert_eq!(LineMark::find(&syntax, true, &text, 3), early.clone());
        // A `?` leaves as a `return` does.
        let text =
            TextSnapshot::from_text("fn a() -> Option<i32> {\n    let x = f()?;\n    Some(x)\n}\n");
        assert_eq!(LineMark::find(&syntax, true, &text, 1), early);
        assert_eq!(LineMark::find(&syntax, true, &text, 2), None);
    }

    #[test]
    fn the_line_of_the_name_of_a_test_or_of_a_module_of_tests_has_a_button_to_run_it() {
        let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
        // A test on one line is run before it is expanded or its early return is pointed out.
        let text = TextSnapshot::from_text(
            "#[cfg(test)]\r\nmod tests {\r\n    #[test] fn é() -> Option<()> { f()?; None }\r\n}",
        );
        let found: Vec<_> = (0..4)
            .map(|line| LineMark::find(&syntax, true, &text, line))
            .collect();
        let test = |module, name: &str| {
            Some(LineMark::Test {
                module,
                name: name.into(),
            })
        };
        assert_eq!(found, [None, test(true, "tests"), test(false, "é"), None]);
        assert_eq!(
            LineMark::find(&syntax, false, &text, 2),
            None,
            "not a Rust file"
        );
    }

    #[test]
    fn a_language_that_is_not_rust_has_no_marks() {
        let syntax = SyntaxHighlighter::toml(SyntaxPalette::dark());
        let text = TextSnapshot::from_text("#[cfg(unix)]\n/// not a doc comment\n");
        assert_eq!(LineMark::find(&syntax, false, &text, 0), None);
        assert_eq!(LineMark::find(&syntax, false, &text, 1), None);
        let text = TextSnapshot::from_text(
            "fn a(x: i32) -> i32 {\n    if x < 0 { return 0; }\n    x\n}\n",
        );
        assert_eq!(LineMark::find(&syntax, false, &text, 1), None);
    }
}
