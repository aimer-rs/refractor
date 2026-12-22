use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use super::*;
use crate::Kind;
use crate::scratch::Scratch;
use refractor_lsp::Lsp;

/// A server that is not there, which answers at once that it cannot say.
fn no_server(root: PathBuf) -> Lsp {
    Lsp::with_starter(
        root,
        Box::new(|_| Err(std::io::Error::other("no server"))),
        true,
    )
}

fn search(dir: &Scratch) -> Rc<Search> {
    Search::new(
        dir.path().to_path_buf(),
        no_server(dir.path().to_path_buf()),
    )
}

fn project() -> Scratch {
    let dir = Scratch::new("model");
    dir.file("src/request.rs", "pub struct Request;\nlet needle = 1;\n");
    dir.file("src/lib.rs", "mod request;\n");
    dir.file("README.md", "a needle in the text\n");
    dir
}

fn titles(search: &Search) -> Vec<String> {
    search
        .hits()
        .iter()
        .map(|hit| hit.title.clone())
        .collect()
}

#[test]
fn stepping_goes_round_the_ends_and_stays_put_for_an_empty_list() {
    assert_eq!(step(0, 3, 1), 1);
    assert_eq!(step(2, 3, 1), 0);
    assert_eq!(step(0, 3, -1), 2);
    assert_eq!(step(1, 3, -5), 2);
    assert_eq!(step(0, 0, 1), 0);
    assert_eq!(step(0, 0, -1), 0);
}

#[test]
fn nothing_typed_lists_nothing() {
    let dir = project();
    let search = search(&dir);
    assert!(search.hits().is_empty());
    search.set_query("   ");
    assert!(search.hits().is_empty());
    assert_eq!(search.current(), None);
}

#[test]
fn a_file_is_found_as_it_is_typed_and_the_first_is_chosen() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Files);
    search.set_query("req");
    assert_eq!(titles(&search), ["request.rs"]);
    assert_eq!(search.current().expect("chosen").title, "request.rs");
    search.set_query("zzz");
    assert!(search.hits().is_empty());
    assert_eq!(search.selected(), 0);
}

#[test]
fn the_text_tab_lists_the_lines_that_have_the_text() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    let hits = search.hits();
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|hit| hit.kind == Kind::Text));
    assert_eq!(hits[0].detail, "README.md:1");
    assert_eq!(hits[1].detail, "src/request.rs:2");
}

#[test]
fn one_letter_is_not_read_for_in_the_files() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("n");
    assert!(search.hits().is_empty());
    search.set_query("ne");
    assert!(!search.hits().is_empty());
}

#[test]
fn the_all_tab_has_files_and_text_and_each_tab_changes_the_list() {
    let dir = project();
    let search = search(&dir);
    search.set_query("req");
    let all = search.hits();
    assert!(
        all.iter()
            .any(|hit| hit.kind == Kind::File && hit.title == "request.rs")
    );
    // The actions are not listed here: Run Anything has them.
    search.set_query("setti");
    assert!(
        search
            .hits()
            .iter()
            .all(|hit| hit.title != "Open Settings")
    );
    search.set_tab(Tab::Files);
    search.set_query("zzz");
    assert!(search.hits().is_empty());
}

#[test]
fn a_new_query_chooses_the_first_hit_again_and_the_choice_stays_in_the_list() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Files);
    search.set_query("re");
    assert_eq!(search.hits().len(), 2);
    search.move_selection(1);
    assert_eq!(search.selected(), 1);
    search.move_selection(1);
    assert_eq!(search.selected(), 0, "round the end");
    search.move_selection(-1);
    assert_eq!(search.selected(), 1);
    search.set_query("req");
    assert_eq!(search.hits().len(), 1);
    assert_eq!(search.selected(), 0);
    search.select(99);
    assert_eq!(search.selected(), 0, "there is no hit there");
}

#[test]
fn a_server_that_cannot_say_is_said_for_the_tabs_of_definitions_only() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Types);
    assert_eq!(search.note(), None, "nothing was asked yet");
    search.set_query("req");
    assert_eq!(
        search.note(),
        Some("The language server is not running: open a Rust file to start it")
    );
    assert!(!search.busy(), "it was told at once");
    search.set_tab(Tab::Files);
    assert_eq!(search.note(), None);
}

