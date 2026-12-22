//! The cards of the keywords as the standard library writes them: its `keyword_docs.rs` is written for rustdoc, with links by name,
//! lines of an example that are hidden, and notes at the foot. Each is made into Markdown that stands alone.

use std::collections::HashMap;

#[cfg(test)]
#[path = "../tests/keywords_standard.rs"]
mod tests;

/// The documentation that the standard library has for its keywords, made into cards.
#[derive(Debug, Default)]
pub struct StdDocs {
    cards: HashMap<String, String>,
}

impl StdDocs {
    /// The cards of the keywords that `source`, the `keyword_docs.rs` of the standard library, documents. A keyword that has no words
    /// has no card, and text that is not that file has none at all.
    pub fn parse(source: &str) -> Self {
        let mut cards = HashMap::new();
        let mut lines = source.lines().peekable();
        while let Some(line) = lines.next() {
            let Some(word) = keyword_of(line) else {
                continue;
            };
            // The words are the `///` lines that follow, with the plain comments between them skipped, up to the item they are of.
            let mut doc = Vec::new();
            while let Some(next) = lines.peek() {
                let next = next.trim_start();
                if let Some(text) = next.strip_prefix("///") {
                    doc.push(text.strip_prefix(' ').unwrap_or(text));
                } else if !next.starts_with("//") {
                    break;
                }
                lines.next();
            }
            if doc.iter().all(|line| line.trim().is_empty()) {
                continue;
            }
            cards.insert(
                word.to_owned(),
                format!(
                    "```rust\n{} {word}\n```\n\n{}",
                    super::HEADING,
                    markdown(&doc)
                ),
            );
        }
        Self { cards }
    }

    /// The card of the keyword `word`, in Markdown.
    pub fn get(&self, word: &str) -> Option<&str> {
        self.cards.get(word).map(String::as_str)
    }

    /// How many cards there are.
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }
}

/// The keyword that the line `#[doc(keyword = "fn")]` is for.
fn keyword_of(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("#[doc(keyword = \"")?
        .strip_suffix("\")]")
}

/// The lines of a doc comment as Markdown that stands alone.
fn markdown(doc: &[&str]) -> String {
    // A link may be told its place on the line after its name, `[name]:` and then the place: that is the one line it is elsewhere.
    let mut joined: Vec<String> = Vec::with_capacity(doc.len());
    let mut fenced = false;
    let mut lines = doc.iter().peekable();
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let trimmed = line.trim();
        let name_only = !fenced
            && trimmed.starts_with('[')
            && !trimmed.starts_with("[^")
            && trimmed.ends_with("]:");
        match lines.peek() {
            Some(place) if name_only && !place.trim().is_empty() => {
                joined.push(format!("{trimmed} {}", place.trim()));
                lines.next();
            }
            _ => joined.push((*line).to_owned()),
        }
    }
    let doc: Vec<&str> = joined.iter().map(String::as_str).collect();
    let doc = doc.as_slice();
    // What the links by name are: `[name]: where` at the foot of the text, outside of an example.
    let mut targets: HashMap<String, &str> = HashMap::new();
    let mut open = false;
    for line in doc {
        if line.trim_start().starts_with("```") {
            open = !open;
        } else if !open && let Some((label, target)) = definition(line) {
            targets.insert(name_key(label), target);
        }
    }

    let mut out: Vec<String> = Vec::new();
    // The lines of the text that is not an example, which are made over together: a link may run over a line.
    let mut prose: Vec<String> = Vec::new();
    let mut code: Option<bool> = None;
    let flush = |prose: &mut Vec<String>, out: &mut Vec<String>| {
        if !prose.is_empty() {
            out.push(links(&prose.join("\n"), &targets));
            prose.clear();
        }
    };
    for line in doc {
        let trimmed = line.trim_start();
        if let Some(rust) = code {
            if trimmed.starts_with("```") {
                code = None;
                out.push((*line).to_owned());
            } else if rust && (trimmed == "#" || trimmed.starts_with("# ")) {
                // Hidden in the page of the library: it is there for the example to compile.
            } else if rust && trimmed.starts_with("##") {
                out.push(line.replacen("##", "#", 1));
            } else {
                out.push((*line).to_owned());
            }
        } else if let Some(info) = trimmed.strip_prefix("```") {
            flush(&mut prose, &mut out);
            let language = language_of(info);
            code = Some(language == "rust");
            let indent = &line[..line.len() - trimmed.len()];
            out.push(format!("{indent}```{language}"));
        } else if definition(line).is_some() {
            // A link by name, which is told where it goes at the foot of the text.
        } else if let Some(note) = trimmed
            .strip_prefix("[^")
            .and_then(|rest| rest.split_once("]: "))
        {
            prose.push(format!("*Note:* {}", note.1));
        } else {
            prose.push((*line).to_owned());
        }
    }
    flush(&mut prose, &mut out);
    out.join("\n").trim().to_owned()
}

