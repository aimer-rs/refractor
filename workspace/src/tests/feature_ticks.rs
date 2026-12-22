use super::*;
use refractor_base::scratch::Scratch;

fn specs(specs: &[&str]) -> BTreeSet<String> {
    specs
        .iter()
        .map(|spec| (*spec).to_owned())
        .collect()
}

/// A workspace of the crates `a` and `é`, and a place for the settings.
fn scratch(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let dir = Scratch::new(name);
    dir.file(
        "project/Cargo.toml",
        "[workspace]\nmembers = [\"a\", \"é\"]\n",
    );
    dir.file(
        "project/a/Cargo.toml",
        "[package]\nname = \"a\"\n[features]\nx = []\ny = []\n",
    );
    dir.file(
        "project/é/Cargo.toml",
        "[package]\nname = \"é\"\n[features]\nx = []\n",
    );
    let project = std::fs::canonicalize(dir.0.join("project")).expect("made");
    let config = dir.0.join("config");
    (dir, project, config)
}

/// Saves `ticked` for the crate in `folder` of `root`, as a press of its box does.
fn save(config: &Path, root: &Path, folder: &str, ticked: &BTreeSet<String>) {
    let index = FeatureIndex::default();
    let package = index
        .of_file(root, &root.join(folder).join("src/lib.rs"))
        .expect("a crate");
    CrateFeatures::save_in(config, &index, &package, ticked).expect("written");
}

fn restored(config: &Path, root: &Path) -> BTreeSet<String> {
    CrateFeatures::ticked_in(config, root, &FeatureIndex::default())
}

#[test]
fn each_crate_keeps_its_ticks_whether_it_is_opened_alone_or_in_its_workspace() {
    let (_dir, project, config) = scratch("ticks-per-crate");
    let ticked = specs(&["a/x", "a/y", "é/x"]);
    save(&config, &project, "a", &ticked);
    save(&config, &project, "é", &ticked);
    assert_eq!(restored(&config, &project), ticked);
    assert_eq!(
        restored(&config, &project.join("a")),
        specs(&["a/x", "a/y"])
    );
    assert_eq!(restored(&config, &project.join("é")), specs(&["é/x"]));
    // One file for each crate.
    assert_eq!(
        std::fs::read_dir(config.join(CrateFeatures::FOLDER))
            .expect("made")
            .count(),
        2
    );
}

#[test]
fn a_crate_with_nothing_ticked_has_no_file_and_the_others_keep_theirs() {
    let (_dir, project, config) = scratch("ticks-unticked");
    save(&config, &project, "a", &specs(&["a/x"]));
    save(&config, &project, "é", &specs(&["é/x"]));
    save(&config, &project, "a", &specs(&["é/x"]));
    assert_eq!(restored(&config, &project), specs(&["é/x"]));
    assert_eq!(
        std::fs::read_dir(config.join(CrateFeatures::FOLDER))
            .expect("made")
            .count(),
        1
    );
    // Unticking what was never saved is no error.
    save(&config, &project, "a", &specs(&[]));
}

#[test]
fn what_no_longer_is_there_is_not_ticked_again() {
    let (dir, project, config) = scratch("ticks-stale");
    save(&config, &project, "a", &specs(&["a/x", "a/y"]));
    save(&config, &project, "é", &specs(&["é/x"]));
    dir.file(
        "project/a/Cargo.toml",
        "[package]\nname = \"a\"\n[features]\ny = []\n",
    );
    // The crate is gone, and the one above it, which has a feature of the same name, is not taken for it.
    dir.file(
        "project/Cargo.toml",
        "[package]\nname = \"top\"\n[features]\nx = []\n[workspace]\n",
    );
    std::fs::remove_file(project.join("é/Cargo.toml")).expect("removed");
    assert_eq!(restored(&config, &project), specs(&["a/y"]));
}

#[test]
fn a_file_that_is_not_readable_as_ticks_is_left_out() {
    let (dir, project, config) = scratch("ticks-bad");
    assert_eq!(restored(&config, &project), specs(&[]), "nothing saved yet");
    dir.file("config/features/bad.toml", "not [ toml");
    save(&config, &project, "a", &specs(&["a/x"]));
    assert_eq!(restored(&config, &project), specs(&["a/x"]));
}