#[test]
fn the_redraw_is_called_when_the_list_or_the_choice_changes() {
    let dir = project();
    let search = search(&dir);
    let calls = Rc::new(Cell::new(0));
    let seen = Rc::clone(&calls);
    search.redraw().add(Rc::new(move || {
        seen.set(seen.get() + 1);
        true
    }));
    search.set_tab(Tab::Files);
    let after_tab = calls.get();
    assert!(after_tab > 0);
    search.set_query("req");
    assert!(calls.get() > after_tab);
    let before = calls.get();
    search.set_query("req");
    assert_eq!(
        calls.get(),
        before,
        "the same query is not looked for again"
    );
    search.set_shift(true);
    search.set_shift(true);
    assert_eq!(calls.get(), before + 1, "only a change is a change");
}

#[test]
fn the_preview_is_of_the_chosen_hit_and_is_read_again_when_the_choice_moves() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    let first = search.preview().expect("a file to show");
    assert!(first.path.ends_with("README.md"));
    assert!(
        Rc::ptr_eq(&first, &search.preview().expect("kept")),
        "read once for the same hit"
    );
    search.move_selection(1);
    let second = search.preview().expect("another file");
    assert!(second.path.ends_with("request.rs"));
    assert_eq!(second.focus, Some(2));
    search.set_query("zzzzzz");
    assert_eq!(search.preview(), None, "no hit, no preview");
}

#[test]
fn symbols_defined_outside_the_folder_are_left_out() {
    use refractor_lsp::{Place, Position, Symbol, SymbolKind};
    let at = Position {
        line: 0,
        character: 0,
    };
    let symbol = |path: &str| Symbol {
        name: "Request".to_owned(),
        kind: SymbolKind::Struct,
        container: None,
        place: Place {
            path: PathBuf::from(path),
            at,
            end: at,
        },
    };
    let kept = Search::inside(
        std::path::Path::new("/p"),
        vec![
            symbol("/p/src/lib.rs"),
            symbol("/home/u/.cargo/registry/src/x/lib.rs"),
            symbol("/pp/lib.rs"),
        ],
    );
    let paths: Vec<_> = kept
        .iter()
        .map(|symbol| symbol.place.path.clone())
        .collect();
    assert_eq!(paths, [PathBuf::from("/p/src/lib.rs")]);
}

fn scoped_project() -> Scratch {
    let dir = project();
    dir.file("tests/request_test.rs", "let needle = 2;\n");
    dir.file("src/body/mod.rs", "let needle = 3;\n");
    dir
}

#[test]
fn a_folder_in_the_query_keeps_the_files_to_it() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Files);
    search.set_query("req");
    assert_eq!(titles(&search), ["request.rs", "request_test.rs"]);
    search.set_query("in:src req");
    assert_eq!(titles(&search), ["request.rs"]);
    assert_eq!(search.scope(), Scope::Folder("src".into()));
    search.set_query("req in:tests");
    assert_eq!(titles(&search), ["request_test.rs"]);
    search.set_query("in: req");
    assert_eq!(search.scope(), Scope::Everywhere);
    assert_eq!(titles(&search), ["request.rs", "request_test.rs"]);
}

#[test]
fn a_folder_in_the_query_keeps_the_text_to_it() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    assert_eq!(search.hits().len(), 4);
    search.set_query("in:src needle");
    let details: Vec<_> = search
        .hits()
        .iter()
        .map(|hit| hit.detail.clone())
        .collect();
    assert_eq!(details, ["src/body/mod.rs:1", "src/request.rs:2"]);
    // The text is not searched for with the folder in it.
    search.set_query("needle in:tests");
    let details: Vec<_> = search
        .hits()
        .iter()
        .map(|hit| hit.detail.clone())
        .collect();
    assert_eq!(details, ["tests/request_test.rs:1"]);
}

#[test]
fn a_folder_with_nothing_typed_after_it_lists_nothing_and_says_so() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_query("in:src ");
    assert!(search.hits().is_empty());
    assert!(search.is_blank(), "the folder is not what is looked for");
    search.set_query("in:src r");
    assert!(!search.is_blank());
    search.set_query("");
    assert!(search.is_blank());
}

#[test]
fn the_all_tab_keeps_files_and_text_to_the_folder() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_query("in:tests request");
    let details: Vec<_> = search
        .hits()
        .iter()
        .map(|hit| hit.detail.clone())
        .collect();
    assert_eq!(details, ["tests"], "{details:?}");
}

#[test]
fn a_folder_that_is_not_there_is_said_and_lists_nothing() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Files);
    search.set_query("in:src request");
    assert_eq!(search.note(), None);
    search.set_query("in:sr request");
    assert!(search.hits().is_empty());
    assert_eq!(search.note(), Some(Search::NO_SUCH_FOLDER));
    // Typed on, to the whole name of the folder: the list is there.
    search.set_query("in:src request");
    assert_eq!(search.note(), None);
    assert_eq!(titles(&search), ["request.rs"]);
    search.set_query("in:../outside request");
    assert!(search.hits().is_empty());
    assert_eq!(search.note(), Some(Search::NO_SUCH_FOLDER));
}

