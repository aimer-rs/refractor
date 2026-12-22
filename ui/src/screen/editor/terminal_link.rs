//! Detects and resolves clickable file paths (with optional `:line` and `:line:col`) in terminal
//! output rows so `Cmd+Click` (or `Ctrl+Click`) and macOS Force Click navigate straight to the file
//! and location in the editor.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use saltty::terminal::{Row, TermColor};

/// A resolved file path link found on a terminal row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TerminalFileLink {
    /// Resolved path on disk pointing to an existing regular file.
    pub path: PathBuf,
    /// 1-based line number, if present (e.g. `100` in `src/main.rs:100:10`).
    pub line: Option<usize>,
    /// 1-based column number, if present (e.g. `10` in `src/main.rs:100:10`).
    pub column: Option<usize>,
    /// Inclusive-start terminal cell column of the matched link.
    pub col_start: usize,
    /// Exclusive-end terminal cell column of the matched link.
    pub col_end: usize,
}

/// A visible decorated link on a terminal row, ready for painting and hit-testing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VisibleTerminalLink {
    pub vis_row: usize,
    pub link: TerminalFileLink,
    /// Exact text of the link cells (`col_start..col_end`) for pixel-aligned recoloring.
    pub text: String,
    /// Whether every cell in `col_start..col_end` uses the default terminal background.
    pub default_bg: bool,
}

/// Parses an OSC 7 working-directory string (either a `file://host/path` URI or a plain path) into
/// a local `PathBuf`.
pub(super) fn parse_osc7_cwd(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let slash = rest.find('/')?;
        let decoded = percent_decode(&rest[slash..])?;
        return Some(PathBuf::from(decoded));
    }
    Some(PathBuf::from(trimmed))
}

/// Scans an entire terminal row and returns all resolved file-path links on it, reusing `cache`
/// across rows/frames to avoid redundant filesystem checks.
pub(super) fn links_in_row(
    row: &Row,
    vis_row: usize,
    cwd: Option<&Path>,
    workspace_root: &Path,
    cache: &mut HashMap<(Option<PathBuf>, String), Option<PathBuf>>,
) -> Vec<VisibleTerminalLink> {
    let cells = row.cells();
    let mut out = Vec::new();
    let mut idx = 0;
    while idx < cells.len() {
        if cells[idx].style.flags.is_wide_spacer() || is_token_break(cells[idx].c) {
            idx += 1;
            continue;
        }
        let tok_start = idx;
        while idx < cells.len() {
            if cells[idx].style.flags.is_wide_spacer() {
                idx += 1;
                continue;
            }
            if is_token_break(cells[idx].c) {
                break;
            }
            idx += 1;
        }
        let tok_end = idx;

        let mut text = String::with_capacity(tok_end - tok_start);
        let mut char_cols: Vec<(usize, usize, usize)> = Vec::with_capacity(tok_end - tok_start);
        let mut c = tok_start;
        while c < tok_end {
            if cells[c].style.flags.is_wide_spacer() {
                c += 1;
                continue;
            }
            let byte_start = text.len();
            text.push(cells[c].c);
            let mut next = c + 1;
            while next < tok_end && cells[next].style.flags.is_wide_spacer() {
                next += 1;
            }
            char_cols.push((byte_start, c, next));
            c = next;
        }

        // Fast filter: skip tokens that cannot be a file path before touching the filesystem.
        if !text.contains('/') && !text.contains('.') && !text.contains('\\') {
            continue;
        }
        if let Some((link, link_text)) =
            link_in_token_cached(&text, &char_cols, None, cwd, workspace_root, Some(cache))
        {
            let default_bg = cells[link.col_start..link.col_end]
                .iter()
                .all(|cell| cell.style.bg == TermColor::Default);
            out.push(VisibleTerminalLink {
                vis_row,
                link,
                text: link_text.to_owned(),
                default_bg,
            });
        }
    }
    out
}

