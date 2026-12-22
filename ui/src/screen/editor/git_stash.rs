//! The stash of the Git panel: the Stash button puts the files selected aside, with the message
//! written (git's own when there is none), and each stash of the list is applied, popped or dropped.
//!
//! The work is git's and runs off the main thread, as a commit does; a notice says how it went, and
//! what failed is said in the panel too.

use std::path::Path;
use std::rc::Rc;

use aimer::{ProviderHandle, Venus};

use refractor_git::{self as git, GitPrompt, StashEntry};
use refractor_workspace::notifications::{Level, NotificationId};
use refractor_workspace::workspace::{
    Workspace, begin_loading, finish_loading, refresh_git_panel, refresh_status, save_document,
};

/// What is done to a stash of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StashAction {
    /// Puts its changes back, and keeps it.
    Apply,
    /// Puts its changes back, and drops it.
    Pop,
    /// Drops it and its changes.
    Drop,
}

impl StashAction {
    /// What a button or a menu calls it.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Apply => "Apply",
            Self::Pop => "Pop",
            Self::Drop => "Drop",
        }
    }

    /// Its tooltip: what it is called, and in a quieter color, what it does to the stash.
    pub(super) fn tooltip(self) -> (&'static str, &'static str) {
        match self {
            Self::Apply => ("Apply", "keeps the stash"),
            Self::Pop => ("Pop", "applies, then drops it"),
            Self::Drop => ("Drop", "loses its changes"),
        }
    }

    fn working(self) -> &'static str {
        match self {
            Self::Apply => "Applying the stash\u{2026}",
            Self::Pop => "Popping the stash\u{2026}",
            Self::Drop => "Dropping the stash\u{2026}",
        }
    }

    fn done(self, title: &str) -> String {
        match self {
            Self::Apply => format!("Applied \u{201c}{title}\u{201d}"),
            Self::Pop => format!("Popped \u{201c}{title}\u{201d}"),
            Self::Drop => format!("Dropped \u{201c}{title}\u{201d}"),
        }
    }

    fn failed(self) -> &'static str {
        match self {
            Self::Apply => "Could not apply the stash",
            Self::Pop => "Could not pop the stash",
            Self::Drop => "Could not drop the stash",
        }
    }

    fn run(self, root: &Path, stash: &StashEntry) -> Result<(), String> {
        match self {
            Self::Apply => git::apply_stash(root, stash),
            Self::Pop => git::pop_stash(root, stash),
            Self::Drop => git::drop_stash(root, stash),
        }
    }
}

/// A stash's message as the list shows it: what was written, or for one made without a message,
/// `WIP` and the commit it was made on; and the branch it was made on, when git's message names it.
///
/// git writes `On <branch>: <message>` and `WIP on <branch>: <short id> <subject>`; anything else
/// (a stash made by another tool) is shown as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StashTitle {
    pub title: String,
    pub branch: Option<String>,
}

impl StashTitle {
    pub(super) fn of(message: &str) -> Self {
        // A branch's name cannot hold a `:`, so the first `: ` ends it.
        let split = |rest: &str| {
            rest.split_once(": ")
                .filter(|(branch, said)| !branch.is_empty() && !said.is_empty())
                .map(|(branch, said)| (branch.to_owned(), said.to_owned()))
        };
        let parsed = if let Some(rest) = message.strip_prefix("WIP on ") {
            split(rest).map(|(branch, commit)| (branch, format!("WIP {commit}")))
        } else {
            message.strip_prefix("On ").and_then(split)
        };
        match parsed {
            Some((branch, title)) => Self {
                title,
                branch: Some(branch),
            },
            None => Self {
                title: message.to_owned(),
                branch: None,
            },
        }
    }
}

/// Stashes the files selected in the panel, with the message written in its field.
pub(super) fn submit_stash(prompt: &Rc<GitPrompt>, store: &ProviderHandle<Workspace>) {
    if prompt.is_busy() {
        return;
    }
    let files = prompt.selected_files();
    if files.is_empty() {
        prompt.set_error(Some("Select at least one file to stash".to_owned()));
        return;
    }
    // The editor's unsaved text is what the user means to put aside, and the files git resets must
    // not be left behind a tab still holding the text they had.
    save_dirty_documents(store);
    let message = prompt.commit_message();
    let root = store.read().root.clone();
    run(
        prompt,
        store,
        "Stashing\u{2026}",
        "Could not stash",
        move || {
            let stash = git::stash_files(&root, &files, &message)?;
            Ok(format!(
                "Stashed \u{201c}{}\u{201d}",
                StashTitle::of(&stash.message).title
            ))
        },
        |prompt| prompt.clear_message(),
    );
}

