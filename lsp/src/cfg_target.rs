//! Detection of target and feature `#[cfg(...)]` lines in Rust files and discovery of installed `rustup` targets.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

use aimer::input::input::TextSnapshot;

use crate::locate;

/// Maximum number of lines inspected when a `#[cfg(` attribute spans multiple lines.
const MAX_MULTILINE_CFG: usize = 16;

/// Whether `line` in `text` starts a target-related `#[cfg(...)]` or `#![cfg(...)]` attribute
/// (such as `target_os`, `target_arch`, `target_family`, `target_env`, `unix`, or `windows`).
///
/// Handles single-line and multi-line attributes while keeping the common non-attribute line
/// O(1) with zero allocations.
pub fn is_target_cfg_at(text: &TextSnapshot, line: usize) -> bool {
    scan_line(text, line, |src| {
        scan_leading_cfg(src, &mut |bytes, ident| is_target_predicate(&bytes[ident]))
    }) == CfgScan::Found
}

/// The names that the `#[cfg(...)]` attributes starting `line` give as `feature = "name"`, in the
/// order written and each once. Empty for every other line, which allocates nothing.
pub fn cfg_features_at(text: &TextSnapshot, line: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    scan_line(text, line, |src| {
        // An attribute that goes on past its line is scanned again with the lines after it.
        names.clear();
        scan_leading_cfg(src, &mut |bytes, ident| {
            if bytes[ident.clone()] == *b"feature"
                && let Some(name) = string_value(bytes, ident.end)
                && !names.iter().any(|known| known == name)
            {
                names.push(name.to_owned());
            }
            false
        })
    });
    names
}

/// Runs `scan` on `line` of `text`, and again with the lines below it where an attribute is not closed on it.
fn scan_line(text: &TextSnapshot, line: usize, mut scan: impl FnMut(&str) -> CfgScan) -> CfgScan {
    if line >= text.line_count() {
        return CfgScan::NotFound;
    }
    let range = text.line_range(line);
    let found = scan(&text.slice(range.clone()));
    if found != CfgScan::Unclosed {
        return found;
    }
    let last_line = (line + MAX_MULTILINE_CFG).min(text.line_count().saturating_sub(1));
    scan(&text.slice(range.start..text.line_range(last_line).end))
}

/// The text of the `= "..."` that follows at `i`, if that is what follows and it is not empty.
fn string_value(bytes: &[u8], i: usize) -> Option<&str> {
    let i = skip_ascii_ws(bytes, i);
    if bytes.get(i) != Some(&b'=') {
        return None;
    }
    let i = skip_ascii_ws(bytes, i + 1);
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let value = &bytes[i + 1..];
    let end = value.iter().position(|&b| b == b'"')?;
    std::str::from_utf8(&value[..end])
        .ok()
        .filter(|name| !name.is_empty())
}

/// Whether `line` contains a leading target-related `#[cfg(...)]` or `#![cfg(...)]` attribute.
///
/// Handles optional whitespace inside the attribute (e.g. `# [ cfg ( ... ) ]`) and multiple
/// attributes on the same line (e.g. `#[inline] #[cfg(unix)]`). Ignores comments, string
/// literals, `#[cfg_attr(...)]`, and non-target predicates like `feature` or `test`.
pub fn is_cfg_line(line: &str) -> bool {
    scan_leading_cfg(line, &mut |bytes, ident| is_target_predicate(&bytes[ident])) == CfgScan::Found
}

/// Called with each identifier inside a `cfg(...)`, and says whether it is what was looked for.
type Visit<'a> = dyn FnMut(&[u8], Range<usize>) -> bool + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CfgScan {
    Found,
    NotFound,
    Unclosed,
}

