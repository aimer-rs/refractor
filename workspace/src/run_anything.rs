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
}

/// One row displayed in the Run Anything completion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    pub command: String,
    pub detail: String,
    pub icon: CommandIcon,
    pub kind: CommandKind,
    pub matched: Vec<Range<usize>>,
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
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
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

fn run_capture(program: &str, args: &[&str], cwd: &Path) -> Option<String> {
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
            && clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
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

/// Completes filesystem paths for the final argument token of `query` relative to `root`.
pub fn complete_path_arg(query: &str, root: &Path) -> Vec<CommandEntry> {
    let Some(last_space) = query.rfind(char::is_whitespace) else {
        return Vec::new();
    };
    let prefix_cmd = &query[..=last_space];
    let arg = &query[last_space + 1..];

    let (dir_prefix, partial) = match arg.rfind('/') {
        Some(slash) => (&arg[..=slash], &arg[slash + 1..]),
        None => ("", arg),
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
    let mut scored: Vec<(i32, bool, String, CommandEntry)> = Vec::new();

    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let display_name = if is_dir { format!("{name}/") } else { name.clone() };
        let full_cmd = format!("{prefix_cmd}{dir_prefix}{display_name}");
        let name_offset = prefix_cmd.len() + dir_prefix.len();

        let (score, matched) = match &pattern {
            Some(pat) => {
                let Some(found) = pat.matches(&name) else {
                    continue;
                };
                let shifted = found
                    .ranges
                    .into_iter()
                    .map(|r| (r.start + name_offset)..(r.end + name_offset))
                    .collect();
                (found.score, shifted)
            }
            None => (0, Vec::new()),
        };

        scored.push((
            score,
            is_dir,
            name,
            CommandEntry {
                command: full_cmd,
                detail: if is_dir { "Folder" } else { "File" }.to_owned(),
                icon: if is_dir {
                    CommandIcon::Folder
                } else {
                    CommandIcon::File
                },
                kind: CommandKind::Path,
                matched,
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

/// Returns the first whitespace-delimited token if `query` already contains a space (meaning the
/// user is typing arguments/subcommands for that program).
pub fn active_program_for_args(query: &str) -> Option<&str> {
    let trimmed_start = query.trim_start();
    let space = trimmed_start.find(char::is_whitespace)?;
    let prog = &trimmed_start[..space];
    (!prog.is_empty()).then_some(prog)
}

/// Computes ranked, real completions for `query`:
/// - Empty query: workspace's `recent` commands only.
/// - First token: fuzzy match across `recent` + discovered `$PATH` `executables`.
/// - Arguments: fuzzy match across `recent` + real tool `subcommands` + real filesystem paths.
pub fn complete_command(
    query: &str,
    recent: &[String],
    executables: &[String],
    subcommands: &HashMap<String, Vec<(String, String)>>,
    root: &Path,
) -> Vec<CommandEntry> {
    let trimmed_start = query.trim_start();
    if trimmed_start.is_empty() {
        let mut seen = HashSet::new();
        return recent
            .iter()
            .filter(|cmd| seen.insert(cmd.as_str()))
            .map(|cmd| CommandEntry {
                command: cmd.clone(),
                detail: "Recent".to_owned(),
                icon: classify_icon(cmd),
                kind: CommandKind::Recent,
                matched: Vec::new(),
            })
            .collect();
    }

    let pattern = Pattern::new(trimmed_start.trim_end());
    let mut seen: HashSet<String> = HashSet::new();
    let mut scored: Vec<(i32, usize, CommandEntry)> = Vec::new();
    let mut order = 0usize;

    // 1. Recent workspace commands matching the query always get priority.
    for cmd in recent {
        if let Some(found) = pattern.matches(cmd)
            && seen.insert(cmd.clone())
        {
            scored.push((
                found.score + 200,
                order,
                CommandEntry {
                    command: cmd.clone(),
                    detail: "Recent".to_owned(),
                    icon: classify_icon(cmd),
                    kind: CommandKind::Recent,
                    matched: found.ranges,
                },
            ));
            order += 1;
        }
    }

    if let Some(prog) = active_program_for_args(query) {
        let rest = &trimmed_start[prog.len()..].trim_start();
        let on_second_token = !rest.contains(char::is_whitespace);

        // 2. Real subcommand completions for `prog` when typing the second token.
        if on_second_token && let Some(subs) = subcommands.get(prog) {
            let sub_pat = (!rest.is_empty()).then(|| Pattern::new(rest));
            let base_offset = prog.len() + 1;
            for (sub, desc) in subs {
                let full = format!("{prog} {sub}");
                if !seen.insert(full.clone()) {
                    continue;
                }
                let (score, matched) = match &sub_pat {
                    Some(pat) => {
                        let Some(found) = pat.matches(sub) else {
                            continue;
                        };
                        let shifted = found
                            .ranges
                            .into_iter()
                            .map(|r| (r.start + base_offset)..(r.end + base_offset))
                            .collect();
                        (found.score + 50, shifted)
                    }
                    None => (50, Vec::new()),
                };
                scored.push((
                    score,
                    order,
                    CommandEntry {
                        icon: classify_icon(&full),
                        command: full,
                        detail: desc.clone(),
                        kind: CommandKind::Subcommand,
                        matched,
                    },
                ));
                order += 1;
            }
        }

        // 3. Real filesystem path completions for the final argument token.
        for path_entry in complete_path_arg(trimmed_start, root) {
            if seen.insert(path_entry.command.clone()) {
                scored.push((10, order, path_entry));
                order += 1;
            }
        }
    } else {
        // First token: fuzzy match discovered `$PATH` executables.
        for exe in executables {
            if let Some(found) = pattern.matches(exe)
                && seen.insert(exe.clone())
            {
                let prefix_bonus = if exe.starts_with(trimmed_start) { 40 } else { 0 };
                scored.push((
                    found.score + prefix_bonus,
                    order,
                    CommandEntry {
                        icon: classify_icon(exe),
                        command: exe.clone(),
                        detail: "Command".to_owned(),
                        kind: CommandKind::Executable,
                        matched: found.ranges,
                    },
                ));
                order += 1;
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
                ("test".into(), "Execute all unit and integration tests".into()),
            ]
        );

        let git_out = "add\nbranch\ncommit\nstatus\nstatus\n";
        assert_eq!(parse_git_commands(git_out), vec!["add", "branch", "commit", "status"]);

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
        assert!(first.iter().any(|e| e.command == "cargo" && e.kind == CommandKind::Executable));
        assert!(first.iter().any(|e| e.command == "cat" && e.kind == CommandKind::Executable));

        // Second token completes real subcommands for `cargo`.
        let sub = complete_command("cargo t", &recent, &exes, &subs, &scratch.0);
        assert!(sub.iter().any(|e| e.command == "cargo test" && e.kind == CommandKind::Subcommand));

        // Path completion resolves real files and folders in the workspace.
        let paths = complete_command("cat sr", &recent, &exes, &subs, &scratch.0);
        assert!(paths.iter().any(|e| e.command == "cat src/" && e.icon == CommandIcon::Folder));
        let nested = complete_command("cat src/ma", &recent, &exes, &subs, &scratch.0);
        assert!(nested.iter().any(|e| e.command == "cat src/main.rs" && e.icon == CommandIcon::File));
    }

    #[test]
    fn scans_real_path_executables() {
        let exes = scan_path_executables();
        assert!(!exes.is_empty(), "PATH should yield at least one executable");
    }
}
