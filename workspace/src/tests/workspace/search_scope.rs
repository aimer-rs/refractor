use std::path::PathBuf;
use std::rc::Rc;

use refractor_base::scratch::Scratch;

use super::super::Workspace;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

fn project(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(name);
    let root = scratch.0.join("project");
    std::fs::create_dir_all(&root).expect("a folder");
    let root = root.canonicalize().expect("it is there");
    (scratch, root)
}

#[test]
fn with_no_file_shown_there_is_no_folder_and_the_search_is_not_narrowed() {
    let (_scratch, root) = project("scope-none");
    let space = Workspace::new(root);
    assert_eq!(space.active_directory(), None);
    assert_eq!(space.search_query_for_active_directory(), "");
}

#[test]
fn the_folder_of_the_file_that_is_shown_narrows_the_search() {
    let (scratch, root) = project("scope-file");
    let file = scratch.file("project/src/body/mod.rs", "");
    let mut space = Workspace::new(root.clone());
    space
        .open(&file.canonicalize().expect("there"), notify())
        .expect("opens");
    assert_eq!(
        space.active_directory(),
        Some(root.join("src/body").as_path())
    );
    assert_eq!(space.search_query_for_active_directory(), "in:src/body ");
}

#[test]
fn a_file_at_the_root_of_the_project_does_not_narrow_the_search() {
    let (scratch, root) = project("scope-root");
    let file = scratch.file("project/Cargo.toml", "");
    let mut space = Workspace::new(root);
    space
        .open(&file.canonicalize().expect("there"), notify())
        .expect("opens");
    assert_eq!(space.search_query_for_active_directory(), "");
}

#[test]
fn a_file_outside_the_project_does_not_narrow_the_search() {
    let (scratch, root) = project("scope-outside");
    let library = scratch.file("library/src/lib.rs", "");
    let mut space = Workspace::new(root);
    space
        .open(&library.canonicalize().expect("there"), notify())
        .expect("opens");
    assert_eq!(space.search_query_for_active_directory(), "");
}

#[test]
fn the_folder_follows_the_tab_that_is_shown() {
    let (scratch, root) = project("scope-tabs");
    let a = scratch
        .file("project/src/a.rs", "")
        .canonicalize()
        .expect("there");
    let b = scratch
        .file("project/tests/b.rs", "")
        .canonicalize()
        .expect("there");
    let mut space = Workspace::new(root);
    space.open(&a, notify()).expect("opens");
    space.open(&b, notify()).expect("opens");
    assert_eq!(space.search_query_for_active_directory(), "in:tests ");
    let first = space
        .documents
        .iter()
        .find(|doc| doc.path == a)
        .expect("open")
        .id;
    space.activate(first);
    assert_eq!(space.search_query_for_active_directory(), "in:src ");
}
