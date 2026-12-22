//! What a shell does when Tab is pressed in the middle of a command line, for Run Anything: finding the word that the caret is in,
//! asking the user's shell what could take its place, and writing what was chosen back as the shell would have it written
//! (quoted, or with its special letters escaped).
//!
//! The shell is asked, and not guessed at: `fish` knows the flags, subcommands and values (branches, packages, remotes) of the tools
//! the user has completions for. Where there is no shell, or it says nothing, the `--help` of a few well-known tools is read instead
//! (see [`probe_help`]).

use std::collections::HashSet;
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::run_anything::{parse_clap_subcommands, probe_subcommands, run_capture};

/// How long the shell is given to answer before the question is let go: a completion that asks the network is not worth waiting for.
const SHELL_TIMEOUT: Duration = Duration::from_millis(2000);

/// The most candidates that are kept of what the shell offers: what is shown is far fewer.
const MAX_CANDIDATES: usize = 200;

/// Programs that print a help text for `<program> <subcommand> --help` and do nothing else. `git` and `npm` open a manual, and `just`
/// would run a recipe, so they are not here.
const DEEP_HELP_PROGRAMS: [&str; 8] = [
    "cargo", "rustup", "gh", "docker", "kubectl", "brew", "uv", "aimer",
];

/// How many words of a command (the program and its subcommands) are asked for their help.
const MAX_HELP_DEPTH: usize = 3;

/// The word of a command line that the caret is in, and what came before it in the same command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// Where the word starts in the line (its first quote or letter), or the end of the line when the caret is after a space.
    pub start: usize,
    /// What the word says: with its quotes and escapes taken off.
    pub text: String,
    /// The quote that the word was opened with and has not closed, when it was opened by the first letter of the word.
    pub open_quote: Option<char>,
    /// The words before it in the same command, as they say. A `;`, `|` or `&` starts a new command, so it clears them.
    pub before: Vec<String>,
}

impl Word {
    /// The word at the end of `line`, which is the text up to the caret.
    pub fn at_end_of(line: &str) -> Word {
        let mut before: Vec<String> = Vec::new();
        let mut text = String::new();
        let (mut start, mut in_word) = (0, false);
        let mut quote: Option<char> = None;
        // Whether the quote that is open was opened by the first letter of the word.
        let mut quote_starts_word = false;
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            match quote {
                Some('\'') => {
                    if c == '\'' {
                        quote = None;
                        quote_starts_word = false;
                    } else {
                        text.push(c);
                    }
                    continue;
                }
                Some(_) => {
                    if c == '"' {
                        quote = None;
                        quote_starts_word = false;
                    } else if c == '\\' {
                        // Inside double quotes a backslash only escapes what could be taken for something else.
                        match chars.peek() {
                            Some(&(_, next)) if matches!(next, '"' | '\\' | '$' | '`') => {
                                text.push(next);
                                chars.next();
                            }
                            Some(_) => text.push(c),
                            None => {}
                        }
                    } else {
                        text.push(c);
                    }
                    continue;
                }
                None => {}
            }
            if c.is_whitespace() || matches!(c, ';' | '|' | '&') {
                if in_word {
                    before.push(std::mem::take(&mut text));
                    in_word = false;
                }
                if !c.is_whitespace() {
                    // A new command: what came before is not about it.
                    before.clear();
                }
                continue;
            }
            if !in_word {
                in_word = true;
                start = at;
            }
            match c {
                '\'' | '"' => {
                    quote = Some(c);
                    quote_starts_word = at == start;
                }
                '\\' => {
                    if let Some((_, next)) = chars.next() {
                        text.push(next);
                    }
                }
                _ => text.push(c),
            }
        }
        if in_word {
            let open_quote = quote.filter(|_| quote_starts_word);
            Word {
                start,
                text,
                open_quote,
                before,
            }
        } else {
            Word {
                start: line.len(),
                text: String::new(),
                open_quote: None,
                before,
            }
        }
    }

    /// Where the word is among the words of its command: 0 for the program.
    pub fn index(&self) -> usize {
        self.before.len()
    }
}

/// What to write in the line for a value that the shell offered, and where in it each byte of the value went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inserted {
    pub text: String,
    /// For each byte offset of the value (and one past its end), the offset in `text` that it is written at. Offsets in the middle of
    /// a letter go where the letter starts.
    pub offsets: Vec<usize>,
}