#[test]
fn a_folder_that_is_not_there_is_said_on_the_text_tab_too() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("in:nothing needle");
    assert!(search.hits().is_empty());
    assert_eq!(search.note(), Some(Search::NO_SUCH_FOLDER));
    assert!(!search.busy());
}

#[test]
fn a_position_after_the_name_still_goes_with_a_folder() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Files);
    search.set_query("in:src request.rs:2:5");
    let hit = search.current().expect("a file");
    assert_eq!(hit.title, "request.rs");
    assert_eq!(
        hit.target,
        Target::File {
            path: dir.path().join("src/request.rs"),
            at: Some((2, 4)),
        }
    );
}

#[test]
fn symbols_are_kept_to_the_folder() {
    use refractor_lsp::{Place, Position, Symbol, SymbolKind};
    let at = Position {
        line: 0,
        character: 0,
    };
    let symbol = |path: &str| Symbol {
        name: "Request".to_owned(),
        kind: SymbolKind::Struct,
        container: None,
        place: Place {
            path: PathBuf::from(path),
            at,
            end: at,
        },
    };
    let symbols = || {
        vec![
            symbol("/p/src/body/lib.rs"),
            symbol("/p/src/lib.rs"),
            symbol("/p/srcs/lib.rs"),
            symbol("/p/tests/lib.rs"),
        ]
    };
    let paths = |kept: Vec<Symbol>| -> Vec<PathBuf> {
        kept.into_iter()
            .map(|symbol| symbol.place.path)
            .collect()
    };
    let root = std::path::Path::new("/p");
    let src = Search::inside(&root.join("src"), symbols());
    assert_eq!(
        paths(src),
        [
            PathBuf::from("/p/src/body/lib.rs"),
            PathBuf::from("/p/src/lib.rs")
        ]
    );
    assert_eq!(paths(Search::inside(root, symbols())).len(), 4);
}

#[test]
fn the_pointer_chooses_a_row_while_the_keys_are_quiet() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    assert_eq!(search.selected(), 0);
    search.hover(1);
    assert_eq!(search.selected(), 1);
    search.hover(0);
    assert_eq!(search.selected(), 0);
}

#[test]
fn the_pointer_does_not_take_the_choice_from_the_keys_while_the_list_scrolls_under_it() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    search.move_selection(1);
    assert_eq!(search.selected(), 1);
    // The list is scrolled to keep the choice in view, and the row under a pointer at rest says it was moved onto.
    search.hover(0);
    assert_eq!(search.selected(), 1, "a key was pressed a moment ago");
}

#[test]
fn the_pointer_chooses_again_once_the_keys_have_been_quiet_for_a_while() {
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    search.move_selection(1);
    let quiet = aimer::time::Instant::now() + Search::HOVER_QUIET;
    search.hover_at(0, quiet);
    assert_eq!(search.selected(), 0);
}

#[test]
fn a_press_on_a_row_chooses_it_whatever_the_keys_did_before() {
    // Going to a row is a press, which is not what the scroll makes up.
    let dir = project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    search.move_selection(1);
    search.select(0);
    assert_eq!(search.selected(), 0);
}

#[test]
fn a_page_stops_at_the_ends_of_the_list_where_a_step_goes_round() {
    assert_eq!(page(0, 40, 9), 9);
    assert_eq!(page(36, 40, 9), 39, "the end, and not round to the start");
    assert_eq!(page(39, 40, 9), 39);
    assert_eq!(page(5, 40, -9), 0, "the start, and not round to the end");
    assert_eq!(page(0, 40, -9), 0);
    assert_eq!(page(0, 0, 9), 0, "nothing to choose");
    assert_eq!(page(0, 3, 9), 2, "a list shorter than a page");
}

#[test]
fn paging_moves_the_choice_and_stops_at_the_end() {
    let dir = scoped_project();
    let search = search(&dir);
    search.set_tab(Tab::Text);
    search.set_query("needle");
    let len = search.hits().len();
    assert_eq!(len, 4);
    search.move_selection_by_page(9);
    assert_eq!(search.selected(), len - 1);
    search.move_selection_by_page(9);
    assert_eq!(search.selected(), len - 1, "it does not go round");
    search.move_selection_by_page(-9);
    assert_eq!(search.selected(), 0);
}
