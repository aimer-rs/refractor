use super::*;
use refractor_base::scratch::Scratch;
use refractor_git::Status;

fn names(space: &Workspace) -> Vec<String> {
    space
        .rows()
        .iter()
        .map(|row| row.name.clone())
        .collect()
}

/// A folder with a source folder, a build folder that is open, and a log, of which git ignores the last two.
fn project() -> (Scratch, Workspace) {
    let scratch = Scratch::new("ignored");
    scratch.file("src/main.rs", "");
    scratch.file("target/debug/out", "");
    scratch.file("debug.log", "");
    let mut space = Workspace::new(scratch.0.clone());
    space.restore_expanded([scratch.0.join("target")]);
    (scratch, space)
}

fn ignore_target_and_log(space: &mut Workspace) {
    let root = space.root.clone();
    space.set_status(&root, Status::parse("!! target/\0!! debug.log\0", &root));
}

#[test]
fn ignored_files_are_hidden_once_git_has_said_which_they_are() {
    let (_scratch, mut space) = project();
    assert!(!space.show_ignored());
    assert_eq!(
        names(&space),
        ["src", "target", "debug", "debug.log"],
        "git has not said yet"
    );
    ignore_target_and_log(&mut space);
    assert_eq!(
        names(&space),
        ["src"],
        "the open folder that is ignored takes what is in it along"
    );
}

#[test]
fn showing_the_ignored_files_brings_back_the_rows_and_hiding_them_takes_them_away() {
    let (_scratch, mut space) = project();
    ignore_target_and_log(&mut space);
    space.set_show_ignored(true);
    assert_eq!(
        names(&space),
        ["src", "target", "debug", "debug.log"],
        "the folder was open and is open still"
    );
    space.toggle_show_ignored();
    assert!(!space.show_ignored());
    assert_eq!(names(&space), ["src"]);
}

#[test]
fn an_answer_of_git_that_ignores_something_else_changes_the_rows_and_one_that_does_not_leaves_them()
{
    let (_scratch, mut space) = project();
    ignore_target_and_log(&mut space);
    let before = space.rows();
    let root = space.root.clone();
    space.set_status(
        &root,
        Status::parse("!! target/\0!! debug.log\0 M src/main.rs\0", &root),
    );
    assert!(
        Rc::ptr_eq(&before, &space.rows()),
        "a change that is no ignored path reads nothing"
    );

    space.set_status(&root, Status::parse("!! debug.log\0", &root));
    assert_eq!(
        names(&space),
        ["src", "target", "debug"],
        "target is no longer ignored"
    );
}

#[test]
fn an_answer_for_another_folder_changes_nothing() {
    let (scratch, mut space) = project();
    space.set_status(
        &scratch.0.join("elsewhere"),
        Status::parse("!! target/\0", &scratch.0),
    );
    assert_eq!(names(&space), ["src", "target", "debug", "debug.log"]);
}

#[test]
fn a_new_root_does_not_keep_the_ignored_files_shown_for_the_old_one() {
    let (scratch, mut space) = project();
    space.set_show_ignored(true);
    let other = Scratch::new("ignored-other");
    other.file("a.rs", "");
    space.set_root(other.0.clone());
    assert!(!space.show_ignored());
    drop(scratch);
}

#[test]
fn a_folder_is_followed_by_its_crate_when_the_names_differ() {
    let scratch = Scratch::new("crate-names");
    scratch.file("moew/Cargo.toml", "[package]\nname = \"aimer_moew\"\n");
    scratch.file("same/Cargo.toml", "[package]\nname = \"same\"\n");
    scratch.file("Upper/Cargo.toml", "[package]\nname = \"upper\"\n");
    scratch.file("docs/readme.md", "");
    scratch.file("virtual/Cargo.toml", "[workspace]\nmembers = []\n");
    scratch.file("broken/Cargo.toml", "[package\n");
    scratch.file("moew/src/lib.rs", "");
    let space = Workspace::new(scratch.0.clone());
    let named = |name: &str| {
        space
            .crate_name_of(&scratch.0.join(name))
            .map(|name| name.to_string())
    };
    assert_eq!(named("moew"), Some("aimer_moew".to_owned()));
    assert_eq!(
        named("Upper"),
        Some("upper".to_owned()),
        "a name that differs in its case differs"
    );
    for none in ["same", "docs", "virtual", "broken", "missing"] {
        assert_eq!(named(none), None, "{none}");
    }
    assert_eq!(
        space.crate_name_of(&scratch.0.join("moew/Cargo.toml")),
        None,
        "a file has none"
    );
}

#[test]
fn a_folder_that_is_hidden_is_not_followed_by_a_crate() {
    let scratch = Scratch::new("crate-names-hidden");
    scratch.file("vendor/Cargo.toml", "[package]\nname = \"vendored\"\n");
    let mut space = Workspace::new(scratch.0.clone());
    assert!(
        space
            .crate_name_of(&scratch.0.join("vendor"))
            .is_some()
    );
    let root = space.root.clone();
    space.set_status(&root, Status::parse("!! vendor/\0", &root));
    assert!(
        space
            .crate_name_of(&scratch.0.join("vendor"))
            .is_none()
    );
    space.set_show_ignored(true);
    assert!(
        space
            .crate_name_of(&scratch.0.join("vendor"))
            .is_some()
    );
}
