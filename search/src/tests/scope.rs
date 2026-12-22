use std::borrow::Cow;
use std::path::Path;

use super::*;

const ROOT: &str = "/work/project";

fn root() -> &'static Path {
    Path::new(ROOT)
}

fn folder(dir: &str) -> Scope {
    Scope::Folder(dir.to_owned())
}

fn split(query: &str) -> (Scope, String) {
    let (scope, rest) = Scope::split(query, root());
    (scope, rest.into_owned())
}

#[test]
fn a_query_without_the_word_is_everywhere_and_is_not_copied() {
    let (scope, rest) = Scope::split("request in the text", root());
    assert_eq!(scope, Scope::Everywhere);
    assert!(matches!(rest, Cow::Borrowed("request in the text")));
    assert_eq!(split(""), (Scope::Everywhere, String::new()));
}

#[test]
fn the_word_names_a_folder_wherever_it_stands_in_the_query() {
    assert_eq!(
        split("in:src/body request"),
        (folder("src/body"), "request".into())
    );
    assert_eq!(
        split("request in:src/body"),
        (folder("src/body"), "request".into())
    );
    assert_eq!(split("a in:src b"), (folder("src"), "a b".into()));
    assert_eq!(split("in:src"), (folder("src"), String::new()));
    assert_eq!(
        split("  in:src   request  "),
        (folder("src"), "request  ".into())
    );
}

#[test]
fn the_word_is_a_word_of_its_own() {
    // Part of another word is not the word, so a search for `main:in:x` or `login:` is left alone.
    assert_eq!(split("login:src"), (Scope::Everywhere, "login:src".into()));
    assert_eq!(
        split("main:in:src"),
        (Scope::Everywhere, "main:in:src".into())
    );
}

#[test]
fn the_word_is_read_without_regard_to_case() {
    assert_eq!(split("IN:src x"), (folder("src"), "x".into()));
    assert_eq!(split("In:src x"), (folder("src"), "x".into()));
}

#[test]
fn only_the_first_word_is_the_folder() {
    assert_eq!(
        split("in:src in:tests x"),
        (folder("src"), "in:tests x".into())
    );
}

#[test]
fn a_name_with_spaces_is_quoted() {
    assert_eq!(
        split("in:\"my dir/sub\" x"),
        (folder("my dir/sub"), "x".into())
    );
    // A quote that is not closed takes the rest.
    assert_eq!(
        split("x in:\"my dir/sub"),
        (folder("my dir/sub"), "x".into())
    );
}

#[test]
fn nothing_after_the_word_yet_is_everywhere() {
    // Typed so far: `in:`. Nothing is left out of the search until a folder is named.
    assert_eq!(split("in: x"), (Scope::Everywhere, "x".into()));
    assert_eq!(split("in:"), (Scope::Everywhere, String::new()));
    assert_eq!(split("in:\"\" x"), (Scope::Everywhere, "x".into()));
}

#[test]
fn a_folder_is_written_relative_to_the_project_in_one_way() {
    assert_eq!(split("in:./src/").0, folder("src"));
    assert_eq!(split("in:src//body/").0, folder("src/body"));
    assert_eq!(split("in:.").0, Scope::Everywhere);
    assert_eq!(split("in:./").0, Scope::Everywhere);
    assert_eq!(split("in:src/./body").0, folder("src/body"));
}

#[test]
fn a_folder_may_be_written_by_its_whole_path_when_it_is_in_the_project() {
    assert_eq!(
        split("in:/work/project/src/body x"),
        (folder("src/body"), "x".into())
    );
    assert_eq!(split("in:/work/project").0, Scope::Everywhere);
}

#[test]
fn a_folder_that_leaves_the_project_is_nowhere() {
    assert_eq!(split("in:../other x"), (Scope::Nowhere, "x".into()));
    assert_eq!(split("in:src/../../other").0, Scope::Nowhere);
    assert_eq!(split("in:/etc").0, Scope::Nowhere);
    // Not even the folder beside it that begins with the same letters.
    assert_eq!(split("in:/work/project-two/src").0, Scope::Nowhere);
}

#[test]
fn a_scope_holds_the_files_below_its_folder_and_no_more() {
    let src = folder("src");
    assert!(src.contains("src/lib.rs"));
    assert!(src.contains("src/body/mod.rs"));
    assert!(
        !src.contains("src"),
        "a file named like the folder is not in it"
    );
    assert!(
        !src.contains("src2/lib.rs"),
        "a folder that starts with the same letters is another"
    );
    assert!(!src.contains("tests/src/lib.rs"));
    assert!(!src.contains("lib.rs"));
    assert!(Scope::Everywhere.contains("lib.rs"));
    assert!(!Scope::Nowhere.contains("lib.rs"));
}

#[test]
fn a_scope_says_where_it_is_on_the_disk() {
    assert_eq!(Scope::Everywhere.path(root()), Some(root().to_path_buf()));
    assert_eq!(
        folder("src/body").path(root()),
        Some(root().join("src/body"))
    );
    assert_eq!(Scope::Nowhere.path(root()), None);
}

#[test]
fn the_query_that_starts_a_search_in_a_folder_reads_back_as_that_folder() {
    for dir in ["src", "src/body", "my dir/sub dir", "ünï/日本語"] {
        let query = Scope::query_in(root(), &root().join(dir));
        let (scope, rest) = Scope::split(&query, root());
        assert_eq!(scope, folder(dir), "{query:?}");
        assert_eq!(rest, "", "{query:?}");
    }
}

#[test]
fn the_query_that_starts_a_search_leaves_the_caret_ready_for_what_is_typed() {
    assert_eq!(Scope::query_in(root(), &root().join("src")), "in:src ");
    assert_eq!(
        Scope::query_in(root(), &root().join("my dir")),
        "in:\"my dir\" "
    );
}

#[test]
fn a_folder_that_is_the_project_or_is_not_in_it_starts_no_scope() {
    assert_eq!(Scope::query_in(root(), root()), "");
    assert_eq!(Scope::query_in(root(), Path::new("/etc")), "");
    assert_eq!(
        Scope::query_in(root(), Path::new("/work/project-two/src")),
        ""
    );
}

#[test]
fn a_scope_names_itself_for_the_list_to_say_it() {
    assert_eq!(folder("src/body").label(), Some("src/body"));
    assert_eq!(Scope::Everywhere.label(), None);
    assert_eq!(Scope::Nowhere.label(), None);
}
