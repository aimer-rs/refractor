//! What the formatter of a page leaves undone: the end of a script. It gives a comment the indent of the code after it, and one that
//! has none after it the indent of the tag, and it keeps the blank lines before the closing tag.

use std::ops::Range;

use crate::completion::script_texts;

/// The rules of the end of a script.
pub struct PageFormat;

impl PageFormat {
    /// `page`, which is formatted with levels of `spaces`, with the ends of its scripts formatted too. `None` where they are already.
    pub fn tidied(page: &str, spaces: usize) -> Option<String> {
        let edits: Vec<(Range<usize>, String)> = script_texts(page)
            .into_iter()
            .filter_map(|script| {
                let line = page[..script.start].rfind('\n').map_or(0, |at| at + 1);
                let blanks = page[line..].len() - page[line..].trim_start_matches([' ', '\t']).len();
                let indent = format!("{}{}", &page[line..line + blanks], " ".repeat(spaces));
                let ended = Self::ended(&page[script.clone()], &indent)?;
                Some((script, ended))
            })
            .collect();
        if edits.is_empty() {
            return None;
        }
        let mut out = page.to_owned();
        for (range, text) in edits.into_iter().rev() {
            out.replace_range(range, &text);
        }
        Some(out)
    }

    /// The text of a script with the comments at its end at `indent`, one blank line at most before each, and none after the last.
    /// Only lines that are nothing but a comment, after the last of the code, are touched. `None` where there is nothing to do.
    fn ended(script: &str, indent: &str) -> Option<String> {
        // The first line is that of the start tag, and the last is the blanks before the closing one.
        let lines: Vec<&str> = script.split('\n').collect();
        let (last, body) = lines.split_last()?;
        if !last.trim().is_empty() || script.trim().is_empty() {
            return None;
        }
        let mut code = body.len();
        while code > 1 && (body[code - 1].trim().is_empty() || Self::is_comment(body[code - 1])) {
            code -= 1;
        }
        let mut kept: Vec<String> = body[..code].iter().map(|line| (*line).to_owned()).collect();
        let mut gap = None;
        for line in &body[code..] {
            if line.trim().is_empty() {
                gap = gap.or(Some(line.trim_matches([' ', '\t'])));
                continue;
            }
            kept.extend(gap.take().map(str::to_owned));
            kept.push(format!("{indent}{}", line.trim_start()));
        }
        kept.push((*last).to_owned());
        let ended = kept.join("\n");
        (ended != script).then_some(ended)
    }

    /// Whether `line` is a comment that begins and ends on it, and nothing else.
    fn is_comment(line: &str) -> bool {
        let line = line.trim();
        line.starts_with("//")
            || line
                .strip_prefix("/*")
                .and_then(|rest| rest.strip_suffix("*/"))
                .is_some_and(|inside| !inside.contains("*/"))
    }
}

#[cfg(test)]
#[path = "tests/page_format.rs"]
mod tests;
