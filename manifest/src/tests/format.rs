use super::*;

/// What `text` is formatted to with an indent of four, checked to stay as it is when formatted again.
fn formatted(text: &str) -> String {
    let once = format_toml(text, 4).unwrap_or_else(|why| panic!("{why}: {text:?}"));
    assert_eq!(
        format_toml(&once, 4).as_deref(),
        Ok(once.as_str()),
        "formatting again changes nothing"
    );
    once
}

#[test]
fn spacing_and_the_lines_of_arrays_are_put_right() {
    let text = "[dependencies]\nserde={version=\"1\",features=[\"derive\"]}   \nmembers = [\n\"base\",   # shared\n  \"lsp\"\n]\n";
    assert_eq!(
        formatted(text),
        "[dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nmembers = [\n    \"base\",   # shared\n    \"lsp\",\n]\n"
    );
}

#[test]
fn spaces_in_and_between_brackets_commas_and_equals_signs_are_made_the_same() {
    for (text, want) in [
        ("a=1", "a = 1\n"),
        ("k   =\t\"v\"", "k = \"v\"\n"),
        ("a = [ 1 ,2,3 ]", "a = [1, 2, 3]\n"),
        ("a = [1, 2,]", "a = [1, 2,]\n"),
        (
            "t = {a=1 , b = { }, c=[ ]}",
            "t = { a = 1, b = {}, c = [] }\n",
        ),
        ("a = [ [1], [ 2 ] ]", "a = [[1], [2]]\n"),
        (
            "[ package ]\n[[ bin ]]\n[ target.'cfg(unix)'.dependencies ]",
            "[package]\n[[bin]]\n[target.'cfg(unix)'.dependencies]\n",
        ),
    ] {
        assert_eq!(formatted(text), want, "{text:?}");
    }
}

#[test]
fn an_array_on_several_lines_has_one_value_to_a_line() {
    for (text, want) in [
        (
            "members = [\"central\",\n    \"first\", \"mainbin\",\n    \"second\"\n    , \"third\"]\n",
            "members = [\n    \"central\",\n    \"first\",\n    \"mainbin\",\n    \"second\",\n    \"third\",\n]\n",
        ),
        ("a = [1, 2,\n3]", "a = [\n    1,\n    2,\n    3,\n]\n"),
        (
            "aimer = { workspace = true, features = [\n\"svg\",\n\"icons\"\n] }",
            "aimer = { workspace = true, features = [\n    \"svg\",\n    \"icons\",\n] }\n",
        ),
        (
            "a = [\n[\n1\n],\n[2, 3]\n]",
            "a = [\n    [\n        1,\n    ],\n    [2, 3],\n]\n",
        ),
        ("a = [[\n1\n]]", "a = [\n    [\n        1,\n    ],\n]\n"),
        (
            "a = [{x=1,y=2},\n{x=3}]",
            "a = [\n    { x = 1, y = 2 },\n    { x = 3 },\n]\n",
        ),
        ("a = [\n# none yet\n]", "a = [\n    # none yet\n]\n"),
        (
            "a = [\n1 # last\n# after\n]",
            "a = [\n    1, # last\n    # after\n]\n",
        ),
        (
            "a = [ # why\n1 # one\n, 2 # two\n,\n]",
            "a = [ # why\n    1, # one\n    2, # two\n]\n",
        ),
        ("a = [\n1,\n\n2,\n]", "a = [\n    1,\n\n    2,\n]\n"),
    ] {
        assert_eq!(formatted(text), want, "{text:?}");
    }
    assert_eq!(
        format_toml("a = [\n1\n]", 2).as_deref(),
        Ok("a = [\n  1,\n]\n")
    );
}

#[test]
fn blank_lines_trailing_spaces_and_the_indent_of_keys_are_tidied() {
    assert_eq!(
        formatted("\n\n  [a]   \n\tb = 1\t\n\n\n\n    # about c  \n  c = 2\n\n\n"),
        "[a]\nb = 1\n\n# about c\nc = 2\n"
    );
}

