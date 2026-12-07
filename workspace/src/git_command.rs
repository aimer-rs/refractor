//! The `git` lines chosen in Run Anything that the editor's own git answers, in place of the `git`
//! program in a terminal: `git commit` (with its `-m` messages) and `git merge --continue` open the
//! Git panel's commit (a merge commit while a merge is in progress), and `git push` its push.
//!
//! A line is taken only when every word of it is understood. Anything more (another flag, a second
//! command after `&&`, a variable, a redirection) goes to the terminal, as before.

use aimer::ProviderHandle;

use crate::workspace::{Workspace, open_git_commit, open_git_push};
use refractor_git as git;

/// A line of Run Anything that the editor's own git answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitCommand {
    /// `git commit`, with the message of its `-m` options (joined by a blank line, as git does).
    Commit { message: Option<String> },
    /// `git push`, with no arguments.
    Push,
    /// `git merge --continue`: commit the merge in progress.
    MergeContinue,
}

impl GitCommand {
    /// The command `line` is, when the editor's git answers it; `None` for the terminal.
    pub fn parse(line: &str) -> Option<Self> {
        let words = shell_words(line)?;
        let (program, rest) = words.split_first()?;
        if program != "git" {
            return None;
        }
        let (subcommand, args) = rest.split_first()?;
        match subcommand.as_str() {
            "commit" => commit_message(args).map(|message| Self::Commit { message }),
            "push" if args.is_empty() => Some(Self::Push),
            "merge" if args == ["--continue"] => Some(Self::MergeContinue),
            _ => None,
        }
    }
}

/// The message of `git commit`'s arguments when they are only `-m` options: `Some(None)` for none,
/// and `None` when there is anything else.
fn commit_message(args: &[String]) -> Option<Option<String>> {
    let mut paragraphs = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let paragraph = match arg.as_str() {
            "-m" | "--message" => args.next()?.clone(),
            _ => arg
                .strip_prefix("--message=")
                .or_else(|| arg.strip_prefix("-m"))?
                .to_owned(),
        };
        paragraphs.push(paragraph);
    }
    Some((!paragraphs.is_empty()).then(|| paragraphs.join("\n\n")))
}

/// The words a shell would give the program for `line`, with its quotes and escapes taken away; `None`
/// when the shell would do more than that (expand, redirect, run another command) or a quote is open.
fn shell_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\') => word.push(c),
                            c => {
                                word.push('\\');
                                word.push(c);
                            }
                        },
                        // Expanded by the shell: what git would get is not what is written.
                        '$' | '`' => return None,
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.push(chars.next()?);
            }
            ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '[' | ']' | '{'
            | '}' | '~' | '#' | '!' => return None,
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// Runs `line`, chosen in Run Anything: in the editor's git when [`GitCommand::parse`] takes it, in a
/// new terminal otherwise. Either way, the line is remembered among the recent commands.
pub fn run_line(handle: &ProviderHandle<Workspace>, line: &str) {
    let trimmed = line.trim();
    let Some(command) = GitCommand::parse(trimmed) else {
        handle.update(|space| space.run_command_in_terminal(trimmed));
        return;
    };
    handle.update(|space| space.remember_command(trimmed));
    match command {
        GitCommand::Commit { message } => {
            // Before the panel is refreshed: a message given here wins over the one git prepared for a merge.
            if let Some(message) = message {
                handle.read().git_prompt().set_message(&message);
            }
            open_git_commit(handle);
        }
        GitCommand::Push => open_git_push(handle),
        GitCommand::MergeContinue => {
            if git::is_merging(&handle.read().root) {
                open_git_commit(handle);
            } else {
                handle.update(|space| space.notify_error("There is no merge in progress"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(message: Option<&str>) -> Option<GitCommand> {
        Some(GitCommand::Commit {
            message: message.map(str::to_owned),
        })
    }

    #[test]
    fn commit_push_and_merge_continue_are_taken() {
        assert_eq!(GitCommand::parse("git commit"), commit(None));
        assert_eq!(GitCommand::parse("  git   commit  "), commit(None));
        assert_eq!(GitCommand::parse("git push"), Some(GitCommand::Push));
        assert_eq!(GitCommand::parse("git merge --continue"), Some(GitCommand::MergeContinue));
    }

    #[test]
    fn the_message_is_read_as_the_shell_would_give_it_to_git() {
        assert_eq!(GitCommand::parse("git commit -m fix"), commit(Some("fix")));
        assert_eq!(GitCommand::parse("git commit -m \"Fix the parser\""), commit(Some("Fix the parser")));
        assert_eq!(GitCommand::parse("git commit -m 'it''s fine'"), commit(Some("its fine")));
        assert_eq!(GitCommand::parse("git commit -m \"say \\\"hi\\\"\""), commit(Some("say \"hi\"")));
        assert_eq!(GitCommand::parse("git commit -m it\\'s"), commit(Some("it's")));
        assert_eq!(GitCommand::parse("git commit -mquick"), commit(Some("quick")));
        assert_eq!(GitCommand::parse("git commit --message=\"a b\""), commit(Some("a b")));
        assert_eq!(GitCommand::parse("git commit --message 'a b'"), commit(Some("a b")));
        assert_eq!(GitCommand::parse("git commit -m 'Réglé ✓'"), commit(Some("Réglé ✓")));
        assert_eq!(
            GitCommand::parse("git commit -m Title -m 'The body'"),
            commit(Some("Title\n\nThe body")),
            "each -m is a paragraph"
        );
    }

    #[test]
    fn anything_not_understood_goes_to_the_terminal() {
        for line in [
            "",
            "git",
            "git status",
            "git commit --amend",
            "git commit -am fix",
            "git commit -m",
            "git commit -m 'unclosed",
            "git commit -m \"$(date)\"",
            "git commit -m $MESSAGE",
            "git commit -m fix && git push",
            "git commit -m fix; ls",
            "git push origin main",
            "git push --force",
            "git merge main",
            "git merge --abort",
            "git -C other commit",
            "gitk",
            "echo git commit",
            "git commit -m fix > log.txt",
            "git commit -m fix # note",
        ] {
            assert_eq!(GitCommand::parse(line), None, "{line:?} is for the terminal");
        }
    }
}
