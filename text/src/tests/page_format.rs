use super::*;

#[test]
fn a_comment_at_the_end_of_a_script_is_as_deep_as_the_code_and_no_blank_line_is_left_after_it() {
    let page = "<body>\n    <script>\n        const n = 42; // count\n    // console.log(n);\n\n    </script>\n</body>\n";
    let tidied = "<body>\n    <script>\n        const n = 42; // count\n        // console.log(n);\n    </script>\n</body>\n";
    assert_eq!(PageFormat::tidied(page, 4).as_deref(), Some(tidied));
    assert_eq!(PageFormat::tidied(tidied, 4), None, "it is done once");
}

#[test]
fn a_gap_before_the_comment_is_one_line_and_every_script_is_done() {
    let page = "<script>\n  a()\n\n\n/* \u{e9} */\n// b\n</script>\n<script>\n  c()\n\n</script>";
    assert_eq!(
        PageFormat::tidied(page, 2).as_deref(),
        Some("<script>\n  a()\n\n  /* \u{e9} */\n  // b\n</script>\n<script>\n  c()\n</script>")
    );
    let page = "<script>\r\n  a()\r\n// b\r\n\r\n</script>";
    assert_eq!(PageFormat::tidied(page, 2).as_deref(), Some("<script>\r\n  a()\r\n  // b\r\n</script>"));
}

#[test]
fn what_is_not_the_end_of_a_script_is_left_as_it_is() {
    for page in [
        "",
        "<p>// a\n\n</p>",
        "<script></script>",
        "<script>\n\n</script>",
        "<script>a() // b</script>",
        "<script src=\"a.js\"></script>",
        "<script>\n// a\n  b(`\n\n// c\n`)\n</script>",
        "<script>\n  a()\n  /*\n// b\n  */\n</script>",
        "<style>\n/* a */\n\n</style>",
        "<!-- <script>\n// a\n\n</script> -->",
    ] {
        assert_eq!(PageFormat::tidied(page, 4), None, "{page:?}");
    }
}