/// Finds and resolves a file-path link covering `col` on `row`, resolving relative paths against
/// `cwd` (if reported by the terminal) and then `workspace_root`.
#[cfg(test)]
pub(super) fn link_at_col(
    row: &Row,
    col: usize,
    cwd: Option<&Path>,
    workspace_root: &Path,
) -> Option<TerminalFileLink> {
    let cells = row.cells();
    if col >= cells.len() {
        return None;
    }
    // Step back onto the leading cell if the pointer landed on a wide-char spacer.
    let col = if cells[col].style.flags.is_wide_spacer() && col > 0 {
        col - 1
    } else {
        col
    };
    if is_token_break(cells[col].c) {
        return None;
    }

    // Expand left and right to the enclosing non-whitespace token.
    let mut tok_start = col;
    while tok_start > 0 {
        let prev = tok_start - 1;
        if cells[prev].style.flags.is_wide_spacer() {
            tok_start = prev;
            continue;
        }
        if is_token_break(cells[prev].c) {
            break;
        }
        tok_start = prev;
    }
    let mut tok_end = col + 1;
    while tok_end < cells.len() {
        if cells[tok_end].style.flags.is_wide_spacer() {
            tok_end += 1;
            continue;
        }
        if is_token_break(cells[tok_end].c) {
            break;
        }
        tok_end += 1;
    }

    // Collect the token's characters together with each character's start and end column.
    let mut text = String::with_capacity(tok_end - tok_start);
    let mut char_cols: Vec<(usize, usize, usize)> = Vec::with_capacity(tok_end - tok_start);
    let mut idx = tok_start;
    while idx < tok_end {
        if cells[idx].style.flags.is_wide_spacer() {
            idx += 1;
            continue;
        }
        let ch = cells[idx].c;
        let byte_start = text.len();
        text.push(ch);
        let mut next = idx + 1;
        while next < tok_end && cells[next].style.flags.is_wide_spacer() {
            next += 1;
        }
        char_cols.push((byte_start, idx, next));
        idx = next;
    }

    link_in_token_cached(&text, &char_cols, Some(col), cwd, workspace_root, None)
        .map(|(link, _)| link)
}

fn link_in_token_cached<'a>(
    text: &'a str,
    char_cols: &[(usize, usize, usize)],
    required_col: Option<usize>,
    cwd: Option<&Path>,
    workspace_root: &Path,
    cache: Option<&mut HashMap<(Option<PathBuf>, String), Option<PathBuf>>>,
) -> Option<(TerminalFileLink, &'a str)> {
    // URLs (`https://...`, `file://...`, etc.) belong to Saltty's URL handler, not file links.
    if text.contains("://") {
        return None;
    }

    // Trim leading wrapper punctuation.
    let mut start_byte = 0;
    for (byte, ch) in text.char_indices() {
        if is_leading_wrapper(ch) {
            start_byte = byte + ch.len_utf8();
        } else {
            break;
        }
    }
    if start_byte >= text.len() {
        return None;
    }

    // Trim trailing punctuation (keeping a balanced `)` if the token ends with `(line)` or `(line,col)`).
    let mut end_byte = text.len();
    while end_byte > start_byte {
        let ch = text[start_byte..end_byte]
            .chars()
            .next_back()
            .expect("slice is non-empty");
        if ch == ')' && has_paren_location_suffix(&text[start_byte..end_byte]) {
            break;
        }
        if is_trailing_wrapper(ch) {
            end_byte -= ch.len_utf8();
        } else {
            break;
        }
    }
    if end_byte <= start_byte {
        return None;
    }

    let candidate = &text[start_byte..end_byte];
    let parsed = parse_location(candidate);
    let link_end_byte = start_byte + parsed.matched_len;

    let col_start = byte_to_col_start(char_cols, start_byte)?;
    let col_end = byte_to_col_end(char_cols, link_end_byte)?;
    if let Some(col) = required_col {
        if col < col_start || col >= col_end {
            return None;
        }
    }

    let path = match cache {
        Some(cache) => {
            if cache.len() >= 512 {
                cache.clear();
            }
            let key = (cwd.map(Path::to_path_buf), parsed.raw_path.to_owned());
            if let Some(cached) = cache.get(&key) {
                cached.clone()?
            } else {
                let resolved = resolve_existing_file(parsed.raw_path, cwd, workspace_root);
                cache.insert(key, resolved.clone());
                resolved?
            }
        }
        None => resolve_existing_file(parsed.raw_path, cwd, workspace_root)?,
    };
    Some((
        TerminalFileLink {
            path,
            line: parsed.line,
            column: parsed.column,
            col_start,
            col_end,
        },
        &text[start_byte..link_end_byte],
    ))
}