/// Applies, pops or drops `stash`.
pub(super) fn run_stash_action(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    action: StashAction,
    stash: StashEntry,
) {
    if prompt.is_busy() {
        return;
    }
    if action != StashAction::Drop {
        // git refuses to write over a file with changes; unsaved ones must be on disk for it to see.
        save_dirty_documents(store);
    }
    let root = store.read().root.clone();
    run(
        prompt,
        store,
        action.working(),
        action.failed(),
        move || {
            action.run(&root, &stash)?;
            Ok(action.done(&StashTitle::of(&stash.message).title))
        },
        |_| {},
    );
}

/// Saves every document with unsaved changes, so git works on what the editor shows.
pub(super) fn save_dirty_documents(store: &ProviderHandle<Workspace>) {
    let dirty: Vec<_> = store
        .read()
        .documents
        .iter()
        .filter(|doc| doc.is_dirty())
        .cloned()
        .collect();
    for doc in &dirty {
        save_document(store, doc);
    }
}

/// Runs `job` off the main thread while the panel is busy, then says how it went: `job` answers
/// the notice of its success, or why it failed, which `failed` leads.
fn run(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    working: &'static str,
    failed: &'static str,
    job: impl FnOnce() -> Result<String, String> + Send + 'static,
    succeeded: impl FnOnce(&GitPrompt) + 'static,
) {
    prompt.set_busy(true);
    prompt.set_error(None);
    let notice = begin_loading(store, working);
    let Some(venus) = Venus::current() else {
        ended(prompt, store, notice, failed, job(), succeeded);
        refresh_git_panel(store);
        return;
    };
    let (prompt, store) = (Rc::clone(prompt), *store);
    let blocking = venus.clone();
    venus.spawn(async move {
        let result = blocking.spawn_blocking(job).await;
        ended(&prompt, &store, notice, failed, result, succeeded);
        refresh_status(&store);
    });
}

fn ended(
    prompt: &Rc<GitPrompt>,
    store: &ProviderHandle<Workspace>,
    notice: NotificationId,
    failed: &str,
    result: Result<String, String>,
    succeeded: impl FnOnce(&GitPrompt),
) {
    prompt.set_busy(false);
    match result {
        Ok(done) => {
            succeeded(prompt);
            finish_loading(store, notice, Level::Success, done);
        }
        Err(err) => {
            finish_loading(store, notice, Level::Error, format!("{failed}: {err}"));
            prompt.set_error(Some(err));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(title: &str, branch: Option<&str>) -> StashTitle {
        StashTitle {
            title: title.to_owned(),
            branch: branch.map(str::to_owned),
        }
    }

    #[test]
    fn a_stash_shows_what_was_written_and_the_branch_it_was_made_on() {
        assert_eq!(
            StashTitle::of("On main: tidy the parser"),
            title("tidy the parser", Some("main"))
        );
        assert_eq!(
            StashTitle::of("On feature/x: a: b"),
            title("a: b", Some("feature/x")),
            "the first colon ends the branch"
        );
        assert_eq!(
            StashTitle::of("On main: "),
            title("On main: ", None),
            "nothing written: shown as it is"
        );
    }

    #[test]
    fn a_stash_made_without_a_message_shows_the_commit_it_was_made_on() {
        assert_eq!(
            StashTitle::of("WIP on main: 1a2b3c4 Fix the gutter"),
            title("WIP 1a2b3c4 Fix the gutter", Some("main"))
        );
        assert_eq!(
            StashTitle::of("WIP on (no branch): 1a2b3c4 x"),
            title("WIP 1a2b3c4 x", Some("(no branch)"))
        );
    }

    #[test]
    fn a_message_git_did_not_write_is_shown_as_it_is() {
        assert_eq!(StashTitle::of("autostash"), title("autostash", None));
        assert_eq!(StashTitle::of(""), title("", None));
        assert_eq!(
            StashTitle::of("Ön mäin: ünïcode"),
            title("Ön mäin: ünïcode", None)
        );
        assert_eq!(
            StashTitle::of("On mäin: ünïcode"),
            title("ünïcode", Some("mäin"))
        );
    }
}
