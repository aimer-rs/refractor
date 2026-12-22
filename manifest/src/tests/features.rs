use super::*;
use refractor_base::scratch::Scratch;

fn chosen(specs: &[&str]) -> BTreeSet<String> {
    specs
        .iter()
        .map(|spec| (*spec).to_owned())
        .collect()
}

const MANIFEST: &str = r#"
[package]
name = "é"

[features]
default = ["std"]
std = ["alloc"]
alloc = []
all = ["extra", "dep:hidden", "other/thing"]
extra = []

[dependencies]
shown = { version = "1", optional = true }
hidden = { version = "1", optional = true }
always = "1"

[target.'cfg(unix)'.dependencies]
unix-only = { version = "1", optional = true }
"#;

#[test]
fn a_package_has_the_features_it_lists_and_one_for_each_optional_dependency_not_named_by_dep() {
    let package = PackageFeatures::parse(MANIFEST).expect("a package");
    for name in [
        "default",
        "std",
        "alloc",
        "all",
        "extra",
        "shown",
        "unix-only",
    ] {
        assert!(package.declares(name), "{name}");
    }
    for name in ["hidden", "always", "thing", "missing", ""] {
        assert!(!package.declares(name), "{name}");
    }
    assert_eq!(package.spec("std"), "é/std");
}

#[test]
fn what_is_not_the_manifest_of_a_package_has_no_features() {
    assert_eq!(PackageFeatures::parse(""), None);
    assert_eq!(PackageFeatures::parse("[workspace]\nmembers = []\n"), None);
    assert_eq!(PackageFeatures::parse("not [ toml"), None);
    let bare = PackageFeatures::parse("[package]\r\nname = \"a\"").expect("no final line break");
    assert!(!bare.declares("default"));
}

#[test]
fn a_feature_is_on_by_default_ticked_on_by_another_or_off() {
    let package = PackageFeatures::parse(MANIFEST).expect("a package");
    assert_eq!(
        package.state("alloc", &chosen(&[])),
        FeatureState::ByDefault
    );
    assert_eq!(
        package.state("default", &chosen(&[])),
        FeatureState::ByDefault
    );
    assert_eq!(package.state("extra", &chosen(&[])), FeatureState::Off);
    assert_eq!(
        package.state("extra", &chosen(&["é/extra"])),
        FeatureState::Ticked
    );
    assert_eq!(
        package.state("extra", &chosen(&["é/all"])),
        FeatureState::By("all".to_owned())
    );
    assert_eq!(
        package.state("extra", &chosen(&["é/all", "é/extra"])),
        FeatureState::Ticked
    );
    assert_eq!(
        package.state("extra", &chosen(&["other/extra"])),
        FeatureState::Off,
        "another package's"
    );
    // A cycle ends.
    let cycle = PackageFeatures::parse("[package]\nname='a'\n[features]\nx=['y']\ny=['x']\nz=[]\n")
        .expect("a package");
    assert_eq!(cycle.state("z", &chosen(&["a/x"])), FeatureState::Off);
}

#[test]
fn a_file_has_the_features_of_the_nearest_package_of_the_workspace() {
    let dir = Scratch::new("features-of-file");
    dir.file(
        "Cargo.toml",
        "[workspace]\nmembers = [\"a\"]\nexclude = [\"old\"]\n",
    );
    dir.file(
        "a/Cargo.toml",
        "[package]\nname = \"a\"\n[features]\nx = []\n",
    );
    dir.file(
        "old/Cargo.toml",
        "[package]\nname = \"old\"\n[features]\nx = []\n",
    );
    dir.file(
        "own/Cargo.toml",
        "[package]\nname = \"own\"\n[features]\nx = []\n[workspace]\n",
    );
    let index = FeatureIndex::default();
    let file = dir.file("a/src/deep/mod.rs", "");
    assert!(
        index
            .of_file(&dir.0, &file)
            .expect("a package")
            .declares("x")
    );
    for other in ["old/src/lib.rs", "own/src/lib.rs", "loose.rs"] {
        let file = dir.file(other, "");
        assert_eq!(index.of_file(&dir.0, &file), None, "{other}");
    }
    assert_eq!(
        index.of_file(&dir.0.join("a/src"), &dir.0.join("a/src/deep/mod.rs")),
        None,
        "nothing above the folder"
    );
}

#[test]
fn a_manifest_is_read_again_after_a_clear_and_features_it_no_longer_has_are_dropped() {
    let dir = Scratch::new("features-reread");
    dir.file(
        "Cargo.toml",
        "[package]\nname = \"a\"\n[features]\nx = []\ny = []\n",
    );
    let file = dir.file("src/lib.rs", "");
    let index = FeatureIndex::default();
    assert!(
        index
            .of_file(&dir.0, &file)
            .expect("a package")
            .declares("y")
    );
    dir.file(
        "Cargo.toml",
        "[package]\nname = \"a\"\n[features]\nx = []\n",
    );
    assert!(
        index
            .of_file(&dir.0, &file)
            .expect("a package")
            .declares("y"),
        "kept, not read for each line"
    );
    index.clear();
    let mut ticked = chosen(&["a/x", "a/y", "unknown/x", "no-slash"]);
    index.retain_declared(&mut ticked);
    assert_eq!(ticked, chosen(&["a/x"]));
    assert!(
        !index
            .of_file(&dir.0, &file)
            .expect("a package")
            .declares("y")
    );
}