struct ParsedLocation<'a> {
    raw_path: &'a str,
    line: Option<usize>,
    column: Option<usize>,
    /// Byte length of the matched `path[:line[:col]]` prefix within the candidate slice.
    matched_len: usize,
}

/// Splits `candidate` into `(raw_path, line, column)` supporting:
/// - `path:line:col` (and `path:line:col:rest`, e.g. compiler/grep output)
/// - `path:line` (and `path:line:rest`, e.g. `rg -n` output)
/// - `path(line,col)` and `path(line)`
/// - plain `path`
fn parse_location(candidate: &str) -> ParsedLocation<'_> {
    // 1. Check `path(line,col)` or `path(line)` at the end.
    if let Some(without_close) = candidate.strip_suffix(')') {
        if let Some(open) = without_close.rfind('(') {
            if open > 0 {
                let inside = &without_close[open + 1..];
                if let Some((line, column)) = parse_paren_numbers(inside) {
                    return ParsedLocation {
                        raw_path: &candidate[..open],
                        line: Some(line),
                        column,
                        matched_len: candidate.len(),
                    };
                }
            }
        }
    }

    // 2. Check `:`-separated `path:line[:col]` (skipping a Windows drive letter at byte 1).
    let bytes = candidate.as_bytes();
    let mut i = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        2
    } else {
        0
    };
    while i < bytes.len() {
        if bytes[i] == b':' && i > 0 {
            let after_colon = &candidate[i + 1..];
            if let Some((line, line_digits_len)) = parse_leading_positive_usize(after_colon) {
                let after_line = &after_colon[line_digits_len..];
                if after_line.is_empty() {
                    return ParsedLocation {
                        raw_path: &candidate[..i],
                        line: Some(line),
                        column: None,
                        matched_len: i + 1 + line_digits_len,
                    };
                }
                if let Some(after_second_colon) = after_line.strip_prefix(':') {
                    if let Some((col, col_digits_len)) =
                        parse_leading_positive_usize(after_second_colon)
                    {
                        let after_col = &after_second_colon[col_digits_len..];
                        if after_col.is_empty() || after_col.starts_with(':') {
                            return ParsedLocation {
                                raw_path: &candidate[..i],
                                line: Some(line),
                                column: Some(col),
                                matched_len: i + 1 + line_digits_len + 1 + col_digits_len,
                            };
                        }
                    }
                    // `path:line:non_digits` (e.g. `src/main.rs:42:fn`): stop the link after `:line`.
                    return ParsedLocation {
                        raw_path: &candidate[..i],
                        line: Some(line),
                        column: None,
                        matched_len: i + 1 + line_digits_len,
                    };
                }
            }
        }
        i += 1;
    }

    ParsedLocation {
        raw_path: candidate,
        line: None,
        column: None,
        matched_len: candidate.len(),
    }
}

fn has_paren_location_suffix(text: &str) -> bool {
    let Some(without_close) = text.strip_suffix(')') else {
        return false;
    };
    let Some(open) = without_close.rfind('(') else {
        return false;
    };
    open > 0 && parse_paren_numbers(&without_close[open + 1..]).is_some()
}

fn parse_paren_numbers(inside: &str) -> Option<(usize, Option<usize>)> {
    if let Some((l, c)) = inside.split_once(',') {
        let line = l
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&n| n > 0)?;
        let col = c
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&n| n > 0)?;
        return Some((line, Some(col)));
    }
    let line = inside
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)?;
    Some((line, None))
}

fn parse_leading_positive_usize(s: &str) -> Option<(usize, usize)> {
    let len = s
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if len == 0 {
        return None;
    }
    let value = s[..len].parse::<usize>().ok()?;
    (value > 0).then_some((value, len))
}

