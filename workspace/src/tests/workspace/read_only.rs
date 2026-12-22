use std::path::{Path, PathBuf};
use std::rc::Rc;

use refractor_base::scratch::Scratch;
use refractor_base::settings::Formatter;
use refractor_lsp::{Position, Rename, WorkspaceEdit};

use super::super::format::format_document;
use super::super::{FormatStyle, Workspace};
use refractor_text::document::Document;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

/// A project folder, and a library beside it.
fn project(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(name);
    let root = scratch.0.join("project");
    std::fs::create_dir_all(&root).expect("a folder");
    let root = root.canonicalize().expect("it is there");
    (scratch, root)
}

fn opened<'a>(space: &'a mut Workspace, path: &Path) -> &'a Rc<Document> {
    space.open(path, notify()).expect("opens");
    space.active_document().expect("shown")
}

#[test]
fn a_file_of_the_project_may_be_edited_and_one_outside_it_may_not() {
    let (scratch, root) = project("read-only-outside");
    let own = scratch.file("project/src/main.rs", "fn main() {}\n");
    let library = scratch.file("library/src/lib.rs", "pub fn a() {}\n");
    // A folder whose name only starts as the project's does is another folder.
    let beside = scratch.file("project-other/lib.rs", "");
    let mut space = Workspace::new(root);

    assert!(!opened(&mut space, &own.canonicalize().unwrap()).is_read_only());
    assert!(opened(&mut space, &library).is_read_only());
    assert!(opened(&mut space, &beside).is_read_only());
}

#[test]
fn what_is_built_in_the_target_folder_may_not_be_edited_and_a_source_folder_named_so_may() {
    let (scratch, root) = project("read-only-target");
    scratch.file("project/target/debug/build/out/generated.rs", "");
    scratch.file("project/src/target/mod.rs", "");
    let space = Workspace::new(root.clone());

    assert!(space.is_library_file(&root.join("target/debug/build/out/generated.rs")));
    assert!(!space.is_library_file(&root.join("src/target/mod.rs")));
}

#[test]
fn a_path_that_leaves_the_project_by_its_parent_is_outside_it_and_one_that_comes_back_is_inside() {
    let (scratch, root) = project("read-only-dots");
    scratch.file("library/lib.rs", "");
    scratch.file("project/a.rs", "");
    let space = Workspace::new(root.clone());

    assert!(space.is_library_file(&root.join("../library/lib.rs")));
    assert!(!space.is_library_file(&root.join("../project/a.rs")));
}

#[cfg(unix)]
#[test]
fn a_file_reached_by_a_link_is_of_the_project_if_either_the_link_or_the_file_is_in_it() {
    let (scratch, root) = project("read-only-link");
    let inside = scratch.file("project/a.rs", "");
    let outside = scratch.file("library/lib.rs", "");
    std::os::unix::fs::symlink(&root, scratch.0.join("alias")).expect("linked");
    std::os::unix::fs::symlink(&outside, root.join("linked.rs")).expect("linked");
    let space = Workspace::new(root.clone());

    assert!(!space.is_library_file(&scratch.0.join("alias/a.rs")));
    assert!(!space.is_library_file(&root.join("linked.rs")));
    assert!(!space.is_library_file(&inside));
}

#[test]
fn with_no_folder_open_nothing_is_a_library_file() {
    assert!(!Workspace::empty().is_library_file(Path::new("/somewhere/a.rs")));
}

#[test]
fn a_file_that_was_unlocked_stays_so_until_its_tab_is_closed() {
    let (scratch, root) = project("read-only-unlock");
    let library = scratch.file("library/lib.rs", "pub fn a() {}\n");
    let mut space = Workspace::new(root);
    let id = opened(&mut space, &library).id;
    let changes = space.changes;

    space.unlock(id);

    assert_ne!(space.changes, changes, "what watches the workspace is told");
    assert!(
        !opened(&mut space, &library).is_read_only(),
        "shown again, not opened again"
    );
    space.close(id);
    assert!(opened(&mut space, &library).is_read_only());
}

#[test]
fn another_folder_changes_which_of_the_open_files_may_be_edited() {
    let (scratch, root) = project("read-only-root");
    let library = scratch.file("library/lib.rs", "");
    let own = scratch.file("project/a.rs", "");
    let library_root = scratch.0.join("library");
    let mut space = Workspace::new(root);
    space.open(&library, notify()).unwrap();
    space
        .open(&own.canonicalize().unwrap(), notify())
        .unwrap();

    space.set_root(library_root);

    assert!(!space.documents[0].is_read_only());
    assert!(space.documents[1].is_read_only());
}

#[test]
fn a_file_with_unsaved_changes_is_not_locked_by_another_folder() {
    let (scratch, root) = project("read-only-dirty");
    let own = scratch.file("project/a.rs", "");
    let mut space = Workspace::new(root);
    space
        .open(&own.canonicalize().unwrap(), notify())
        .unwrap();
    space.documents[0].controller.set_text("mine");

    space.set_root(scratch.0.join("elsewhere"));

    assert!(!space.documents[0].is_read_only());
}

#[test]
fn a_rename_that_reaches_a_read_only_file_changes_nothing_anywhere() {
    let (scratch, root) = project("read-only-rename");
    let own = scratch
        .file("project/a.rs", "use lib::State;\n")
        .canonicalize()
        .unwrap();
    let library = scratch.file("library/lib.rs", "struct State;\n");
    let mut space = Workspace::new(root);
    space.open(&own, notify()).unwrap();
    let place = |from, to| {
        (
            (
                Position {
                    line: 0,
                    character: from,
                },
                Position {
                    line: 0,
                    character: to,
                },
            ),
            "Fresh".to_owned(),
        )
    };
    let rename = Rename {
        edit: WorkspaceEdit {
            files: vec![
                (own.clone(), vec![place(9, 14)]),
                (library.clone(), vec![place(7, 12)]),
            ],
        },
        of: (own.clone(), space.documents[0].controller.snapshot()),
    };

    let why = space
        .plan_rename(&rename, notify())
        .err()
        .expect("refused");

    assert!(why.contains("read-only"), "{why}");
    assert!(
        space
            .documents
            .iter()
            .all(|document| !document.is_dirty())
    );
}

#[test]
fn a_read_only_file_is_not_formatted_and_says_why() {
    let (scratch, root) = project("read-only-format");
    let text = "[a]\nb=1\n";
    let library = scratch.file("library/Cargo.toml", text);
    let mut space = Workspace::new(root);
    let document = Rc::clone(opened(&mut space, &library));
    let said = Rc::new(std::cell::RefCell::new(None));
    let heard = Rc::clone(&said);

    format_document(
        Rc::clone(&document),
        space.lsp(),
        Formatter::External,
        FormatStyle {
            tab_spaces: 4,
            line_width: 80,
        },
        move |result| *heard.borrow_mut() = Some(result),
    );

    let why = said
        .borrow_mut()
        .take()
        .expect("reported")
        .expect_err("refused");
    assert!(why.contains("read-only"), "{why}");
    assert_eq!(&*document.controller.value().text(), text);
}
