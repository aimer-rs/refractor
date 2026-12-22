use super::*;

fn place(path: &str, line: usize, column: usize) -> Place {
    Place {
        path: PathBuf::from(path),
        line,
        column,
    }
}

#[test]
fn the_open_form_names_the_file_the_line_and_the_column() {
    assert_eq!(
        Place::from_url("refractor://open?file=/work/app/src/App.vue&line=12&column=5"),
        Ok(place("/work/app/src/App.vue", 12, 5))
    );
    assert_eq!(
        Place::from_url("refractor://open?column=5&line=12&file=/a.vue"),
        Ok(place("/a.vue", 12, 5)),
        "in any order"
    );
    assert_eq!(
        Place::from_url("refractor://open?file=/a.vue&col=7"),
        Ok(place("/a.vue", 1, 7)),
        "`col` is `column`"
    );
}

#[test]
fn the_file_form_ends_in_the_line_and_the_column_as_the_links_of_other_editors_do() {
    assert_eq!(
        Place::from_url("refractor://file/work/App.vue:12:5"),
        Ok(place("/work/App.vue", 12, 5))
    );
    assert_eq!(
        Place::from_url("refractor://file/work/App.vue:12"),
        Ok(place("/work/App.vue", 12, 1))
    );
    assert_eq!(
        Place::from_url("refractor://file/work/App.vue"),
        Ok(place("/work/App.vue", 1, 1))
    );
    assert_eq!(
        Place::from_url("refractor://file/work/a:b.vue:3:4"),
        Ok(place("/work/a:b.vue", 3, 4)),
        "only the numbers at the end are a place"
    );
    assert_eq!(
        Place::from_url("refractor://file/work/1:2:3:4"),
        Ok(place("/work/1:2", 3, 4)),
        "at most two"
    );
}

#[test]
fn what_is_encoded_is_decoded_and_a_plus_is_a_plus() {
    assert_eq!(
        Place::from_url("refractor://open?file=/my%20work/a%2Bb+c.vue&line=2"),
        Ok(place("/my work/a+b+c.vue", 2, 1))
    );
    assert_eq!(
        Place::from_url("refractor://file/caf%C3%A9/%E2%9C%93.vue:1:1"),
        Ok(place("/caf\u{e9}/\u{2713}.vue", 1, 1))
    );
    assert_eq!(
        Place::from_url("refractor://open?file=%2Fwork%2Fa.vue"),
        Ok(place("/work/a.vue", 1, 1)),
        "the slashes too"
    );
}

#[test]
fn a_fragment_is_not_part_of_the_place_and_the_scheme_may_be_in_any_case() {
    assert_eq!(
        Place::from_url("REFRACTOR://open?file=/a.vue&line=3#top"),
        Ok(place("/a.vue", 3, 1))
    );
    assert_eq!(
        Place::from_url("Refractor://file/a.vue:3#x"),
        Ok(place("/a.vue", 3, 1))
    );
}

#[test]
fn a_line_or_a_column_of_zero_is_the_first() {
    assert_eq!(
        Place::from_url("refractor://open?file=/a&line=0&column=0"),
        Ok(place("/a", 1, 1))
    );
    assert_eq!(
        Place::from_url("refractor://file/a:0:0"),
        Ok(place("/a", 1, 1))
    );
}

#[test]
fn what_is_not_a_place_says_why() {
    let bad = |url: &str| Place::from_url(url).expect_err(url);
    assert_eq!(bad("refractor://open"), Place::NO_FILE);
    assert_eq!(bad("refractor://open?line=3"), Place::NO_FILE);
    assert_eq!(bad("refractor://open?file="), Place::NO_FILE);
    assert_eq!(bad("refractor://file"), Place::NO_FILE);
    assert_eq!(bad("refractor://file/"), Place::NO_FILE);
    assert_eq!(
        bad("refractor://open?file=src/App.vue"),
        Place::NOT_ABSOLUTE
    );
    assert_eq!(bad("refractor://open?file=./App.vue"), Place::NOT_ABSOLUTE);
    assert_eq!(
        bad("refractor://open?file=/a.vue&line=x"),
        Place::NOT_A_NUMBER
    );
    assert_eq!(
        bad("refractor://open?file=/a.vue&line=-1"),
        Place::NOT_A_NUMBER
    );
    assert_eq!(
        bad("refractor://open?file=/a.vue&column="),
        Place::NOT_A_NUMBER
    );
    assert_eq!(
        bad("refractor://open?file=/a.vue&line=99999999999999999999999"),
        Place::NOT_A_NUMBER
    );
    assert_eq!(
        bad("refractor://open?file=/a%FF.vue"),
        Place::NOT_TEXT,
        "not UTF-8"
    );
    assert_eq!(
        bad("refractor://open?file=/a%2.vue"),
        Place::NOT_TEXT,
        "half of an escape"
    );
    assert_eq!(
        bad("refractor://open?file=/a%00.vue"),
        Place::NOT_TEXT,
        "a path has no NUL"
    );
    assert_eq!(
        bad("refractor://elsewhere?file=/a.vue"),
        Place::UNKNOWN_ACTION
    );
    assert_eq!(
        bad("refractor:open?file=/a.vue"),
        Place::UNKNOWN_ACTION,
        "no authority"
    );
}