fn resolve_existing_file(
    raw_path: &str,
    cwd: Option<&Path>,
    workspace_root: &Path,
) -> Option<PathBuf> {
    if raw_path.is_empty() {
        return None;
    }

    // Expand `~/...` when `$HOME` is set.
    let expanded = if let Some(rest) = raw_path.strip_prefix("~/") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest))
    } else {
        None
    };
    let candidate = expanded
        .as_deref()
        .unwrap_or_else(|| Path::new(raw_path));

    if candidate.is_absolute() {
        let normalized = normalize_lexical(candidate);
        return normalized.is_file().then_some(normalized);
    }

    // Try relative to the terminal's current working directory first, then the workspace root.
    if let Some(cwd) = cwd {
        let joined = normalize_lexical(&cwd.join(candidate));
        if joined.is_file() {
            return Some(joined);
        }
    }
    let from_root = normalize_lexical(&workspace_root.join(candidate));
    if from_root.is_file() {
        return Some(from_root);
    }

    // Fallback for git diff prefixes (`a/src/main.rs` or `b/src/main.rs`).
    if let Some(stripped) = raw_path
        .strip_prefix("a/")
        .or_else(|| raw_path.strip_prefix("b/"))
    {
        if let Some(cwd) = cwd {
            let joined = normalize_lexical(&cwd.join(stripped));
            if joined.is_file() {
                return Some(joined);
            }
        }
        let from_root = normalize_lexical(&workspace_root.join(stripped));
        if from_root.is_file() {
            return Some(from_root);
        }
    }

    None
}

/// Lexically resolves `.` and `..` without touching symlinks so paths stay aligned with workspace
/// tab paths.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn byte_to_col_start(char_cols: &[(usize, usize, usize)], byte: usize) -> Option<usize> {
    char_cols
        .iter()
        .find(|&&(b, _, _)| b == byte)
        .map(|&(_, start, _)| start)
}

fn byte_to_col_end(char_cols: &[(usize, usize, usize)], end_byte: usize) -> Option<usize> {
    char_cols
        .iter()
        .rev()
        .find(|&&(b, _, _)| b < end_byte)
        .map(|&(_, _, end)| end)
}

fn is_token_break(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '\0' | '"' | '\'' | '`' | '<' | '>' | '[' | ']' | '{' | '}' | '|'
        )
}

fn is_leading_wrapper(ch: char) -> bool {
    matches!(ch, '(' | ':')
}

