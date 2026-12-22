//! Dynamic command completion, command icon classification, and workspace-scoped recent history
//! for `Run Anything` (`DoubleCtrl`).
//!
//! Completions come from real sources rather than hard-coded lists:
//! - Workspace-scoped recently executed commands
//! - Executable binaries discovered on `$PATH`
//! - Real tool subcommands queried dynamically (`cargo --list`, `git --list-cmds=main,alias`,
//!   and clap-style `<tool> --help`)
//! - Real filesystem paths relative to the workspace root

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

use refractor_search::Pattern;

use crate::shell_complete::{self, Candidate, Word};

/// Maximum number of recently executed commands remembered per workspace.
pub const MAX_RECENT_COMMANDS: usize = 30;

/// Maximum number of completion rows returned for a single query.
const MAX_RESULTS: usize = 60;

/// Visual icon category assigned to a command in Run Anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandIcon {
    Cargo,
    Test,
    Build,
    Run,
    Git,
    Aimer,
    Rust,
    Folder,
    File,
    Shell,
    /// An action of the editor, listed when what is typed starts with `:` (see [`crate::actions::Action`]).
    Action,
}

/// Source of a completion entry in the Run Anything list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Recent,
    Executable,
    Subcommand,
    Path,
    /// What the user's shell offered for the word at the caret: a flag, a subcommand, a branch, a file.
    Argument,
}

/// One row displayed in the Run Anything completion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    /// The whole line as it is with this chosen: what is run, and what Tab writes in the field.
    pub command: String,
    pub detail: String,
    pub icon: CommandIcon,
    pub kind: CommandKind,
    /// The ranges of `command` that the typed letters matched.
    pub matched: Vec<Range<usize>>,
    /// Where in `command` the word that was put in starts, and where the caret goes when it is completed: after it. For a recent
    /// command, which is put in whole, they are the start of the line and its end.
    pub start: usize,
    pub caret: usize,
    /// Whether a space follows the word when it is completed, as a shell leaves one after a word that is whole (not after a folder,
    /// or a flag that takes a value).
    pub space: bool,
}

/// Classifies a shell command into a semantic icon category based on its leading tokens.
pub fn classify_icon(command: &str) -> CommandIcon {
    let mut parts = command.split_whitespace();
    let Some(first) = parts.next() else {
        return CommandIcon::Shell;
    };
    let second = parts.next().unwrap_or("");
    match first {
        "cargo" => match second {
            "test" | "nextest" | "bench" => CommandIcon::Test,
            "run" => CommandIcon::Run,
            "build" | "check" | "clippy" | "fmt" => CommandIcon::Build,
            _ => CommandIcon::Cargo,
        },
        "aimer" => match second {
            "run" => CommandIcon::Run,
            "test" => CommandIcon::Test,
            "build" | "check" => CommandIcon::Build,
            _ => CommandIcon::Aimer,
        },
        "git" => CommandIcon::Git,
        "rustup" | "rustc" => CommandIcon::Rust,
        "npm" | "pnpm" | "yarn" | "bun" => match second {
            "test" => CommandIcon::Test,
            "run" | "start" | "dev" => CommandIcon::Run,
            "build" => CommandIcon::Build,
            _ => CommandIcon::Shell,
        },
        _ => CommandIcon::Shell,
    }
}

/// Inserts `command` at the front of `recent` (most-recently-used), deduplicating and capping length.
pub fn record_recent(recent: &mut Vec<String>, command: &str, max: usize) {
    let trimmed = command.trim();
    if trimmed.is_empty() || max == 0 {
        return;
    }
    recent.retain(|existing| existing != trimmed);
    recent.insert(0, trimmed.to_owned());
    recent.truncate(max);
}