/// `value` as it is written in a command line to be the one word `word` was: in the quote the word was opened with, closed unless the
/// value is a folder (more of it is to follow); otherwise with each letter that the shell would take for something else escaped.
pub fn insertion(value: &str, word: &Word) -> Inserted {
    let quote = word.open_quote;
    // What the user typed a `~` for is the home folder, and the shell gave it back that way: it is not escaped.
    let keeps_tilde = word.text.starts_with('~');
    let mut text = String::with_capacity(value.len() + 2);
    let mut offsets = vec![0; value.len() + 1];
    text.extend(quote);
    for (at, c) in value.char_indices() {
        offsets[at..at + c.len_utf8()].fill(text.len());
        push_written(&mut text, c, quote, at == 0 && keeps_tilde);
    }
    offsets[value.len()] = text.len();
    if let Some(quote) = quote
        && !value.ends_with('/')
    {
        text.push(quote);
    }
    Inserted { text, offsets }
}

/// Writes the letter `c` the way it is said inside `quote` (or in no quote).
fn push_written(text: &mut String, c: char, quote: Option<char>, is_home: bool) {
    match quote {
        Some('\'') if c == '\'' => text.push_str("'\\''"),
        Some('\'') => text.push(c),
        Some(_) => {
            if matches!(c, '"' | '\\' | '$' | '`') {
                text.push('\\');
            }
            text.push(c);
        }
        None => {
            let special = c.is_whitespace()
                || matches!(
                    c,
                    '\'' | '"'
                        | '\\'
                        | '$'
                        | '&'
                        | '|'
                        | ';'
                        | '<'
                        | '>'
                        | '('
                        | ')'
                        | '*'
                        | '?'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '#'
                        | '!'
                        | '`'
                )
                || (c == '~' && !is_home);
            if special {
                text.push('\\');
            }
            text.push(c);
        }
    }
}

/// One thing the shell offers in place of the word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub value: String,
    pub description: String,
}

/// Reads what `fish` prints for `complete -C`: a candidate on each line, with its description after a tab. The same value twice is
/// listed once.
pub fn parse_fish(output: &str) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    output
        .lines()
        .filter_map(|line| {
            let (value, description) = line.split_once('\t').unwrap_or((line, ""));
            (!value.is_empty() && seen.insert(value)).then(|| Candidate {
                value: value.to_owned(),
                description: description.to_owned(),
            })
        })
        .collect()
}

/// Asks `fish` what completes `line` (the text up to the caret), in the folder `cwd`. `None` where there is no `fish` to ask. It
/// reads the line as an argument, so nothing in it is run by the question; a line that holds a command substitution is not asked.
pub fn fish_complete(line: &str, cwd: &Path) -> Option<Vec<Candidate>> {
    let fish = fish_program()?;
    // Fish does not run a substitution to complete, but it is not asked: the line is only the user's to run. A line that starts with
    // a dash would be read as an option of `complete`.
    if line.contains(['(', '`', '\n']) || line.starts_with('-') {
        return Some(Vec::new());
    }
    let spawned = Command::new(fish)
        .args(["-c", "complete -C $argv[1]"])
        .arg(line)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else {
        return Some(Vec::new());
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Some(Vec::new());
    };
    // Read as it is written: a shell that is not read is stopped by a full pipe.
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let deadline = Instant::now() + SHELL_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(Vec::new());
            }
        }
    }
    let bytes = receiver
        .recv_timeout(Duration::from_millis(500))
        .unwrap_or_default();
    let mut found = parse_fish(&String::from_utf8_lossy(&bytes));
    found.truncate(MAX_CANDIDATES);
    Some(found)
}

/// The longest start that every one of `values` has, when it is longer than `typed` and `typed` is the start of all of them.
pub fn common_extension<'a>(
    typed: &str,
    values: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let mut values = values.into_iter();
    let first = values.next()?;
    let mut shared = first.len();
    for value in std::iter::once(first).chain(values) {
        if !value.starts_with(typed) {
            return None;
        }
        // The letters of the two that are the same from the start: a byte count, which ends where a letter does.
        shared = first[..shared]
            .char_indices()
            .zip(value.chars())
            .find(|((_, a), b)| a != b)
            .map_or(shared.min(value.len()), |((at, _), _)| at);
    }
    Some(first[..shared].to_owned())
}

