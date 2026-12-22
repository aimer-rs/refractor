use super::*;
use aimer::ProviderStore;
use refractor_base::scratch::Scratch;

fn notify() -> Rc<dyn Fn()> {
    Rc::new(|| {})
}

/// A window with the folders `names` of a scratch folder open as workspaces, the last one shown; each holds `a.vue` of two lines.
fn window(scratch: &Scratch, names: &[&str]) -> ProviderStore<OpenWorkspaces> {
    let registry = ProviderStore::new(OpenWorkspaces::new(Workspace::empty()));
    for name in names {
        let folder = std::fs::canonicalize(&scratch.0)
            .expect("there")
            .join(name);
        std::fs::create_dir_all(folder.join("src")).expect("a folder");
        std::fs::write(folder.join("src/a.vue"), "one\ntwo\n").expect("a file");
        OpenWorkspaces::adopt(
            &registry.handle(),
            folder.clone(),
            ProviderStore::new(Workspace::new(folder)),
        );
    }
    registry
}

fn place(path: PathBuf, line: usize, column: usize) -> Place {
    Place { path, line, column }
}

fn shown_name(registry: &ProviderStore<OpenWorkspaces>) -> String {
    let open = registry.read();
    open.shown_root()
        .expect("one is shown")
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn the_root_that_holds_a_file_is_the_deepest_open_folder_it_is_in() {
    let scratch = Scratch::new("place-roots");
    let registry = window(&scratch, &["app", "other"]);
    let root = std::fs::canonicalize(&scratch.0).expect("there");
    let open = registry.read();
    assert_eq!(
        open.root_holding(&root.join("app/src/a.vue")),
        Some(root.join("app"))
    );
    assert_eq!(
        open.root_holding(&root.join("other/x")),
        Some(root.join("other"))
    );
    assert_eq!(
        open.root_holding(&root.join("app")),
        Some(root.join("app")),
        "a folder is in itself"
    );
    assert_eq!(
        open.root_holding(&root.join("apple/a.vue")),
        None,
        "a folder with the same start is another folder"
    );
    assert_eq!(open.root_holding(&root.join("elsewhere/a.vue")), None);
    assert_eq!(open.root_holding(Path::new("relative/a.vue")), None);
}

#[test]
fn a_file_of_an_open_workspace_is_shown_in_it_even_when_another_is_shown() {
    let scratch = Scratch::new("place-open");
    let registry = window(&scratch, &["app", "other"]);
    let root = std::fs::canonicalize(&scratch.0).expect("there");
    assert_eq!(shown_name(&registry), "other");

    let path = root.join("app/src/a.vue");
    OpenWorkspaces::open_place(
        &registry.handle(),
        &Settings::default(),
        &place(path.clone(), 2, 2),
    )
    .expect("opens");
    assert_eq!(
        shown_name(&registry),
        "app",
        "its workspace is the one shown"
    );
    let shown = registry.read().shown();
    let space = shown.read();
    let document = space
        .documents
        .iter()
        .find(|document| document.path == path)
        .expect("open");
    assert_eq!(space.active, Some(document.id));
    assert_eq!(
        document.controller.value().selection().focus(),
        "one\nt".len()
    );
    assert!(
        registry.read().other_count() == 1,
        "the other is open still"
    );
}

#[cfg(unix)]
#[test]
fn a_path_through_a_link_is_the_path_the_workspace_keeps() {
    let scratch = Scratch::new("place-alias");
    let registry = window(&scratch, &["app"]);
    let root = std::fs::canonicalize(&scratch.0).expect("there");
    std::os::unix::fs::symlink(root.join("app"), root.join("alias")).expect("a link");
    OpenWorkspaces::open_place(
        &registry.handle(),
        &Settings::default(),
        &place(root.join("alias/src/a.vue"), 1, 1),
    )
    .expect("opens");
    let shown = registry.read().shown();
    assert_eq!(shown.read().documents[0].path, root.join("app/src/a.vue"));
    assert_eq!(
        registry.read().other_count(),
        0,
        "no second workspace for the same folder"
    );
}

#[test]
fn a_file_that_is_not_there_is_an_error_that_says_so_and_changes_nothing() {
    let scratch = Scratch::new("place-gone");
    let registry = window(&scratch, &["app"]);
    let root = std::fs::canonicalize(&scratch.0).expect("there");
    let error = OpenWorkspaces::open_place(
        &registry.handle(),
        &Settings::default(),
        &place(root.join("app/gone.vue"), 1, 1),
    )
    .expect_err("not there");
    assert!(error.contains("gone.vue"), "{error}");
    assert!(
        registry
            .read()
            .shown()
            .read()
            .documents
            .is_empty()
    );
}

#[test]
fn the_project_of_a_file_is_the_nearest_folder_with_a_repository_else_a_manifest_else_its_own() {
    let scratch = Scratch::new("place-project");
    scratch.file("repo/.git/HEAD", "");
    scratch.file("repo/web/package.json", "{}");
    scratch.file("repo/web/src/App.vue", "");
    scratch.file("repo/web/node_modules/lib/package.json", "{}");
    scratch.file("repo/web/node_modules/lib/index.js", "");
    scratch.file("pkg/package.json", "{}");
    scratch.file("pkg/src/deep/A.vue", "");
    scratch.file("crate/Cargo.toml", "");
    scratch.file("crate/src/lib.rs", "");
    scratch.file("loose/note.txt", "");
    let at = |path: &str| project_root_of(&scratch.0.join(path));
    assert_eq!(
        at("repo/web/src/App.vue"),
        scratch.0.join("repo"),
        "the repository, not the package inside it"
    );
    assert_eq!(
        at("repo/web/node_modules/lib/index.js"),
        scratch.0.join("repo"),
        "what is installed is in the project that installed it"
    );
    assert_eq!(at("pkg/src/deep/A.vue"), scratch.0.join("pkg"));
    assert_eq!(at("crate/src/lib.rs"), scratch.0.join("crate"));
    assert_eq!(
        at("loose/note.txt"),
        scratch.0.join("loose"),
        "its own folder"
    );
}
