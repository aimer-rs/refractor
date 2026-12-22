use super::*;

/// `text` formatted at 100 columns, which formatting again does not change.
fn formatted(text: &str) -> String {
    formatted_at(text, 100)
}

fn formatted_at(text: &str, width: usize) -> String {
    let once = format_markdown(text, width).expect("it is formatted");
    assert_eq!(
        format_markdown(&once, width).as_deref(),
        Ok(once.as_str()),
        "formatting twice"
    );
    once
}

#[test]
fn a_table_is_padded_so_that_its_pipes_line_up_and_keeps_its_alignments() {
    assert_eq!(
        formatted("|a|b|c|\n|:--|:-:|--:|\n|long cell|x|1|\n| \\| |  | 22 |\n"),
        "| a         |  b  |   c |\n| :-------- | :-: | --: |\n| long cell |  x  |   1 |\n| \\|        |     |  22 |\n"
    );
    assert_eq!(
        formatted("a | b\n--|--\n1\n"),
        "| a   | b   |\n| --- | --- |\n| 1   |\n",
        "a short row stays short"
    );
    assert_eq!(
        formatted("a | b\n- | -\n1\n"),
        "a | b\n\n- | - 1\n",
        "what is under it is a list, not a table"
    );
}

#[test]
fn wide_and_combining_characters_take_the_columns_they_are_drawn_in() {
    assert_eq!(
        formatted("|a|b|\n|-|-|\n|漢字|e\u{301}|\n"),
        "| a    | b   |\n| ---- | --- |\n| 漢字 | e\u{301}   |\n"
    );
}

#[test]
fn blank_lines_are_one_around_blocks_and_the_text_ends_with_one_line_break() {
    assert_eq!(
        formatted(
            "\n\n# A\ntext  \n\n\n\nmore   \n## B\n```rs\nlet  x;  \n\n\n```\nafter\n---\n\n\n"
        ),
        "# A\n\ntext\n\nmore\n\n## B\n\n```rs\nlet  x;  \n\n\n```\n\n## after\n"
    );
    assert_eq!(
        formatted("text\n- a\n- b\n# H\n"),
        "text\n\n- a\n- b\n\n# H\n"
    );
}

#[test]
fn empty_single_line_and_unterminated_texts() {
    assert_eq!(formatted(""), "");
    assert_eq!(formatted("  \n\n"), "");
    assert_eq!(formatted("one"), "one\n");
    assert_eq!(formatted("```\nopen"), "```\nopen\n");
}

#[test]
fn crlf_line_breaks_and_a_byte_order_mark_are_kept() {
    assert_eq!(
        formatted("\u{feff}#  A\r\n* b\r\n"),
        "\u{feff}# A\r\n\r\n- b\r\n"
    );
}

#[test]
fn hard_breaks_are_kept() {
    assert_eq!(formatted("a    \nb\\\nc  \n"), "a  \nb\\\nc\n");
}

#[test]
fn bullets_are_dashes_ordered_lists_count_and_headings_use_hashes() {
    assert_eq!(
        formatted("*   a\n+ b\n"),
        "- a\n\n* b\n",
        "two lists stay two lists"
    );
    assert_eq!(formatted("* a\n* b\n    * c\n"), "- a\n- b\n  - c\n");
    assert_eq!(formatted("3. a\n3. b\n9) c\n"), "3. a\n4. b\n\n9) c\n");
    assert_eq!(
        formatted("Title\n=====\n\nSub\n---\n\n##   Closed   ##\n"),
        "# Title\n\n## Sub\n\n## Closed\n"
    );
}

#[test]
fn a_list_stays_tight_or_loose_and_its_contents_move_with_the_marker() {
    assert_eq!(formatted("- a\n\n\n- b\n"), "- a\n\n- b\n");
    assert_eq!(
        formatted("-   a\n\n    ```\n    code\n    ```\n-   b\n"),
        "- a\n\n  ```\n  code\n  ```\n- b\n"
    );
    let nine = "1. a\n".repeat(10);
    assert!(
        formatted(&format!("{nine}   ```\n   x\n   ```\n"))
            .ends_with("10. a\n    ```\n    x\n    ```\n")
    );
    assert_eq!(
        formatted("- [ ] todo\n- [x] done\n"),
        "- [ ] todo\n- [x] done\n"
    );
}

#[test]
fn long_paragraphs_are_wrapped_to_the_width_and_short_lines_are_joined() {
    assert_eq!(
        formatted_at("aaa bbb\nccc ddd eee\n", 11),
        "aaa bbb ccc\nddd eee\n"
    );
    assert_eq!(
        formatted_at("- aaa bbb ccc ddd\n", 11),
        "- aaa bbb\n  ccc ddd\n"
    );
    assert_eq!(
        formatted_at("> aaa bbb ccc ddd\nlazy\n", 11),
        "> aaa bbb\n> ccc ddd\n> lazy\n"
    );
    let long = "x".repeat(8192);
    assert_eq!(
        formatted_at(&format!("a {long} b\n"), 20),
        format!("a\n{long}\nb\n")
    );
}