fn is_trailing_wrapper(ch: char) -> bool {
    matches!(ch, ',' | ';' | '.' | ':' | ')' | '?' | '!')
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;
    use std::fs;

    fn row_of(text: &str) -> Row {
        let mut term = saltty::terminal::Terminal::new(1, text.chars().count().max(1) + 4);
        term.feed(text.as_bytes());
        term.visible_row(0).expect("row 0").clone()
    }

    fn setup_workspace(name: &str) -> Scratch {
        let dir = Scratch::new(name);
        fs::create_dir_all(dir.0.join("src/nested")).expect("create dirs");
        fs::write(dir.0.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");
        fs::write(dir.0.join("src/nested/lib.rs"), "pub fn f() {}\n").expect("write lib.rs");
        dir
    }

    #[test]
    fn parses_file_line_and_column_from_rustc_style_output() {
        let dir = setup_workspace("term-link-rustc");
        let line = "   --> src/main.rs:100:10";
        let row = row_of(line);
        let col = line.find("main.rs").expect("main.rs");
        let link = link_at_col(&row, col, None, &dir.0).expect("link found");
        assert_eq!(link.path, dir.0.join("src/main.rs"));
        assert_eq!(link.line, Some(100));
        assert_eq!(link.column, Some(10));
        assert_eq!(link.col_start, line.find("src/").expect("src/"));
        assert_eq!(link.col_end, line.len());
    }

    #[test]
    fn parses_file_with_line_only_and_plain_file_path() {
        let dir = setup_workspace("term-link-line-only");
        let line_only = "at src/main.rs:42, error";
        let row = row_of(line_only);
        let link = link_at_col(&row, 5, None, &dir.0).expect("line-only link");
        assert_eq!(link.path, dir.0.join("src/main.rs"));
        assert_eq!(link.line, Some(42));
        assert_eq!(link.column, None);
        assert_eq!(link.col_start, 3);
        assert_eq!(link.col_end, 17);

        let plain = "modified:   src/main.rs";
        let row = row_of(plain);
        let link = link_at_col(&row, 15, None, &dir.0).expect("plain path link");
        assert_eq!(link.path, dir.0.join("src/main.rs"));
        assert_eq!(link.line, None);
        assert_eq!(link.column, None);
    }

    #[test]
    fn parses_parenthesized_and_grep_formatted_locations() {
        let dir = setup_workspace("term-link-parens");
        let parens = "(src/main.rs:12:3)";
        let row = row_of(parens);
        let link = link_at_col(&row, 4, None, &dir.0).expect("parens link");
        assert_eq!(link.line, Some(12));
        assert_eq!(link.column, Some(3));
        assert_eq!(link.col_start, 1);
        assert_eq!(link.col_end, parens.len() - 1);

        let msbuild = "src/main.rs(55,8): warning";
        let row = row_of(msbuild);
        let link = link_at_col(&row, 4, None, &dir.0).expect("msbuild link");
        assert_eq!(link.line, Some(55));
        assert_eq!(link.column, Some(8));
        assert_eq!(link.col_start, 0);
        assert_eq!(link.col_end, "src/main.rs(55,8)".len());

        let grep = "src/main.rs:19:fn main()";
        let row = row_of(grep);
        let link = link_at_col(&row, 4, None, &dir.0).expect("grep link");
        assert_eq!(link.line, Some(19));
        assert_eq!(link.column, None);
        assert_eq!(link.col_end, "src/main.rs:19".len());
        // Clicking on the code after `:19:` is outside the link span.
        assert!(link_at_col(&row, "src/main.rs:19:f".len(), None, &dir.0).is_none());
    }

    #[test]
    fn resolves_relative_to_cwd_and_supports_git_diff_prefixes() {
        let dir = setup_workspace("term-link-cwd");
        let cwd = dir.0.join("src");
        let row = row_of("nested/lib.rs:7:2");
        let link = link_at_col(&row, 3, Some(&cwd), &dir.0).expect("cwd-relative link");
        assert_eq!(link.path, dir.0.join("src/nested/lib.rs"));
        assert_eq!(link.line, Some(7));
        assert_eq!(link.column, Some(2));

        let git_row = row_of("b/src/main.rs");
        let link = link_at_col(&git_row, 4, None, &dir.0).expect("git b/ link");
        assert_eq!(link.path, dir.0.join("src/main.rs"));
    }

    #[test]
    fn ignores_urls_and_nonexistent_paths() {
        let dir = setup_workspace("term-link-ignore");
        let url_row = row_of("https://example.com:8080/src/main.rs:10:2");
        assert!(link_at_col(&url_row, 10, None, &dir.0).is_none());

        let missing_row = row_of("src/does_not_exist.rs:10:2");
        assert!(link_at_col(&missing_row, 5, None, &dir.0).is_none());
    }

    #[test]
    fn decodes_osc7_file_uris_with_percent_escapes() {
        assert_eq!(
            parse_osc7_cwd("file://MacBook.local/Users/alice/my%20project"),
            Some(PathBuf::from("/Users/alice/my project"))
        );
        assert_eq!(
            parse_osc7_cwd("/Users/alice/repo"),
            Some(PathBuf::from("/Users/alice/repo"))
        );
    }

    #[test]
    fn scans_all_links_in_a_row_with_exact_text_and_caching() {
        let dir = setup_workspace("term-link-scan");
        let row = row_of("compare src/main.rs:10:2 and src/nested/lib.rs:5");
        let mut cache = HashMap::new();
        let links = links_in_row(&row, 3, None, &dir.0, &mut cache);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].vis_row, 3);
        assert_eq!(links[0].text, "src/main.rs:10:2");
        assert_eq!(links[0].link.line, Some(10));
        assert_eq!(links[0].link.column, Some(2));
        assert!(links[0].default_bg);
        assert_eq!(links[1].text, "src/nested/lib.rs:5");
        assert_eq!(links[1].link.line, Some(5));
        assert_eq!(links[1].link.column, None);
    }
}