/// Lines of the manifest of the framework, whose way of splitting is the one that is followed.
#[test]
fn an_array_on_a_line_wider_than_eighty_columns_is_split_one_value_to_a_line() {
    for (text, want) in [
        (
            "aimer_cupid = { path = \"graphic/cupid\", default-features = false, features = [\"apple-core-text\", \"native\"] }",
            "aimer_cupid = { path = \"graphic/cupid\", default-features = false, features = [\n    \"apple-core-text\",\n    \"native\",\n] }\n",
        ),
        (
            "apple-core-text = [\"aimer_cupid/apple-core-text\", \"aimer_canvas/apple-core-text\", \"aimer_text/apple-core-text\"]",
            "apple-core-text = [\n    \"aimer_cupid/apple-core-text\",\n    \"aimer_canvas/apple-core-text\",\n    \"aimer_text/apple-core-text\",\n]\n",
        ),
        (
            "two-face = { version = \"0.5.2\", default-features = false, features = [\"syntect-fancy\",] } # why",
            "two-face = { version = \"0.5.2\", default-features = false, features = [\n    \"syntect-fancy\",\n] } # why\n",
        ),
    ] {
        assert_eq!(formatted(text), want, "{text:?}");
    }
    // As the manifest has it: 77 columns on one line.
    let ureq =
        "ureq = { version = \"3.5.0\", default-features = false, features = [\"rustls\"] }\n";
    assert_eq!(formatted(ureq), ureq);
}

#[test]
fn the_width_is_that_of_what_is_written_without_the_comment_and_only_arrays_are_split() {
    // 80 columns stay and 81 do not, a character of several bytes being one.
    let line = |length: usize| format!("a = [\"{}\"]", "é".repeat(length - "a = [\"\"]".len()));
    assert_eq!(formatted(&line(80)), format!("{}\n", line(80)));
    assert_eq!(formatted(&line(81)).lines().count(), 3);
    for text in [
        format!("a = [1, 2] # {}\n", "x".repeat(100)),
        format!(
            "[target.'cfg(all(unix, {}))'.dependencies]\n",
            "x".repeat(80)
        ),
        format!("[[bin.{}]]\n", "x".repeat(80)),
        format!("t = {{ a = \"{}\", b = [] }}\n", "x".repeat(80)),
    ] {
        assert_eq!(formatted(&text), text);
    }
}

#[test]
fn what_is_still_too_wide_once_split_is_split_again_and_the_line_endings_are_kept() {
    let long = "x".repeat(70);
    assert_eq!(
        formatted(&format!("b = 1\r\na = [[\"{long}\", 2], [3]]\r\n")),
        format!(
            "b = 1\r\na = [\r\n    [\r\n        \"{long}\",\r\n        2,\r\n    ],\r\n    [3],\r\n]\r\n"
        )
    );
}

#[test]
fn what_is_in_strings_comments_values_and_keys_is_not_touched() {
    let text = "a = \"x = [ 1,2 ] # no\"   # yes,  [ really ]\nb = '{ , }'\n\"c = d\" . e = 1979-05-27 07:32:00\nf=\"\"\"\n  keep   \n\n\n\n[ this ]  \"\"\" # end\ng='''\n a  =  1 '''\nh = \"q\\\"=\"\ni = \"\"\"two\"\"\"\"\"\nj = nan\n";
    assert_eq!(
        formatted(text),
        "a = \"x = [ 1,2 ] # no\"   # yes,  [ really ]\nb = '{ , }'\n\"c = d\" . e = 1979-05-27 07:32:00\nf = \"\"\"\n  keep   \n\n\n\n[ this ]  \"\"\" # end\ng = '''\n a  =  1 '''\nh = \"q\\\"=\"\ni = \"\"\"two\"\"\"\"\"\nj = nan\n"
    );
}

#[test]
fn equals_signs_that_are_lined_up_stay_lined_up() {
    assert_eq!(
        formatted("name    =\"a\"\nversion =\"1\"\n\nalone    = 2\nb   = 3\n"),
        "name    = \"a\"\nversion = \"1\"\nalone = 2\nb = 3\n"
    );
}