/// Reads the flags that a tool's `--help` lists: `-r, --release  Build in release mode` is two, `--release` and `-r`.
pub fn parse_help_options(output: &str) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if !line.starts_with('-') {
            continue;
        }
        // The flags are separated from what they do by two spaces or more.
        let (spec, description) = line
            .split_once("  ")
            .map_or((line, ""), |(spec, description)| (spec, description.trim()));
        let names: Vec<&str> = spec
            .split(", ")
            .map(|part| {
                part.split([' ', '=', '[', '<', ','])
                    .next()
                    .unwrap_or("")
            })
            .filter(|name| name.starts_with('-') && name.len() > 1)
            .collect();
        // `--release` before `-r`: the long one is what is read, and is what is typed first when it is not remembered.
        let (long, short): (Vec<&str>, Vec<&str>) = names
            .into_iter()
            .partition(|name| name.starts_with("--"));
        for name in long.into_iter().chain(short) {
            if seen.insert(name) {
                found.push((name.to_owned(), description.to_owned()));
            }
        }
    }
    found
}

/// What a tool's `--help` says could follow `path` (the program and the subcommands before the word): its subcommands and its flags.
/// Only for the tools that are known to answer `--help` with a help text and nothing else: an unknown program is never run.
pub fn probe_help(path: &[String], root: &Path) -> Vec<(String, String)> {
    let Some(program) = path.first() else {
        return Vec::new();
    };
    if path.len() > MAX_HELP_DEPTH {
        return Vec::new();
    }
    let deep = DEEP_HELP_PROGRAMS.contains(&program.as_str());
    if path.len() == 1 {
        // The ones that have their own way of listing what they do (`cargo --list`, the scripts of `package.json`).
        let mut found = probe_subcommands(program, root);
        if deep && let Some(help) = run_capture(program, &["--help"], root) {
            found.extend(parse_help_options(&help));
        }
        return found;
    }
    if !deep {
        return Vec::new();
    }
    let mut args: Vec<&str> = path[1..].iter().map(String::as_str).collect();
    args.push("--help");
    let Some(help) = run_capture(program, &args, root) else {
        return Vec::new();
    };
    let mut found = parse_clap_subcommands(&help);
    found.extend(parse_help_options(&help));
    found
}

/// The command that the words before the one at the caret make, for asking its help: the program and the subcommands, up to the first
/// flag, and no more than [`MAX_HELP_DEPTH`] of them.
pub fn help_path(before: &[String]) -> Vec<String> {
    before
        .iter()
        .take_while(|word| !word.starts_with('-'))
        .take(MAX_HELP_DEPTH)
        .cloned()
        .collect()
}

/// The byte range of `word` that a match of `ranges` (in the value) falls on once the value is written (see [`Inserted`]).
pub fn shift_ranges(
    ranges: &[Range<usize>],
    inserted: &Inserted,
    start: usize,
) -> Vec<Range<usize>> {
    let last = inserted.offsets.len().saturating_sub(1);
    ranges
        .iter()
        .map(|range| {
            (start + inserted.offsets[range.start.min(last)])
                ..(start + inserted.offsets[range.end.min(last)])
        })
        .collect()
}

/// Whether there is a shell to ask (see [`fish_complete`]).
pub fn shell_available() -> bool {
    fish_program().is_some()
}

