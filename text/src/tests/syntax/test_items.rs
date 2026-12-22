use super::*;
use crate::syntax::{SyntaxHighlighter, SyntaxPalette};

/// What each line of `source` has, as `(line, kind, name)`.
fn found(source: &str) -> Vec<(usize, TestKind, String)> {
    let syntax = SyntaxHighlighter::rust(SyntaxPalette::dark());
    let text = TextSnapshot::from_text(source);
    (0..=text.line_count())
        .filter_map(|line| {
            let item = syntax.test_item_at(&text, line)?;
            Some((line, item.kind, text.slice(item.name).to_string()))
        })
        .collect()
}

fn function(line: usize, name: &str) -> (usize, TestKind, String) {
    (line, TestKind::Function, name.to_owned())
}

fn module(line: usize, name: &str) -> (usize, TestKind, String) {
    (line, TestKind::Module, name.to_owned())
}

#[test]
fn a_test_function_is_marked_on_the_line_of_its_name_and_others_are_not() {
    let source = "#[test]\nfn a() {}\nfn helper() {}\n/// Doc.\n#[test]\n// why\n#[ignore]\npub(crate) async fn é_b() {}\n#[inline]\nfn c() {}\n";
    assert_eq!(found(source), [function(1, "a"), function(7, "é_b")]);
}

#[test]
fn the_attributes_of_other_test_frameworks_count_by_their_last_name() {
    let source = "#[tokio::test(flavor = \"multi_thread\")]\nasync fn a() {}\n#[rstest]\n#[case(1)]\nfn b(n: u8) {}\n#[test_case(1; \"one\")]\nfn c(n: u8) {}\n#[cfg(test)]\nfn d() {}\n#[testing]\nfn e() {}\n";
    assert_eq!(
        found(source),
        [function(1, "a"), function(4, "b"), function(6, "c")]
    );
}

#[test]
fn a_module_with_tests_in_it_is_marked_with_crlf_and_on_one_line_too() {
    let source = "#[cfg(test)]\r\nmod tests {\r\n    use super::*;\r\n\r\n    #[test]\r\n    fn a() {}\r\n}\r\nmod outer {\r\n    mod inner {\r\n        #[test] fn b() {}\r\n    }\r\n}";
    assert_eq!(
        found(source),
        [
            module(1, "tests"),
            function(5, "a"),
            module(7, "outer"),
            module(8, "inner"),
            function(9, "b")
        ]
    );
}

#[test]
fn a_module_in_another_file_is_marked_when_it_is_for_tests_only() {
    let source = "#[cfg(test)]\n#[path = \"tests/a.rs\"]\nmod tests;\n#[cfg(all(test, unix))]\nmod unix_tests;\n#[cfg(not(test))]\nmod real;\n#[cfg(feature = \"test\")]\nmod by_feature;\nmod plain;\n";
    assert_eq!(found(source), [module(2, "tests"), module(4, "unix_tests")]);
}

#[test]
fn a_module_with_no_tests_and_text_that_is_not_code_have_no_mark() {
    let source = "#[cfg(test)]\npub mod fake {\n    pub fn scratch() {}\n}\nconst A: &str = \"#[test]\\nfn x() {}\";\n// #[test]\n// fn y() {}\nmacro_rules! m { () => { #[test] fn z() {} }; }\n";
    assert_eq!(found(source), []);
    assert_eq!(found(""), []);
    assert_eq!(found("#[test]"), []);
}