#[test]
fn line_endings_the_byte_order_mark_and_every_kind_of_text_are_kept() {
    assert_eq!(
        formatted("a=1\r\n\r\n\r\n\r\n[b]\r\nc=[\r\n2]"),
        "a = 1\r\n\r\n[b]\r\nc = [\r\n    2,\r\n]\r\n"
    );
    assert_eq!(
        formatted("a=\"\"\"x\r\ny\"\"\"\n"),
        "a = \"\"\"x\r\ny\"\"\"\n"
    );
    assert_eq!(
        formatted("\u{feff}a=\"é 🦀 e\u{301}\"  # ü"),
        "\u{feff}a = \"é 🦀 e\u{301}\"  # ü\n"
    );
    let long = "x".repeat(100_000);
    assert_eq!(
        formatted(&format!("k=\"{long}\"")),
        format!("k = \"{long}\"\n")
    );
    for blank in ["", "\n", " \r\n\t\r\n", "\u{feff}"] {
        assert_eq!(
            formatted(blank),
            blank,
            "there is nothing to format: {blank:?}"
        );
    }
    assert_eq!(formatted("# only a comment"), "# only a comment\n");
}

#[test]
fn text_that_is_not_toml_is_refused_with_where_it_goes_wrong() {
    let why = format_toml("a = \"é\"\nb =\n", 4).unwrap_err();
    assert!(
        why.starts_with("invalid TOML at line 2, column 4: "),
        "{why}"
    );
    let why = format_toml("é = 1", 4).unwrap_err();
    assert!(
        why.starts_with("invalid TOML at line 1, column 1: "),
        "{why}"
    );
    assert!(
        format_toml("a = 1\na = 2\n", 4).is_err(),
        "a key given twice"
    );
    assert!(format_toml("a=\"open", 4).is_err());
    let deep = format!("a={}{}\n", "[".repeat(100_000), "]".repeat(100_000));
    assert!(
        format_toml(&deep, 4).is_err(),
        "an error, and not a stack that runs out"
    );
}

#[test]
fn the_manifests_of_this_repository_mean_the_same_after_formatting() {
    for text in [
        include_str!("../../../Cargo.toml"),
        include_str!("../../../Aimer.toml"),
        include_str!("../../Cargo.toml"),
        include_str!("../../../ui/Cargo.toml"),
    ] {
        let done = formatted(text);
        let read = |text: &str| toml::from_str::<toml::Table>(text).expect("a manifest");
        assert_eq!(read(&done), read(text));
    }
}

#[test]
fn there_is_no_blank_line_between_the_keys_of_a_table_or_under_its_header() {
    assert_eq!(
        formatted(
            "[package]\nname = \"mainbin\"\n\nversion = \"0.1.0\"\n\n\nedition = \"2024\"\n\n[dependencies]\n\ncentral = { workspace = true }\n"
        ),
        "[package]\nname = \"mainbin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ncentral = { workspace = true }\n"
    );
    assert_eq!(
        formatted("a = 1\r\n\r\nb = [\r\n    1,\r\n]\r\n\r\nc = 2"),
        "a = 1\r\nb = [\r\n    1,\r\n]\r\nc = 2\r\n"
    );
    assert_eq!(
        formatted("[a]\n\n# about b\nb = 1"),
        "[a]\n# about b\nb = 1\n"
    );
}

#[test]
fn a_blank_line_stays_before_a_header_beside_a_comment_and_inside_an_array() {
    for text in [
        "a = 1\n\n[b]\nc = 1\n\n[[d]]\n",
        "[empty]\n\n[next]\n",
        "[a]\nb = 1\n\n# the second group\nc = 2\n",
        "# about the file\n\nresolver = \"2\"\n",
        "m = [\n    \"a\",\n\n    \"b\",\n\n    [\n        1,\n    ],\n]\n",
        "s = \"\"\"\n\n[x]\n\n\"\"\"\nt = 1\n",
    ] {
        assert_eq!(formatted(text), text);
    }
}