/// The name and the place of the link that the line `[name]: place` tells of. A note, `[^name]: words`, is not one.
fn definition(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (label, rest) = rest.split_once("]:")?;
    if label.starts_with('^') || label.is_empty() {
        return None;
    }
    Some((label, rest.split_whitespace().next()?))
}

/// What a link is called, as it is matched: without the case, and with any run of white space, a line break among it, as one space.
fn name_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// What a block of code is, given what follows its three backticks: a block of the library is Rust unless it says another language, and
/// what it says besides, such as `compile_fail` or `edition2018`, is for the tests of the library.
fn language_of(info: &str) -> &str {
    let mut words = info
        .split([',', ' '])
        .filter(|word| !word.is_empty());
    let Some(first) = words.next() else {
        return "rust";
    };
    let is_for_tests = |word: &str| {
        matches!(
            word,
            "rust"
                | "ignore"
                | "no_run"
                | "compile_fail"
                | "should_panic"
                | "test_harness"
                | "standalone_crate"
        ) || word.starts_with("ignore-")
            || word.starts_with("edition")
            || (word.starts_with('E')
                && word[1..]
                    .bytes()
                    .all(|byte| byte.is_ascii_digit()))
    };
    if is_for_tests(first) && words.all(is_for_tests) {
        "rust"
    } else {
        first
    }
}

/// `text` with its links made ones that a card can follow: a link to the documentation of the library, which is a page of it, is the
/// words of the link, and one to the Rust book or the Reference is to the page on the web. A mark that points to a note is taken out.
fn links(text: &str, targets: &HashMap<String, &str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let step = match rest.as_bytes()[0] {
            b'`' => code_span(rest),
            b'[' => link(rest, targets).map(|(made, used)| {
                out.push_str(&made);
                used
            }),
            _ => None,
        };
        match step {
            Some(used) if rest.as_bytes()[0] == b'[' => at += used,
            Some(used) => {
                out.push_str(&rest[..used]);
                at += used;
            }
            None => {
                let width = rest.chars().next().map_or(1, char::len_utf8);
                out.push_str(&rest[..width]);
                at += width;
            }
        }
    }
    out
}

/// The length of the code span that `text` begins with, which is as long as the backticks that close it are as many as the ones that
/// open it. A run of backticks that is not closed is a span of its own length, and its words are not code.
fn code_span(text: &str) -> Option<usize> {
    let ticks = text
        .bytes()
        .take_while(|byte| *byte == b'`')
        .count();
    let mut at = ticks;
    while at < text.len() {
        if text.as_bytes()[at] == b'`' {
            let run = text[at..]
                .bytes()
                .take_while(|byte| *byte == b'`')
                .count();
            if run == ticks {
                return Some(at + run);
            }
            at += run;
        } else {
            at += 1;
        }
    }
    Some(ticks)
}

/// What the link that `text` begins with is, and how much of `text` it is: `None` where `text` does not begin with one, such as a link
/// with its place beside it, `[words](place)`, which is left as it is, or `[words]` with no place that it was told of.
fn link(text: &str, targets: &HashMap<String, &str>) -> Option<(String, usize)> {
    let close = matching_bracket(text)?;
    let label = &text[1..close];
    let after = &text[close + 1..];
    if label.starts_with('^') {
        return Some((String::new(), close + 1));
    }
    if let Some(place) = after.strip_prefix('(') {
        // The place is beside the words, and is told as the others are: a link to the web as it is.
        let end = place.find(')')?;
        return Some((place_of(label, &place[..end]), close + 1 + end + 2));
    }
    let (name, used, named) = match after.strip_prefix('[') {
        Some(inner) => {
            let end = inner.find(']')?;
            let name = if end == 0 { label } else { &inner[..end] };
            (name, close + 1 + end + 2, true)
        }
        None => (label, close + 1, false),
    };
    let target = targets.get(&name_key(name)).copied();
    if target.is_none() && !named && !label.starts_with('`') {
        return None;
    }
    Some((
        target.map_or_else(|| label.to_owned(), |target| place_of(label, target)),
        used,
    ))
}

/// The link with the words `label` that goes to `target`: to the web, it is a link; to a page of the documentation of Rust, which the
/// sources write as `../book/` and the like, it is the same page on the web; and to a page of the library, which a card does not have,
/// it is the words alone. A place in this text, `#part`, is as it is.
fn place_of(label: &str, target: &str) -> String {
    if target.starts_with("http") || target.starts_with('#') {
        format!("[{label}]({target})")
    } else if target.starts_with("../") {
        format!(
            "[{label}](https://doc.rust-lang.org/{})",
            target.trim_start_matches("../")
        )
    } else {
        label.to_owned()
    }
}

/// Where the `]` that closes the `[` that `text` begins with is, past the code that is in between and the brackets that are in pairs.
/// `None` where there is none before a blank line, which is the end of a paragraph.
fn matching_bracket(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        match rest.as_bytes()[0] {
            b'`' => at += code_span(rest)?,
            b'[' => {
                depth += 1;
                at += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
                at += 1;
            }
            b'\n' if rest.starts_with("\n\n") => return None,
            _ => at += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    None
}
