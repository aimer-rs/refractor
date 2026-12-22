//! Formatting Markdown (CommonMark with the tables, footnotes and task lists of GitHub).
//!
//! The shape of a file is changed and not what it says: paragraphs are wrapped to a width, bullets are `-`, ordered lists
//! count up from their first number, headings are written with `#`, tables are padded, and blocks have one blank line between
//! them. Code, HTML, front matter, math and definitions are copied as they are.
//!
//! The result is read again by the parser the preview uses, and is given back only when it says what the text said. A text
//! that this formatter reads wrongly is therefore refused, not changed.

mod blocks;
mod prose;
mod syntax;
mod table;
mod verify;

/// Formats `text`, wrapping paragraphs at `line_width` columns. Its line breaks (those of its first line) and a byte order
/// mark are kept, and what is not empty ends with one line break.
///
/// It reads the whole text, so it is for a thread that nothing waits on.
///
/// # Errors
///
/// Says why when the text cannot be checked (HTML that cannot be shown, such as `<script>`), is nested too deeply, or would
/// not say the same once formatted.
///
/// ```
/// # use refractor_docs::markdown_format::format_markdown;
/// assert_eq!(format_markdown("*  a\n*  b", 80).unwrap(), "- a\n- b\n");
/// ```
pub fn format_markdown(text: &str, line_width: usize) -> Result<String, String> {
    let (mark, text) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    let crlf = text
        .find('\n')
        .is_some_and(|end| text[..end].ends_with('\r'));
    let lines: Vec<&str> = text.lines().collect();
    let (front, body) = lines.split_at(front_matter_len(&lines));

    let formatted = blocks::format(body, line_width)?;
    verify::same_content(&body.join("\n"), &formatted.join("\n"))?;

    let mut out: Vec<&str> = front.to_vec();
    if !front.is_empty() && !formatted.is_empty() {
        out.push("");
    }
    out.extend(formatted.iter().map(String::as_str));
    let newline = if crlf { "\r\n" } else { "\n" };
    let mut result = String::with_capacity(text.len() + mark.len() + newline.len());
    result.push_str(mark);
    for line in out {
        result.push_str(line);
        result.push_str(newline);
    }
    Ok(result)
}

/// How many lines at the start are the front matter: from a line of `---` or `+++` to the next one like it.
fn front_matter_len(lines: &[&str]) -> usize {
    let Some(fence @ ("---" | "+++")) = lines.first().map(|line| line.trim_end()) else {
        return 0;
    };
    // A rule at the start of a file is followed by a blank line; front matter is not.
    if lines
        .get(1)
        .is_none_or(|line| line.trim().is_empty())
    {
        return 0;
    }
    lines[1..]
        .iter()
        .position(|line| line.trim_end() == fence)
        .map_or(0, |at| at + 2)
}

#[cfg(test)]
#[path = "tests/markdown_format.rs"]
mod tests;