fn scan_leading_cfg(src: &str, visit: &mut Visit<'_>) -> CfgScan {
    let bytes = src.as_bytes();
    let mut i = skip_ascii_ws(bytes, 0);
    // Scan leading attributes on the line; stop as soon as non-attribute tokens appear.
    while i < bytes.len() && bytes[i] == b'#' {
        i += 1;
        i = skip_ascii_ws(bytes, i);
        if i < bytes.len() && bytes[i] == b'!' {
            i += 1;
            i = skip_ascii_ws(bytes, i);
        }
        if i >= bytes.len() || bytes[i] != b'[' {
            return CfgScan::NotFound;
        }
        i += 1;
        let name_start = skip_ascii_ws(bytes, i);
        if bytes[name_start..].starts_with(b"cfg") {
            let after_cfg = skip_ascii_ws(bytes, name_start + 3);
            if after_cfg < bytes.len() && bytes[after_cfg] == b'(' {
                match scan_cfg_parens(bytes, after_cfg + 1, visit) {
                    CfgScan::NotFound => {}
                    found => return found,
                }
            }
        }
        // Advance past the matching `]` to check any following attribute on the same line.
        let Some(end) = skip_bracket_body(bytes, name_start) else {
            return CfgScan::NotFound;
        };
        i = skip_ascii_ws(bytes, end);
    }
    CfgScan::NotFound
}

/// Whether `ident` is a target-related `cfg` predicate (`unix`, `windows`, or `target_*`).
fn is_target_predicate(ident: &[u8]) -> bool {
    ident == b"unix" || ident == b"windows" || ident.starts_with(b"target_")
}