#[test]
fn code_spans_links_and_tags_are_not_broken() {
    assert_eq!(
        formatted_at(
            "see `a  b c d` and [some long words](http://x.y \"a title\") <span class=\"a b\">\n",
            12
        ),
        "see\n`a  b c d`\nand\n[some long words](http://x.y \"a title\")\n<span class=\"a b\">\n"
    );
}

#[test]
fn wrapping_does_not_start_a_line_with_what_would_start_a_block() {
    for word in [
        "-", "+", "*", "#", "##", "1.", "1)", ">", ">x", "===", "---", "```", "~~~", "<div>",
        "|--|",
    ] {
        let text = format!("aaaa {word} bbbb\n");
        let out = formatted_at(&text, 5);
        assert!(
            out.lines()
                .skip(1)
                .all(|line| !line.starts_with(word)),
            "{word:?} starts a line in {out:?}"
        );
    }
}

#[test]
fn what_is_not_prose_is_copied_as_it_is() {
    for text in [
        "---\ntitle:  x\nlist:\n*  a\n---\n\n# A\n",
        "    indented  code\n    * not a list\n",
        "<!-- a comment\n*  kept  -->\n",
        "<div align=\"center\">\n  <img src=\"a.png\">\n</div>\n",
        "[a]: http://x.y  \"t\"\n[b]: http://z.w\n",
        "$$\na  +  b\n$$\n",
        "text[^1]\n\n[^1]: a    note\n    goes   on\n",
    ] {
        assert_eq!(formatted(text), text);
    }
    assert_eq!(
        formatted_at("> [!NOTE]\n> a\n> b\n", 80),
        "> [!NOTE]\n> a b\n"
    );
    assert_eq!(formatted(":::tip\na\nb\n:::\n"), ":::tip\na b\n:::\n");
}

#[test]
fn a_definition_with_a_title_of_several_lines_is_copied_whole() {
    let text = "[a] and [b]\n\n[a]: http://x.y \"a long\n  title\n  (here).\"\n[b]: http://z.w\n\n[c]: http://c.d\n  'one\n  two'\n";
    assert_eq!(formatted(text), text);
}

#[test]
fn line_breaks_in_code_spans_and_image_texts_become_spaces() {
    assert_eq!(
        formatted("a `b\n  c` ![d\ne](f.png)\n"),
        "a `b c` ![d e](f.png)\n"
    );
    assert_eq!(
        formatted("> [!NOTE]  \n> a\n"),
        "> [!NOTE]  \n> a\n",
        "a break after the mark of an alert stays"
    );
}

#[test]
fn spaces_that_are_not_ascii_are_text() {
    for text in [
        "\u{a0}a\u{a0}\n",
        "a\n\n\u{3000}\n\nb\n",
        "# a\u{a0}\n",
        "- \u{a0}a\u{a0}\n",
    ] {
        assert_eq!(formatted(text), text, "{text:?}");
    }
}

#[test]
fn a_line_of_spaces_in_the_code_of_an_item_keeps_the_spaces_past_the_indent() {
    let text = "- ```\n  a\n    \n\n  b\n  ```\n";
    assert_eq!(formatted(text), text);
}

#[test]
fn wrapping_does_not_leave_alone_on_the_first_line_what_would_be_a_block_there() {
    for (text, wrapped) in [
        ("<a-b/> some words\n", "<a-b/> some\nwords\n"),
        ("*** some words\n", "*** some\nwords\n"),
        ("- [ ] some words\n", "- [ ] some\n  words\n"),
        ("- [x] some words\n", "- [x] some\n  words\n"),
    ] {
        assert_eq!(formatted_at(text, 4), wrapped);
    }
}

#[test]
fn a_table_right_under_an_item_or_a_quote_is_not_one_and_the_reason_says_what_to_do() {
    for text in ["- four\n|a|b|\n|-|-|\n", "> q\n|a|b|\n|-|-|\n"] {
        assert_eq!(
            format_markdown(text, 100).unwrap_err(),
            "put a blank line before the table `|a|b|`: without one it is part of the text above it",
            "{text:?}"
        );
    }
}

#[test]
fn what_cannot_be_checked_is_left_alone_with_a_reason() {
    let reason = format_markdown("<script>x</script>\n\n*  a\n", 100).unwrap_err();
    assert!(reason.contains("script"), "{reason}");
}