#[test]
fn only_the_links_of_the_app_are_its_own() {
    assert!(Place::is_link("refractor://open?file=/a"));
    assert!(Place::is_link("Refractor://anything"));
    assert!(Place::is_link("refractor:"));
    assert!(!Place::is_link("refractors://open"));
    assert!(
        Place::is_link("vscode://file/a"),
        "the links of other editors are read too"
    );
    assert!(!Place::is_link("vscodes://file/a"));
    assert!(!Place::is_link("mailto:someone@example.com"));
    assert!(!Place::is_link("https://example.com/refractor://"));
    assert!(!Place::is_link(""));
}

#[test]
fn the_column_counts_utf16_units_from_one_as_the_tools_that_make_the_link_do() {
    // `a`, a two-byte letter, a three-byte one, a character outside the plane that takes two units, then `z`.
    let line = "a\u{e9}\u{4e2d}\u{1f600}z";
    let at = |column| Place::byte_column(line, column);
    assert_eq!(at(1), 0);
    assert_eq!(at(2), 1, "before the second character");
    assert_eq!(at(3), 3);
    assert_eq!(at(4), 6, "before the one of two units");
    assert_eq!(
        at(5),
        6,
        "inside of its two units: before it, never in the middle of its bytes"
    );
    assert_eq!(at(6), 10);
    assert_eq!(at(7), line.len(), "after the last");
    assert_eq!(at(99), line.len(), "past the end is the end");
    assert_eq!(at(0), 0);
    assert_eq!(Place::byte_column("", 5), 0, "an empty line");
}

#[test]
fn a_very_long_line_is_walked_only_as_far_as_the_column() {
    let line = "x".repeat(1_000_000);
    assert_eq!(Place::byte_column(&line, 3), 2);
    assert_eq!(Place::byte_column(&line, 2_000_000), line.len());
}

#[test]
fn the_links_of_the_editors_that_end_in_the_line_and_the_column_are_read() {
    for scheme in [
        "vscode",
        "vscode-insiders",
        "vscodium",
        "cursor",
        "windsurf",
        "zed",
        "VSCode",
    ] {
        assert_eq!(
            Place::from_url(&format!("{scheme}://file/work/App.vue:12:5")),
            Ok(place("/work/App.vue", 12, 5)),
            "{scheme}"
        );
    }
    assert_eq!(
        Place::from_url("vscode://file/work/App.vue%3A12%3A5"),
        Ok(place("/work/App.vue", 12, 5)),
        "the colons may be encoded, as `encodeURIComponent` makes them"
    );
    assert_eq!(
        Place::from_url("vscode://file/work/App.vue"),
        Ok(place("/work/App.vue", 1, 1))
    );
}

#[test]
fn the_links_of_the_editors_that_name_the_file_by_its_url_are_read() {
    let wanted = Ok(place("/work/my app/App.vue", 12, 5));
    for url in [
        "txmt://open?url=file:///work/my%20app/App.vue&line=12&column=5",
        "mvim://open?url=file:///work/my%20app/App.vue&line=12&column=5",
        "subl://open?url=file:///work/my%20app/App.vue&line=12&column=5",
        "emacs://open?url=file://localhost/work/my%20app/App.vue&line=12&column=5",
        "xcode://open?url=file:///work/my%20app/App.vue&line=12&column=5",
        "subl://open?url=file%3A%2F%2F%2Fwork%2Fmy%20app%2FApp.vue&line=12&column=5",
    ] {
        assert_eq!(Place::from_url(url), wanted, "{url}");
    }
    assert_eq!(
        Place::from_url("txmt://open?url=http://example.com/a.vue"),
        Err(Place::NOT_ABSOLUTE),
        "a URL that is not of a file is no place"
    );
}

#[test]
fn the_links_of_the_jetbrains_editors_and_atom_are_read() {
    let wanted = Ok(place("/work/App.vue", 12, 5));
    for url in [
        "idea://open?file=/work/App.vue&line=12&column=5",
        "phpstorm://open?file=%2Fwork%2FApp.vue&line=12&column=5",
        "webstorm://open?file=/work/App.vue&line=12&column=5",
        "rustrover://open?file=/work/App.vue&line=12&column=5",
        "atom://core/open/file?filename=/work/App.vue&line=12&column=5",
        "jetbrains://idea/navigate/reference?project=app&path=/work/App.vue:12:5",
        "jetbrains://web-storm/navigate/reference?project=app&path=%2Fwork%2FApp.vue%3A12%3A5",
    ] {
        assert_eq!(Place::from_url(url), wanted, "{url}");
    }
    assert_eq!(
        Place::from_url("jetbrains://idea/navigate/reference?project=app&path=src/App.vue:12:5"),
        Err(Place::NOT_ABSOLUTE),
        "a path of a project that is not named by its folder cannot be found"
    );
    assert_eq!(
        Place::from_url("jetbrains://idea/other?path=/a:1"),
        Err(Place::UNKNOWN_ACTION)
    );
    assert_eq!(
        Place::from_url("atom://core/open/url?filename=/a"),
        Err(Place::UNKNOWN_ACTION)
    );
}

#[test]
fn a_line_that_is_named_wins_over_one_at_the_end_of_the_path() {
    assert_eq!(
        Place::from_url("jetbrains://idea/navigate/reference?path=/a.vue:3:4&line=9"),
        Ok(place("/a.vue", 9, 4))
    );
}