/// Scans inside `cfg(` up to its matching `)`, ignoring string literals and comments, giving each
/// identifier to `visit`.
fn scan_cfg_parens(bytes: &[u8], mut i: usize, visit: &mut Visit<'_>) -> CfgScan {
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        // Skip `//` line comments and `/* ... */` block comments.
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                let mut comment_depth = 1usize;
                while i + 1 < bytes.len() && comment_depth > 0 {
                    if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        comment_depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        comment_depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
        }
        match b {
            b'"' => {
                in_string = true;
                i += 1;
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return CfgScan::NotFound;
                }
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if visit(bytes, start..i) {
                    return CfgScan::Found;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    CfgScan::Unclosed
}

/// Skips ASCII whitespace starting at `i` and returns the next index.
fn skip_ascii_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Advances from inside `[` to the index immediately after its matching `]`, respecting nested
/// brackets and double-quoted string literals. Returns `None` if unclosed on this line.
fn skip_bracket_body(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else {
            match b {
                b'"' => in_string = true,
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Lists the target triples installed in the active `rustup` toolchain for `root`.
///
/// Returns an empty list if `rustup` is not installed or fails to run.
pub fn installed_targets(root: &Path) -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let program = locate::resolve("rustup", std::env::var_os("PATH"), home.as_deref());
    let mut command = Command::new(&program);
    command.args(["target", "list", "--installed"]);
    if root.is_dir() {
        command.current_dir(root);
    }
    let Ok(output) = command.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_installed_targets(&stdout)
}

/// Returns the default host target triple reported by `rustc -vV` for `root`, if available.
pub fn host_target(root: &Path) -> Option<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let program = locate::resolve("rustc", std::env::var_os("PATH"), home.as_deref());
    let mut command = Command::new(&program);
    command.arg("-vV");
    if root.is_dir() {
        command.current_dir(root);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_host_target(&stdout)
}

/// Parses the output of `rustup target list --installed` into a list of target triples.
pub fn parse_installed_targets(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parses the `host: <triple>` line from `rustc -vV` output.
pub fn parse_host_target(stdout: &str) -> Option<String> {
    stdout.lines().find_map(|line| {
        let triple = line.trim().strip_prefix("host:")?.trim();
        (!triple.is_empty()).then(|| triple.to_owned())
    })
}

/// The folder of the active toolchain for `root`, as `rustc --print sysroot` says: where its libraries and, when the `rust-src`
/// component is installed, the sources of the standard library are.
///
/// `None` if `rustc` is not installed, fails to run or says nothing.
pub fn sysroot(root: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let program = locate::resolve("rustc", std::env::var_os("PATH"), home.as_deref());
    let mut command = Command::new(&program);
    command.args(["--print", "sysroot"]);
    if root.is_dir() {
        command.current_dir(root);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_sysroot(&String::from_utf8_lossy(&output.stdout))
}

/// The folder that the output of `rustc --print sysroot` names: its first line, with no white space around it.
pub fn parse_sysroot(stdout: &str) -> Option<PathBuf> {
    let line = stdout.lines().next()?.trim();
    (!line.is_empty()).then(|| PathBuf::from(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(source: &str, line: usize) -> Vec<String> {
        cfg_features_at(&TextSnapshot::from_text(source), line)
    }

    #[test]
    fn the_features_a_cfg_names_are_listed_in_the_order_written_and_once() {
        assert_eq!(features("#[cfg(feature = \"a\")]", 0), ["a"]);
        assert_eq!(
            features("\t# [ cfg ( feature=\"test-util\" ) ]\r\n", 0),
            ["test-util"]
        );
        assert_eq!(features("#![cfg(not(feature = \"é\"))]", 0), ["é"]);
        assert_eq!(
            features(
                "#[cfg(any(feature = \"b\", all(unix, feature = \"a\"), feature = \"b\"))]",
                0
            ),
            ["b", "a"]
        );
        assert_eq!(
            features(
                "#[inline] #[cfg(feature = \"a\")] #[cfg(feature = \"c\")]",
                0
            ),
            ["a", "c"]
        );
        // Over several lines, with CRLF and no final line break.
        assert_eq!(
            features(
                "#[cfg(any(\r\n    feature = \"a\",\r\n    feature = \"b\"\r\n))]",
                0
            ),
            ["a", "b"]
        );
    }

    #[test]
    fn what_only_looks_like_a_feature_is_not_one() {
        for line in [
            "",
            "fn x() {}",
            "// #[cfg(feature = \"a\")]",
            "let s = \"#[cfg(feature = \\\"a\\\")]\";",
            "#[cfg_attr(feature = \"a\", derive(Clone))]",
            "#[cfg(target_feature = \"sse2\")]",
            "#[cfg(test)]",
            "#[cfg(feature)]",
            "#[cfg(feature = \"\")]",
            "#[cfg(any(/* feature = \"a\" */ unix))]",
            "#[cfg(x = \"feature = \\\"a\\\"\")]",
        ] {
            assert!(features(line, 0).is_empty(), "{line}");
        }
        assert!(
            features("#[cfg(feature = \"a\")]", 1).is_empty(),
            "a line the text does not have"
        );
        let long = format!(
            "#[cfg(any({}))]",
            "unix, ".repeat(20_000) + "feature = \"z\""
        );
        assert_eq!(features(&long, 0), ["z"], "a very long line");
    }

    #[test]
    fn the_sysroot_is_the_first_line_of_what_rustc_says() {
        assert_eq!(
            parse_sysroot("/home/me/.rustup/toolchains/stable-x86_64\n"),
            Some(PathBuf::from("/home/me/.rustup/toolchains/stable-x86_64"))
        );
        assert_eq!(
            parse_sysroot("  /with space/tool chain \r\nignored\n"),
            Some(PathBuf::from("/with space/tool chain"))
        );
        assert_eq!(parse_sysroot(""), None, "nothing said");
        assert_eq!(parse_sysroot("\n\n"), None, "only blank lines");
        assert_eq!(parse_sysroot("   \n"), None);
    }

    #[test]
    fn detects_target_related_outer_and_inner_cfg_attributes() {
        assert!(is_cfg_line("#[cfg(unix)]"));
        assert!(is_cfg_line("#[cfg(windows)]"));
        assert!(is_cfg_line("#![cfg(not(target_os = \"windows\"))]"));
        assert!(is_cfg_line(
            "\t#[cfg(all(target_os = \"macos\", target_arch = \"aarch64\"))]"
        ));
        assert!(is_cfg_line("    #[cfg(target_family = \"unix\")]"));
        assert!(is_cfg_line("#[cfg(target_env = \"msvc\")]"));
        assert!(is_cfg_line("#[cfg(target_abi = \"sim\")]"));
        assert!(is_cfg_line("#[cfg(target_pointer_width = \"64\")]"));
        assert!(is_cfg_line("#[cfg(target_endian = \"little\")]"));
        assert!(is_cfg_line("#[cfg(target_vendor = \"apple\")]"));
        assert!(is_cfg_line("#[cfg(target_feature = \"neon\")]"));
        assert!(is_cfg_line(
            "#[cfg(all(windows, feature = \"win-system-proxy\"))]"
        ));
        assert!(is_cfg_line("# [ cfg ( unix ) ]"));
        assert!(is_cfg_line("# ! [ cfg ( target_os = \"linux\" ) ]"));
        assert!(is_cfg_line("#[cfg(unix)] pub fn only_unix() {}"));
        assert!(is_cfg_line("#[inline] #[cfg(target_os = \"linux\")]"));
        assert!(is_cfg_line("#[cfg(feature = \"a\")] #[cfg(unix)]"));
        assert!(is_cfg_line("#[doc = \"[cfg]\"] #[cfg(unix)]"));
    }

    #[test]
    fn ignores_non_target_cfg_attributes() {
        assert!(!is_cfg_line("#[cfg(test)]"));
        assert!(!is_cfg_line("    #[cfg(feature = \"cookies\")]"));
        assert!(!is_cfg_line("#[cfg(feature = \"windows\")]"));
        assert!(!is_cfg_line("#[cfg(feature = \"target_os\")]"));
        assert!(!is_cfg_line("#[cfg(all(test, feature = \"_test\"))]"));
        assert!(!is_cfg_line("#[cfg(debug_assertions)]"));
        assert!(!is_cfg_line("#[cfg(doc)]"));
        assert!(!is_cfg_line("#[cfg(/* target_os */ feature = \"x\")]"));
    }

    #[test]
    fn detects_multiline_target_cfg_only_on_its_first_line() {
        let src = "#[cfg(\n    any(\n        target_os = \"macos\",\n        target_os = \"ios\",\n    )\n)]\nfn f() {}\n";
        let text = aimer::input::input::TextSnapshot::from_text(src);
        assert!(is_target_cfg_at(&text, 0));
        assert!(!is_target_cfg_at(&text, 1));
        assert!(!is_target_cfg_at(&text, 2));
        assert!(!is_target_cfg_at(&text, 6));

        let non_target =
            "#[cfg(\n    all(\n        test,\n        feature = \"cookies\",\n    )\n)]\n";
        let non_target_text = aimer::input::input::TextSnapshot::from_text(non_target);
        assert!(!is_target_cfg_at(&non_target_text, 0));
    }

    #[test]
    fn ignores_comments_strings_cfg_attr_and_other_code() {
        assert!(!is_cfg_line(""));
        assert!(!is_cfg_line("fn main() {}"));
        assert!(!is_cfg_line("#[derive(Debug)]"));
        assert!(!is_cfg_line("#[cfg_attr(unix, inline)]"));
        assert!(!is_cfg_line("// #[cfg(unix)]"));
        assert!(!is_cfg_line("/// #[cfg(feature = \"json\")]"));
        assert!(!is_cfg_line("/* #[cfg(unix)] */"));
        assert!(!is_cfg_line("let s = \"#[cfg(unix)]\";"));
        assert!(!is_cfg_line("#[doc = \"unclosed"));
    }

    #[test]
    fn parses_installed_targets_with_blank_lines_and_crlf() {
        let out =
            "aarch64-apple-darwin\r\n\n  x86_64-pc-windows-msvc  \nwasm32-unknown-unknown\r\n";
        assert_eq!(
            parse_installed_targets(out),
            vec![
                "aarch64-apple-darwin",
                "x86_64-pc-windows-msvc",
                "wasm32-unknown-unknown",
            ]
        );
        assert!(parse_installed_targets("  \n\r\n").is_empty());
    }

    #[test]
    fn parses_host_target_from_rustc_vv() {
        let out = "rustc 1.85.0 (4d91de4e4 2025-02-17)\n\
                   binary: rustc\n\
                   commit-hash: 4d91de4e4\n\
                   host: aarch64-apple-darwin\n\
                   release: 1.85.0\n";
        assert_eq!(
            parse_host_target(out).as_deref(),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(parse_host_target("rustc 1.85.0\n"), None);
    }
}