/// Where `fish` is: looked for in `PATH`, and besides it where it is usually installed, as an app opened from the desktop does not get
/// the `PATH` of a shell. Looked for once.
fn fish_program() -> Option<PathBuf> {
    static FISH: OnceLock<Option<PathBuf>> = OnceLock::new();
    FISH.get_or_init(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        refractor_lsp::locate::find("fish", std::env::var_os("PATH"), home.as_deref())
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(line: &str) -> Word {
        Word::at_end_of(line)
    }

    #[test]
    fn the_word_at_the_end_is_what_follows_the_last_space() {
        let w = word("cargo build --rel");
        assert_eq!((w.start, w.text.as_str(), w.index()), (12, "--rel", 2));
        assert_eq!(w.before, ["cargo", "build"]);
        assert_eq!(w.open_quote, None);
        let w = word("cargo ");
        assert_eq!(
            (w.start, w.text.as_str(), w.index()),
            (6, "", 1),
            "after a space the word is empty and at the end"
        );
        let w = word("");
        assert_eq!((w.start, w.text.as_str(), w.index()), (0, "", 0));
        let w = word("   ca");
        assert_eq!(
            (w.start, w.text.as_str(), w.index()),
            (3, "ca", 0),
            "spaces before the program are no word"
        );
    }

    #[test]
    fn quotes_and_escapes_are_taken_off_what_a_word_says() {
        let w = word(r"ls my\ dir/a");
        assert_eq!((w.start, w.text.as_str()), (3, "my dir/a"));
        assert_eq!(w.before, ["ls"]);
        let w = word(r#"ls "my dir/a"#);
        assert_eq!(
            (w.start, w.text.as_str(), w.open_quote),
            (3, "my dir/a", Some('"'))
        );
        let w = word("ls 'my dir/a");
        assert_eq!((w.text.as_str(), w.open_quote), ("my dir/a", Some('\'')));
        let w = word(r#"ls "a\"b"#);
        assert_eq!(
            w.text, "a\"b",
            "an escaped quote inside double quotes is a letter"
        );
        let w = word(r#"ls "a\nb"#);
        assert_eq!(
            w.text, "a\\nb",
            "other backslashes stay inside double quotes"
        );
        let w = word(r"ls 'a\b");
        assert_eq!(w.text, "a\\b", "nothing is escaped inside single quotes");
        let w = word(r#"git commit -m "fix it" --am"#);
        assert_eq!(
            w.before,
            ["git", "commit", "-m", "fix it"],
            "a closed quote is one word, without its quotes"
        );
        assert_eq!(w.text, "--am");
    }

    #[test]
    fn a_quote_that_does_not_open_the_word_is_not_the_one_to_close() {
        let w = word(r#"cargo build --manifest-path="my dir/"#);
        assert_eq!(w.text, "--manifest-path=my dir/");
        assert_eq!(
            w.open_quote, None,
            "it was opened in the middle of the word"
        );
        let w = word(r#"ls "a"b"#);
        assert_eq!(
            (w.text.as_str(), w.open_quote),
            ("ab", None),
            "a closed quote is no open one"
        );
        let w = word("ls ''");
        assert_eq!(
            (w.start, w.text.as_str(), w.open_quote),
            (3, "", None),
            "an empty quote is a word"
        );
        assert_eq!(w.before, ["ls"]);
    }

    #[test]
    fn a_separator_starts_a_new_command() {
        for line in [
            "cargo build && git ch",
            "cargo build; git ch",
            "cargo build | git ch",
            "cargo build || git ch",
            "cargo build & git ch",
        ] {
            let w = word(line);
            assert_eq!((w.text.as_str(), w.index()), ("ch", 1), "{line}");
            assert_eq!(w.before, ["git"], "{line}");
        }
        let w = word("echo a && ");
        assert_eq!(
            (w.text.as_str(), w.index(), w.start),
            ("", 0, 10),
            "after a separator the program is next"
        );
        let w = word(r#"echo "a && b" c"#);
        assert_eq!(
            w.before,
            ["echo", "a && b"],
            "a separator in quotes is a letter"
        );
        let w = word(r"echo a\;b");
        assert_eq!(w.text, "a;b", "an escaped separator is a letter");
    }

    #[test]
    fn multi_byte_letters_keep_the_offsets_in_bytes() {
        let w = word("echo héllo wörld");
        assert_eq!((w.start, w.text.as_str()), (12, "wörld"));
        let w = word("echo 日本/");
        assert_eq!((w.start, w.text.as_str()), (5, "日本/"));
        let w = word("echo e\u{301}");
        assert_eq!(w.text, "e\u{301}", "a combining mark stays with its letter");
        let w = word(&format!("x {}", "a".repeat(10_000)));
        assert_eq!((w.start, w.text.len()), (2, 10_000));
    }

    #[test]
    fn a_trailing_backslash_waits_for_the_letter_it_escapes() {
        let w = word(r"ls my\");
        assert_eq!((w.start, w.text.as_str()), (3, "my"));
    }

    fn written(value: &str, line: &str) -> String {
        insertion(value, &word(line)).text
    }

    #[test]
    fn what_the_shell_would_take_for_something_else_is_escaped() {
        assert_eq!(written("my dir/", "ls m"), r"my\ dir/");
        assert_eq!(written("it's.txt", "ls i"), r"it\'s.txt");
        assert_eq!(written("a&b;c|d", "x a"), r"a\&b\;c\|d");
        assert_eq!(
            written("$HOME (x) [y] {z} *?", "x $"),
            r"\$HOME\ \(x\)\ \[y\]\ \{z\}\ \*\?"
        );
        assert_eq!(
            written("--release", "cargo build --r"),
            "--release",
            "a flag is written as it is"
        );
        assert_eq!(
            written("--manifest-path=my dir/", "x --m"),
            r"--manifest-path=my\ dir/",
            "= is not special"
        );
        assert_eq!(
            written("~/Documents/", "ls ~/D"),
            "~/Documents/",
            "a ~ that the user typed is kept"
        );
        assert_eq!(
            written("~odd", "ls o"),
            r"\~odd",
            "a ~ that the user did not type is a letter of a name"
        );
        assert_eq!(written("日本 語", "ls 日"), r"日本\ 語");
        assert_eq!(written("", "ls "), "");
    }

    #[test]
    fn a_word_opened_with_a_quote_is_written_in_it_and_closed_unless_it_is_a_folder() {
        assert_eq!(
            written("my dir/a b.txt", r#"ls "my"#),
            r#""my dir/a b.txt""#
        );
        assert_eq!(
            written("my dir/", r#"ls "my"#),
            r#""my dir/"#,
            "a folder is left open for what is next"
        );
        assert_eq!(written("a b", "ls 'a"), "'a b'");
        assert_eq!(
            written("it's", "ls 'i"),
            r"'it'\''s'",
            "a single quote leaves the quotes and comes back"
        );
        assert_eq!(written(r#"a"b$c\d"#, r#"ls "a"#), r#""a\"b\$c\\d""#);
        assert_eq!(written("x", "ls x"), "x", "an unquoted word is not quoted");
    }

    #[test]
    fn a_written_value_says_the_same_thing_when_it_is_read_again() {
        for value in [
            "my dir/a b.txt",
            "it's.txt",
            r#"a"b"#,
            "a&b;c",
            r"back\slash",
            "日本 語",
            "$x `y`",
            "tab\there",
        ] {
            for line in ["ls m", r#"ls "m"#, "ls 'm"] {
                let w = word(line);
                let text = insertion(value, &w).text;
                let again = Word::at_end_of(&format!("ls {text}"));
                assert_eq!(again.text, value, "{line} {text}");
            }
        }
    }

    #[test]
    fn the_offsets_follow_each_letter_to_where_it_was_written() {
        let w = word("ls m");
        let made = insertion("my dir", &w);
        assert_eq!(made.text, r"my\ dir");
        assert_eq!(made.offsets.len(), "my dir".len() + 1);
        assert_eq!(made.offsets[0], 0);
        assert_eq!(
            made.offsets[2], 2,
            "the offset of the space is where its backslash is"
        );
        assert_eq!(
            made.offsets[3], 4,
            "the letter after it, past the backslash and the space"
        );
        assert_eq!(*made.offsets.last().expect("an end"), made.text.len());
        let made = insertion("a b", &word(r#"ls ""#));
        assert_eq!(made.text, r#""a b""#);
        assert_eq!(
            made.offsets[0], 1,
            "the opening quote is before the first letter"
        );
        assert_eq!(made.offsets[3], 4, "the closing quote is after the last");
        let made = insertion("日本", &word("ls "));
        assert_eq!(made.offsets, [0, 0, 0, 3, 3, 3, 6]);
    }

    #[test]
    fn a_match_in_the_value_is_shifted_to_where_the_value_is_written_in_the_line() {
        let made = insertion("my dir/a", &word("ls m"));
        assert_eq!(made.text, r"my\ dir/a");
        // "dir" is bytes 3..6 of the value, and starts at 3 in the line plus the 4 that the word is at.
        assert_eq!(shift_ranges(&[3..6], &made, 4), vec![(4 + 4)..(4 + 7)]);
        assert_eq!(shift_ranges(&[], &made, 4), Vec::<Range<usize>>::new());
        assert_eq!(shift_ranges(&[0..2], &made, 4), vec![4..6]);
    }

    #[test]
    fn fish_output_is_a_value_and_its_description_on_each_line() {
        let out = "--release\tBuild artifacts in release mode\n--release-x\n\nb\talias: build\nb\tduplicate\nmy dir/\n";
        assert_eq!(
            parse_fish(out),
            vec![
                Candidate {
                    value: "--release".into(),
                    description: "Build artifacts in release mode".into()
                },
                Candidate {
                    value: "--release-x".into(),
                    description: String::new()
                },
                Candidate {
                    value: "b".into(),
                    description: "alias: build".into()
                },
                Candidate {
                    value: "my dir/".into(),
                    description: String::new()
                },
            ]
        );
        assert_eq!(parse_fish(""), vec![]);
        assert_eq!(
            parse_fish("a\r\nb\tc d\r\n")[1].description,
            "c d",
            "CRLF is taken off"
        );
        assert_eq!(
            parse_fish("a\tb\tc")[0].description,
            "b\tc",
            "only the first tab splits"
        );
    }

    #[test]
    fn a_common_extension_is_the_longest_start_that_all_share_and_the_word_has_not_got() {
        assert_eq!(
            common_extension("--re", ["--release", "--remap", "--registry"]).as_deref(),
            Some("--re"),
            "nothing more is shared"
        );
        assert_eq!(
            common_extension("--rel", ["--release", "--release-x"]).as_deref(),
            Some("--release")
        );
        assert_eq!(
            common_extension("b", ["build"]).as_deref(),
            Some("build"),
            "one value is all of it"
        );
        assert_eq!(common_extension("", ["abc", "abd"]).as_deref(), Some("ab"));
        assert_eq!(
            common_extension("x", ["abc", "abd"]),
            None,
            "the word is not the start of them"
        );
        assert_eq!(
            common_extension("ab", ["abc", "abd"]).as_deref(),
            Some("ab")
        );
        assert_eq!(common_extension("a", []), None);
        assert_eq!(
            common_extension("日", ["日本語", "日本人"]).as_deref(),
            Some("日本"),
            "it is cut at a letter, not in the middle of one"
        );
        assert_eq!(
            common_extension("e", ["e\u{301}a", "e\u{301}b"]).as_deref(),
            Some("e\u{301}")
        );
    }

    #[test]
    fn the_flags_of_a_help_text_are_listed_with_their_short_forms() {
        let help = "\
Usage: cargo build [OPTIONS]

Options:
  -r, --release                  Build artifacts in release mode, with optimizations
      --manifest-path <PATH>     Path to Cargo.toml
  -p, --package [<SPEC>...]      Package to build
  -j, --jobs=<N>                 Number of parallel jobs
  -h, --help                     Print help
      --no-desc
Commands:
  run    not a flag
";
        let found = parse_help_options(help);
        let names: Vec<&str> = found
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "--release",
                "-r",
                "--manifest-path",
                "--package",
                "-p",
                "--jobs",
                "-j",
                "--help",
                "-h",
                "--no-desc"
            ]
        );
        assert_eq!(
            found[0].1,
            "Build artifacts in release mode, with optimizations"
        );
        assert_eq!(found[2].1, "Path to Cargo.toml");
        assert_eq!(found[9].1, "");
        assert_eq!(parse_help_options(""), vec![]);
        assert_eq!(parse_help_options("-"), vec![], "a dash alone is no flag");
    }

    #[test]
    fn a_program_that_is_not_known_to_answer_help_is_never_run() {
        let marker = std::env::temp_dir().join("refractor-never-run-marker");
        let _ = std::fs::remove_file(&marker);
        let path = vec!["touch".to_owned(), marker.to_string_lossy().into_owned()];
        assert!(probe_help(&path, Path::new("/")).is_empty());
        assert!(!marker.exists());
    }

    #[test]
    fn fish_is_not_asked_what_it_would_run() {
        let dir = std::env::temp_dir();
        assert_eq!(
            fish_complete("echo (touch /tmp/refractor-subst) ", &dir),
            Some(Vec::new()).filter(|_| fish_program().is_some())
        );
        assert!(!Path::new("/tmp/refractor-subst").exists());
        assert_eq!(
            fish_complete("echo `x` ", &dir),
            Some(Vec::new()).filter(|_| fish_program().is_some())
        );
    }

    #[test]
    fn fish_completes_flags_subcommands_and_files_where_it_is() {
        if fish_program().is_none() {
            return;
        }
        let scratch = refractor_base::scratch::Scratch::new("shell-complete-fish");
        scratch.file("my dir/a b.txt", "");
        scratch.file("plain.txt", "");
        let found = fish_complete("ls my", &scratch.0).expect("fish was found");
        assert_eq!(
            found
                .iter()
                .map(|c| c.value.as_str())
                .collect::<Vec<_>>(),
            ["my dir/"]
        );
        let found = fish_complete(r"ls my\ dir/", &scratch.0).expect("fish was found");
        assert_eq!(found[0].value, "my dir/a b.txt", "the value is not escaped");
        let found = fish_complete("ls pl", &scratch.0).expect("fish was found");
        assert_eq!(found[0].value, "plain.txt");
        let found = fish_complete("zzz-no-such-program --x", &scratch.0).expect("fish was found");
        assert!(found.is_empty());
    }
}
