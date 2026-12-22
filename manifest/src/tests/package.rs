use super::*;
use refractor_base::scratch::Scratch;

#[test]
fn the_name_is_the_one_of_the_package() {
    assert_eq!(
        package_name("[package]\nname = \"aimer_moew\"\nversion = \"0.1.0\"\n"),
        Some("aimer_moew".to_owned())
    );
    assert_eq!(
        package_name(
            "[dependencies]\nname = \"x\"\n\n[package]\nversion = \"1\"\nname = \"late\"\n"
        ),
        Some("late".to_owned()),
        "wherever it is in the package, and not the `name` of another table"
    );
    assert_eq!(
        package_name("[package]\r\nname = \"crlf\"\r\n"),
        Some("crlf".to_owned())
    );
    assert_eq!(
        package_name("[package]\nname = \"caf\u{e9}-\u{1f980}\"\n"),
        Some("caf\u{e9}-\u{1f980}".to_owned())
    );
}

#[test]
fn what_is_no_package_has_no_name() {
    assert_eq!(package_name(""), None);
    assert_eq!(
        package_name("[workspace]\nmembers = [\"a\"]\n"),
        None,
        "the root of a workspace"
    );
    assert_eq!(package_name("[package]\nversion = \"1\"\n"), None);
    assert_eq!(package_name("[package]\nname = \"\"\n"), None);
    assert_eq!(package_name("[package]\nname = 3\n"), None);
    assert_eq!(
        package_name("[package\nname = \"broken\"\n"),
        None,
        "not TOML"
    );
    assert_eq!(
        package_name("name = \"top\"\n"),
        None,
        "a name outside of [package]"
    );
}

#[test]
fn the_name_of_a_folder_is_read_from_its_manifest() {
    let scratch = Scratch::new("package-in");
    scratch.file("moew/Cargo.toml", "[package]\nname = \"aimer_moew\"\n");
    scratch.file("plain/readme.md", "");
    scratch.file("root/Cargo.toml", "[workspace]\n");
    assert_eq!(
        package_name_in(&scratch.0.join("moew")),
        Some("aimer_moew".to_owned())
    );
    assert_eq!(
        package_name_in(&scratch.0.join("plain")),
        None,
        "no manifest"
    );
    assert_eq!(package_name_in(&scratch.0.join("root")), None, "no package");
    assert_eq!(
        package_name_in(&scratch.0.join("missing")),
        None,
        "no folder"
    );
}