/// Scans executable binaries available on `$PATH`, returning a sorted, deduplicated list.
pub fn scan_path_executables() -> Vec<String> {
    let Some(path_var) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    for dir in std::env::split_paths(&path_var) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !is_executable_file(&path) {
                continue;
            }
            if let Some(name) = entry.file_name().to_str()
                && !name.is_empty()
                && !name.starts_with('.')
            {
                seen.insert(name.to_owned());
            }
        }
    }
    let mut names: Vec<String> = seen.into_iter().collect();
    names.sort_unstable();
    names
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("exe" | "cmd" | "bat" | "com")
    )
}

/// Queries real subcommands for `program` by invoking its discovery command (`cargo --list`,
/// `git --list-cmds=main,alias`, `package.json` scripts for `npm`, or clap-style `--help`).
/// Intended to be called on a background thread and cached per program.
pub fn probe_subcommands(program: &str, root: &Path) -> Vec<(String, String)> {
    match program {
        "cargo" => run_capture("cargo", &["--list"], root)
            .map(|out| parse_cargo_list(&out))
            .unwrap_or_default(),
        "git" => run_capture("git", &["--list-cmds=main,alias"], root)
            .map(|out| {
                parse_git_commands(&out)
                    .into_iter()
                    .map(|cmd| (cmd, "git subcommand".to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        "npm" | "pnpm" | "yarn" | "bun" => parse_package_json_scripts(root),
        other if is_safe_probe_program(other) => run_capture(other, &["--help"], root)
            .map(|out| parse_clap_subcommands(&out))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Only probe well-known CLI tools with `--help` so arbitrary unknown commands are never executed
/// just because the user typed a space after them.
fn is_safe_probe_program(program: &str) -> bool {
    matches!(
        program,
        "aimer" | "rustup" | "gh" | "docker" | "kubectl" | "brew" | "uv" | "just"
    )
}

pub(crate) fn run_capture(program: &str, args: &[&str], cwd: &Path) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() && output.stdout.is_empty() {
        return None;
    }
    let text = if !output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    Some(text)
}

/// Parses `cargo --list` output into `(subcommand, description)` pairs.
pub fn parse_cargo_list(output: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in output.lines() {
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        let trimmed = rest.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (name, desc) = match trimmed.find(char::is_whitespace) {
            Some(idx) => (&trimmed[..idx], trimmed[idx..].trim()),
            None => (trimmed, ""),
        };
        if !name.is_empty() && seen.insert(name.to_owned()) {
            out.push((name.to_owned(), desc.to_owned()));
        }
    }
    out
}

/// Parses `git --list-cmds=main,alias` output into deduplicated subcommand names.
pub fn parse_git_commands(output: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in output.lines() {
        let cmd = line.trim();
        if !cmd.is_empty() && !cmd.contains(' ') && seen.insert(cmd.to_owned()) {
            out.push(cmd.to_owned());
        }
    }
    out
}

/// Parses a clap-style `--help` `Commands:` / `Subcommands:` section into `(name, description)` pairs.
pub fn parse_clap_subcommands(output: &str) -> Vec<(String, String)> {
    let mut in_commands = false;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if !in_commands {
            if matches!(trimmed, "Commands:" | "Subcommands:" | "SUBCOMMANDS:") {
                in_commands = true;
            }
            continue;
        }
        if trimmed.is_empty() {
            if !out.is_empty() {
                break;
            }
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') {
            break;
        }
        let (name, desc) = match trimmed.find(char::is_whitespace) {
            Some(idx) => (&trimmed[..idx], trimmed[idx..].trim()),
            None => (trimmed, ""),
        };
        let clean = name.trim_end_matches(',');
        if !clean.is_empty()
            && clean
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && seen.insert(clean.to_owned())
        {
            out.push((clean.to_owned(), desc.to_owned()));
        }
    }
    out
}

/// Extracts npm/yarn/pnpm scripts from `root/package.json` if present.
fn parse_package_json_scripts(root: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) else {
        return Vec::new();
    };
    scripts
        .iter()
        .map(|(k, v)| (format!("run {k}"), v.as_str().unwrap_or("").to_owned()))
        .collect()
}

/// What [`complete_at`] is given besides the line.
#[derive(Clone, Copy)]
pub struct Hints<'a> {
    pub recent: &'a [String],
    pub executables: &'a [String],
    /// What `--help` said, for each command path (`cargo build`): its subcommands and its flags. For where there is no shell to ask.
    pub help: &'a HashMap<String, Vec<(String, String)>>,
    /// What the shell offered for the line up to the caret, once it has answered.
    pub shell: Option<&'a [Candidate]>,
}

/// The line with the word that ends at `caret` put where `word` is, and where the caret is after it.
fn splice(query: &str, word: &Word, caret: usize, text: &str) -> (String, usize) {
    let mut line = String::with_capacity(query.len() + text.len());
    line.push_str(&query[..word.start]);
    line.push_str(text);
    let end = line.len();
    line.push_str(&query[caret..]);
    (line, end)
}

/// Computes ranked completions of the word that the caret is in, the way a shell does it:
/// - Nothing typed: the workspace's `recent` commands only.
/// - The program (the first word, or the first after a `;`, `|` or `&`): fuzzy match across `recent` and the `$PATH` executables.
/// - An argument: `recent`, then what the shell offered (`hints.shell`), which has the flags, subcommands and values of the tool
///   as the user's own completions know them. Where the shell has said nothing, what the `--help` of the tool said, and the files.
///
/// Each entry is the whole line with the word written in, so that it can be run as it is, and the caret that goes after the word.
pub fn complete_at(query: &str, caret: usize, hints: &Hints, root: &Path) -> Vec<CommandEntry> {
    let trimmed_start = query.trim_start();
    if trimmed_start.is_empty() {
        let mut seen = HashSet::new();
        return hints
            .recent
            .iter()
            .filter(|cmd| seen.insert(cmd.as_str()))
            .map(|cmd| recent_entry(cmd, Vec::new()))
            .collect();
    }
    // A caret in the middle of a letter is moved back to where the letter starts.
    let mut caret = caret.min(query.len());
    while !query.is_char_boundary(caret) {
        caret -= 1;
    }
    let word = Word::at_end_of(&query[..caret]);
    let typed = Pattern::new(&word.text);

    let pattern = Pattern::new(trimmed_start.trim_end());
    let mut seen: HashSet<String> = HashSet::new();
    let mut scored: Vec<(i32, usize, CommandEntry)> = Vec::new();
    let mut order = 0usize;

    // 1. Recent workspace commands matching the query always get priority.
    for cmd in hints.recent {
        if let Some(found) = pattern.matches(cmd)
            && seen.insert(cmd.clone())
        {
            scored.push((found.score + 200, order, recent_entry(cmd, found.ranges)));
            order += 1;
        }
    }

    if word.index() == 0 {
        // The program: fuzzy match the discovered `$PATH` executables.
        for exe in hints.executables {
            let Some(found) = typed.matches(exe) else {
                continue;
            };
            let inserted = shell_complete::insertion(exe, &word);
            let (command, caret_after) = splice(query, &word, caret, &inserted.text);
            if !seen.insert(command.clone()) {
                continue;
            }
            let prefix_bonus = if exe.starts_with(&word.text) { 40 } else { 0 };
            scored.push((
                found.score + prefix_bonus,
                order,
                CommandEntry {
                    icon: classify_icon(exe),
                    matched: shell_complete::shift_ranges(&found.ranges, &inserted, word.start),
                    command,
                    detail: "Command".to_owned(),
                    kind: CommandKind::Executable,
                    start: word.start,
                    caret: caret_after,
                    space: true,
                },
            ));
            order += 1;
        }
    } else {
        let said = hints
            .shell
            .filter(|offered| !offered.is_empty());
        if let Some(offered) = said {
            for (rank, candidate) in offered.iter().enumerate().take(MAX_RESULTS) {
                let inserted = shell_complete::insertion(&candidate.value, &word);
                let (command, caret_after) = splice(query, &word, caret, &inserted.text);
                if !seen.insert(command.clone()) {
                    continue;
                }
                let matched = if typed.is_empty() {
                    Vec::new()
                } else {
                    typed
                        .matches(&candidate.value)
                        .map(|found| {
                            shell_complete::shift_ranges(&found.ranges, &inserted, word.start)
                        })
                        .unwrap_or_default()
                };
                let is_folder = candidate.value.ends_with('/');
                let detail = if candidate.description.is_empty() {
                    "Argument".to_owned()
                } else {
                    candidate.description.clone()
                };
                // The order the shell gave: it knows what is likelier. Below the recent commands that fit.
                scored.push((
                    100 - rank.min(99) as i32,
                    order,
                    CommandEntry {
                        icon: if is_folder {
                            CommandIcon::Folder
                        } else {
                            classify_icon(&command)
                        },
                        command,
                        detail,
                        kind: CommandKind::Argument,
                        matched,
                        start: word.start,
                        caret: caret_after,
                        space: !candidate.value.ends_with(['/', '=']),
                    },
                ));
                order += 1;
            }
        } else {
            // 2. What `--help` said, for the command that the words before this one make.
            let key = shell_complete::help_path(&word.before).join(" ");
            if let Some(items) = hints.help.get(&key) {
                let wants_flag = word.text.starts_with('-');
                for (name, description) in items
                    .iter()
                    .filter(|(name, _)| name.starts_with('-') == wants_flag)
                {
                    // Written as it is: a name of the list may be two words (`run build`), which are not one to be escaped.
                    let (command, caret_after) = splice(query, &word, caret, name);
                    if !seen.insert(command.clone()) {
                        continue;
                    }
                    let (score, matched) = if typed.is_empty() {
                        (50, Vec::new())
                    } else {
                        let Some(found) = typed.matches(name) else {
                            continue;
                        };
                        let shifted = found
                            .ranges
                            .into_iter()
                            .map(|range| (range.start + word.start)..(range.end + word.start))
                            .collect();
                        (found.score + 50, shifted)
                    };
                    scored.push((
                        score,
                        order,
                        CommandEntry {
                            icon: classify_icon(&command),
                            command,
                            detail: description.clone(),
                            kind: CommandKind::Subcommand,
                            matched,
                            start: word.start,
                            caret: caret_after,
                            space: true,
                        },
                    ));
                    order += 1;
                }
            }

            // 3. The files of the folder, for the word.
            for path_entry in complete_path_word(query, caret, &word, root) {
                if seen.insert(path_entry.command.clone()) {
                    scored.push((10, order, path_entry));
                    order += 1;
                }
            }
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, entry)| entry)
        .collect()
}

/// A command that was run before, listed as it was.
fn recent_entry(command: &str, matched: Vec<Range<usize>>) -> CommandEntry {
    CommandEntry {
        command: command.to_owned(),
        detail: "Recent".to_owned(),
        icon: classify_icon(command),
        kind: CommandKind::Recent,
        matched,
        start: 0,
        caret: command.len(),
        space: false,
    }
}

/// The files and folders that complete `word` (which ends at `caret` in `query`), relative to `root`: for where the shell has not said
/// what does. The path is what follows the `=` of a flag, or all of the word; a flag that has no `=` is not a path.
fn complete_path_word(query: &str, caret: usize, word: &Word, root: &Path) -> Vec<CommandEntry> {
    let split = if word.text.starts_with('-') {
        match word.text.find('=') {
            Some(at) => at + 1,
            None => return Vec::new(),
        }
    } else {
        0
    };
    let (given, path) = word.text.split_at(split);
    let (dir_prefix, partial) = match path.rfind('/') {
        Some(slash) => (&path[..=slash], &path[slash + 1..]),
        None => ("", path),
    };

    let search_dir: PathBuf = if dir_prefix.is_empty() {
        root.to_path_buf()
    } else if let Some(rest) = dir_prefix.strip_prefix("~/") {
        let Some(home) = std::env::var_os("HOME") else {
            return Vec::new();
        };
        PathBuf::from(home).join(rest)
    } else if dir_prefix.starts_with('/') {
        PathBuf::from(dir_prefix)
    } else {
        root.join(dir_prefix)
    };

    let Ok(entries) = std::fs::read_dir(&search_dir) else {
        return Vec::new();
    };

    let show_hidden = partial.starts_with('.');
    let pattern = (!partial.is_empty()).then(|| Pattern::new(partial));
    // Where the name starts in what the word would say.
    let name_offset = given.len() + dir_prefix.len();
    let mut scored: Vec<(i32, bool, String, CommandEntry)> = Vec::new();

    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry
            .file_type()
            .map(|t| t.is_dir())
            .unwrap_or(false);
        let display_name = if is_dir {
            format!("{name}/")
        } else {
            name.clone()
        };
        let value = format!("{given}{dir_prefix}{display_name}");

        let (score, ranges) = match &pattern {
            Some(pat) => {
                let Some(found) = pat.matches(&name) else {
                    continue;
                };
                let shifted: Vec<Range<usize>> = found
                    .ranges
                    .into_iter()
                    .map(|r| (r.start + name_offset)..(r.end + name_offset))
                    .collect();
                (found.score, shifted)
            }
            None => (0, Vec::new()),
        };
        let inserted = shell_complete::insertion(&value, word);
        let (command, caret_after) = splice(query, word, caret, &inserted.text);

        scored.push((
            score,
            is_dir,
            name,
            CommandEntry {
                command,
                detail: if is_dir { "Folder" } else { "File" }.to_owned(),
                icon: if is_dir {
                    CommandIcon::Folder
                } else {
                    CommandIcon::File
                },
                kind: CommandKind::Path,
                matched: shell_complete::shift_ranges(&ranges, &inserted, word.start),
                start: word.start,
                caret: caret_after,
                space: !is_dir,
            },
        ));
    }

    // Higher fuzzy score first, then folders before files, then alphabetical.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(25)
        .map(|(_, _, _, entry)| entry)
        .collect()
}

/// [`complete_at`] with the caret at the end of `query`, and no shell to ask.
pub fn complete_command(
    query: &str,
    recent: &[String],
    executables: &[String],
    subcommands: &HashMap<String, Vec<(String, String)>>,
    root: &Path,
) -> Vec<CommandEntry> {
    let hints = Hints {
        recent,
        executables,
        help: subcommands,
        shell: None,
    };
    complete_at(query, query.len(), &hints, root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn parses_cargo_list_git_cmds_and_clap_help_subcommands() {
        let cargo_out = "\
Installed Commands:
    build                Compile the current package
    nextest              A next-generation test runner
    test                 Execute all unit and integration tests
";
        assert_eq!(
            parse_cargo_list(cargo_out),
            vec![
                ("build".into(), "Compile the current package".into()),
                ("nextest".into(), "A next-generation test runner".into()),
                (
                    "test".into(),
                    "Execute all unit and integration tests".into()
                ),
            ]
        );

        let git_out = "add\nbranch\ncommit\nstatus\nstatus\n";
        assert_eq!(
            parse_git_commands(git_out),
            vec!["add", "branch", "commit", "status"]
        );

        let clap_out = "\
Aimer CLI

Usage: aimer <COMMAND>

Commands:
  run    Run the application
  build  Build the application
  help   Print this message

Options:
  -h, --help  Print help
";
        assert_eq!(
            parse_clap_subcommands(clap_out),
            vec![
                ("run".into(), "Run the application".into()),
                ("build".into(), "Build the application".into()),
                ("help".into(), "Print this message".into()),
            ]
        );
    }

    #[test]
    fn completes_recent_executables_subcommands_and_real_paths() {
        let scratch = Scratch::new("run-anything-real");
        scratch.file("Cargo.toml", "[package]\nname = \"demo\"\n");
        scratch.file("src/main.rs", "fn main() {}\n");

        let recent = vec!["cargo nextest run".to_owned()];
        let exes = vec!["cargo".to_owned(), "cat".to_owned(), "git".to_owned()];
        let mut subs = HashMap::new();
        subs.insert(
            "cargo".to_owned(),
            vec![
                ("test".into(), "Run tests".into()),
                ("check".into(), "Check code".into()),
            ],
        );

        // Empty query shows only recent workspace commands (no hard-coded defaults).
        let empty = complete_command("", &recent, &exes, &subs, &scratch.0);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].command, "cargo nextest run");
        assert_eq!(empty[0].kind, CommandKind::Recent);

        // First token completes from $PATH executables + recent.
        let first = complete_command("ca", &recent, &exes, &subs, &scratch.0);
        assert!(
            first
                .iter()
                .any(|e| e.command == "cargo" && e.kind == CommandKind::Executable)
        );
        assert!(
            first
                .iter()
                .any(|e| e.command == "cat" && e.kind == CommandKind::Executable)
        );

        // Second token completes real subcommands for `cargo`.
        let sub = complete_command("cargo t", &recent, &exes, &subs, &scratch.0);
        assert!(
            sub.iter()
                .any(|e| e.command == "cargo test" && e.kind == CommandKind::Subcommand)
        );

        // Path completion resolves real files and folders in the workspace.
        let paths = complete_command("cat sr", &recent, &exes, &subs, &scratch.0);
        assert!(
            paths
                .iter()
                .any(|e| e.command == "cat src/" && e.icon == CommandIcon::Folder)
        );
        let nested = complete_command("cat src/ma", &recent, &exes, &subs, &scratch.0);
        assert!(
            nested
                .iter()
                .any(|e| e.command == "cat src/main.rs" && e.icon == CommandIcon::File)
        );
    }

    fn hints<'a>(
        recent: &'a [String],
        exes: &'a [String],
        help: &'a HashMap<String, Vec<(String, String)>>,
        shell: Option<&'a [Candidate]>,
    ) -> Hints<'a> {
        Hints {
            recent,
            executables: exes,
            help,
            shell,
        }
    }

    fn offered(values: &[(&str, &str)]) -> Vec<Candidate> {
        values
            .iter()
            .map(|(value, description)| Candidate {
                value: (*value).into(),
                description: (*description).into(),
            })
            .collect()
    }

    #[test]
    fn what_the_shell_offers_replaces_only_the_word_at_the_caret() {
        let scratch = Scratch::new("run-anything-shell");
        let help = HashMap::new();
        let shell = offered(&[("--release", "Build in release mode"), ("--release-x", "")]);
        let query = "cargo build --rel --verbose";
        let caret = "cargo build --rel".len();
        let found = complete_at(
            query,
            caret,
            &hints(&[], &[], &help, Some(&shell)),
            &scratch.0,
        );
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].command, "cargo build --release --verbose");
        assert_eq!(
            found[0].caret,
            "cargo build --release".len(),
            "the caret is after the word, before what followed it"
        );
        assert_eq!(found[0].detail, "Build in release mode");
        assert_eq!(found[0].kind, CommandKind::Argument);
        assert!(found[0].space);
        assert_eq!(
            found[0].matched,
            vec![12..17],
            "the letters typed are the ones matched"
        );
        assert_eq!(found[1].command, "cargo build --release-x --verbose");
        assert_eq!(
            found[1].detail, "Argument",
            "a candidate with nothing said of it is an argument"
        );
    }

    #[test]
    fn the_order_the_shell_gave_is_kept_and_a_matching_recent_command_comes_first() {
        let scratch = Scratch::new("run-anything-shell-order");
        let help = HashMap::new();
        let shell = offered(&[("zeta", ""), ("alpha", ""), ("mid", "")]);
        let recent = vec!["git switch alpha".to_owned()];
        let found = complete_at(
            "git switch ",
            11,
            &hints(&recent, &[], &help, Some(&shell)),
            &scratch.0,
        );
        let commands: Vec<&str> = found
            .iter()
            .map(|e| e.command.as_str())
            .collect();
        assert_eq!(
            commands,
            ["git switch alpha", "git switch zeta", "git switch mid"],
            "recent first, and no row twice"
        );
        assert_eq!(found[0].kind, CommandKind::Recent);
    }

    #[test]
    fn a_value_with_letters_that_mean_something_to_the_shell_is_written_escaped() {
        let scratch = Scratch::new("run-anything-shell-escape");
        let help = HashMap::new();
        let shell = offered(&[("my dir/", ""), ("it's.txt", "")]);
        let found = complete_at(
            "ls my",
            5,
            &hints(&[], &[], &help, Some(&shell)),
            &scratch.0,
        );
        assert_eq!(found[0].command, r"ls my\ dir/");
        assert_eq!(found[0].caret, r"ls my\ dir/".len());
        assert!(
            !found[0].space,
            "a folder is followed by more of the path, not a space"
        );
        assert_eq!(found[0].icon, CommandIcon::Folder);
        assert_eq!(found[0].matched, vec![3..5], "my");
        assert_eq!(found[1].command, r"ls it\'s.txt");
        let found = complete_at(
            r#"ls "my"#,
            7,
            &hints(&[], &[], &help, Some(&shell)),
            &scratch.0,
        );
        assert_eq!(
            found[0].command, r#"ls "my dir/"#,
            "in a quote it stays in the quote"
        );
    }

    #[test]
    fn a_flag_that_takes_a_value_is_not_followed_by_a_space() {
        let scratch = Scratch::new("run-anything-shell-eq");
        let help = HashMap::new();
        let shell = offered(&[("--manifest-path=", "Path to Cargo.toml")]);
        let found = complete_at(
            "cargo build --man",
            17,
            &hints(&[], &[], &help, Some(&shell)),
            &scratch.0,
        );
        assert!(!found[0].space);
    }

    #[test]
    fn what_the_shell_has_said_stands_in_for_the_files_and_what_it_has_not_said_is_filled_from_the_disk()
     {
        let scratch = Scratch::new("run-anything-shell-fallback");
        scratch.file("src/main.rs", "");
        let help = HashMap::new();
        let shell = offered(&[("other", "")]);
        let found = complete_at(
            "cat sr",
            6,
            &hints(&[], &[], &help, Some(&shell)),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .all(|e| e.kind != CommandKind::Path),
            "the shell is asked for files too: {found:?}"
        );
        let none: Vec<Candidate> = Vec::new();
        let found = complete_at(
            "cat sr",
            6,
            &hints(&[], &[], &help, Some(&none)),
            &scratch.0,
        );
        assert!(
            found.iter().any(|e| e.command == "cat src/"),
            "a shell with nothing to say is no reason for nothing: {found:?}"
        );
        let found = complete_at("cat sr", 6, &hints(&[], &[], &help, None), &scratch.0);
        assert!(found.iter().any(|e| e.command == "cat src/"), "{found:?}");
    }

    #[test]
    fn the_help_of_a_tool_completes_nested_subcommands_and_flags_when_there_is_no_shell() {
        let scratch = Scratch::new("run-anything-help");
        let mut help = HashMap::new();
        help.insert(
            "cargo build".to_owned(),
            vec![
                ("--release".to_owned(), "Release".to_owned()),
                ("--target".to_owned(), "Target".to_owned()),
                ("extra".to_owned(), "x".to_owned()),
            ],
        );
        help.insert(
            "docker compose".to_owned(),
            vec![
                ("up".to_owned(), "Start".to_owned()),
                ("down".to_owned(), "Stop".to_owned()),
            ],
        );
        let found = complete_at(
            "cargo build --re",
            16,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert_eq!(found[0].command, "cargo build --release");
        assert_eq!(found[0].kind, CommandKind::Subcommand);
        assert!(
            found
                .iter()
                .all(|e| !e.command.ends_with("extra")),
            "a flag is typed, so no subcommand is offered"
        );
        let found = complete_at(
            "cargo build ",
            12,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .any(|e| e.command == "cargo build extra")
        );
        assert!(
            found.iter().all(|e| !e.command.contains("--")),
            "no flag is offered until a dash is typed"
        );
        let found = complete_at(
            "docker compose u",
            16,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert_eq!(found[0].command, "docker compose up");
        let found = complete_at(
            "cargo build --release --ta",
            26,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert_eq!(
            found[0].command, "cargo build --release --target",
            "the flags before the word do not change what the command is"
        );
    }

    #[test]
    fn the_program_is_completed_where_the_caret_is_and_what_follows_it_stays() {
        let scratch = Scratch::new("run-anything-program");
        let exes = vec!["cargo".to_owned(), "cat".to_owned(), "git".to_owned()];
        let help = HashMap::new();
        let found = complete_at("car build", 3, &hints(&[], &exes, &help, None), &scratch.0);
        assert_eq!(found[0].command, "cargo build");
        assert_eq!(found[0].caret, 5);
        assert_eq!(found[0].kind, CommandKind::Executable);
        assert!(found[0].space);
        let found = complete_at(
            "cargo build && gi",
            17,
            &hints(&[], &exes, &help, None),
            &scratch.0,
        );
        assert_eq!(
            found[0].command, "cargo build && git",
            "after && the program is next"
        );
        let found = complete_at(
            "cargo build | ca",
            16,
            &hints(&[], &exes, &help, None),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .any(|e| e.command == "cargo build | cargo")
        );
    }

    #[test]
    fn a_path_is_completed_after_the_equals_of_a_flag_and_with_its_letters_escaped() {
        let scratch = Scratch::new("run-anything-eq-path");
        scratch.file("my dir/a b.txt", "");
        scratch.file("src/main.rs", "");
        let help = HashMap::new();
        let found = complete_at(
            "cargo build --manifest-path=sr",
            30,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .any(|e| e.command == "cargo build --manifest-path=src/"
                    && e.icon == CommandIcon::Folder),
            "{found:?}"
        );
        let found = complete_at("ls my", 5, &hints(&[], &[], &help, None), &scratch.0);
        assert_eq!(found[0].command, r"ls my\ dir/");
        let found = complete_at(
            r"ls my\ dir/a",
            13,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert_eq!(found[0].command, r"ls my\ dir/a\ b.txt");
        let found = complete_at(
            "cargo build --rel",
            17,
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .all(|e| e.kind != CommandKind::Path),
            "a flag is not a path"
        );
    }

    #[test]
    fn the_caret_in_the_middle_of_a_multi_byte_word_or_past_the_end_does_not_panic() {
        let scratch = Scratch::new("run-anything-caret");
        scratch.file("日本語.txt", "");
        let help = HashMap::new();
        let found = complete_at(
            "cat 日",
            "cat 日".len(),
            &hints(&[], &[], &help, None),
            &scratch.0,
        );
        assert!(
            found
                .iter()
                .any(|e| e.command == "cat 日本語.txt"),
            "{found:?}"
        );
        // A caret inside a letter is brought back to where the letter starts: the word is then empty, and what follows stays.
        let found = complete_at("cat 日", 6, &hints(&[], &[], &help, None), &scratch.0);
        assert!(found.iter().all(|e| e.command.ends_with('日')), "{found:?}");
        // Inside a letter and past the end: both are brought to a letter's edge.
        let _ = complete_at("cat 日本", 5, &hints(&[], &[], &help, None), &scratch.0);
        let _ = complete_at("cat x", 99, &hints(&[], &[], &help, None), &scratch.0);
        let _ = complete_at("", 0, &hints(&[], &[], &help, None), &scratch.0);
        let long = format!("cat {}", "a".repeat(20_000));
        let _ = complete_at(&long, long.len(), &hints(&[], &[], &help, None), &scratch.0);
    }

    #[test]
    fn scans_real_path_executables() {
        let exes = scan_path_executables();
        assert!(
            !exes.is_empty(),
            "PATH should yield at least one executable"
        );
    }
}
