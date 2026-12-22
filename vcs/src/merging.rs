//! A merge that git stopped for the user to finish: whether one is in progress, and the commit that
//! ends it, with both parents, as `git commit` does after `git merge` stopped on a conflict.

use std::path::{Path, PathBuf};

use git2::{Repository, RepositoryState};

use super::operations::{open_repo, signature, stage_paths};

/// A merge waiting for the commit that ends it: git wrote `MERGE_HEAD` and stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeInProgress {
    /// The message git prepared for the merge commit (`MERGE_MSG`), without its comment lines.
    pub message: String,
    /// How many files are still unmerged in the index: the merge cannot be committed until it is 0.
    pub unresolved: usize,
}

/// Whether the repository that holds `dir` is in the middle of a merge. It looks for git's merge
/// state files only, and reads neither the index nor any object: cheap enough to ask on a key press.
pub fn is_merging(dir: &Path) -> bool {
    open_repo(dir).is_ok_and(|repo| repo.state() == RepositoryState::Merge)
}

/// The merge in progress in the repository that holds `dir`, or `None` when there is none (or no
/// repository). It reads the repository's state files and its index, and runs no program.
pub fn merge_in_progress(dir: &Path) -> Option<MergeInProgress> {
    let repo = open_repo(dir).ok()?;
    if repo.state() != RepositoryState::Merge {
        return None;
    }
    let message = repo
        .message()
        .map(|raw| prepared_message(&raw))
        .unwrap_or_default();
    Some(MergeInProgress {
        message,
        unresolved: unresolved_count(&repo),
    })
}

/// Commits the merge in progress in `dir`'s repository and ends it, returning the new commit's id.
///
/// The commit is the index as git left it (with every change the merge brought in cleanly, and the
/// resolutions staged since), plus the working-tree version of each of `files`. Its parents are
/// `HEAD` and every commit in `MERGE_HEAD`. Afterwards the merge state (`MERGE_HEAD`, `MERGE_MSG`,
/// `MERGE_MODE`) is removed.
///
/// # Errors
///
/// When `message` is blank, when no merge is in progress, or when a file is still unmerged.
pub fn commit_merge(dir: &Path, files: &[PathBuf], message: &str) -> Result<String, String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err("Commit message cannot be empty".to_owned());
    }
    let mut repo = open_repo(dir)?;
    if repo.state() != RepositoryState::Merge {
        return Err("There is no merge in progress".to_owned());
    }
    let unresolved = unresolved_count(&repo);
    if unresolved > 0 {
        return Err(format!(
            "{unresolved} file{} still {} conflicts: resolve them first",
            if unresolved == 1 { "" } else { "s" },
            if unresolved == 1 { "has" } else { "have" },
        ));
    }

    // Taken first: it needs the repository mutably, and what follows borrows it.
    let mut merged = Vec::new();
    repo.mergehead_foreach(|oid| {
        merged.push(*oid);
        true
    })
    .map_err(|e| e.to_string())?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| "bare repository".to_owned())?;
    // The index is kept as the merge left it: resetting it, as an ordinary commit of chosen files
    // does, would drop what the merge brought in cleanly.
    let mut index = repo.index().map_err(|e| e.to_string())?;
    stage_paths(&mut index, workdir, files)?;
    index.write().map_err(|e| e.to_string())?;
    let tree = repo
        .find_tree(index.write_tree().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;

    let head = repo
        .head()
        .and_then(|head| head.peel_to_commit())
        .map_err(|e| e.to_string())?;
    let merged = merged
        .into_iter()
        .map(|oid| repo.find_commit(oid))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let parents: Vec<&git2::Commit> = std::iter::once(&head).chain(&merged).collect();

    let sig = signature(&repo)?;
    let oid = repo
        .commit(Some("HEAD"), &sig, &sig, trimmed, &tree, &parents)
        .map_err(|e| e.to_string())?;
    repo.cleanup_state()
        .map_err(|e| e.to_string())?;
    // The git program (2.42 and later) also writes `AUTO_MERGE` when a merge stops, and its commit
    // removes it; libgit2's cleanup does not know it. The commit is made either way, so a file that
    // cannot be removed is left, as harmless.
    let _ = std::fs::remove_file(repo.path().join("AUTO_MERGE"));
    Ok(oid.to_string())
}

/// `MERGE_MSG` as the message to offer: without the lines git writes as comments (`#`), and
/// without blank lines at either end, as `git commit` cleans what its editor gives back.
fn prepared_message(raw: &str) -> String {
    let kept: Vec<&str> = raw
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::trim_end)
        .collect();
    let first = kept.iter().position(|line| !line.is_empty());
    let last = kept.iter().rposition(|line| !line.is_empty());
    match (first, last) {
        (Some(first), Some(last)) => kept[first..=last].join("\n"),
        _ => String::new(),
    }
}

/// How many paths are still unmerged in `repo`'s index. A conflict is one path, whatever stages it has.
fn unresolved_count(repo: &Repository) -> usize {
    repo.index()
        .ok()
        .and_then(|index| index.conflicts().ok().map(Iterator::count))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conflict::stage_resolved_file;
    use crate::operations::commit;
    use crate::testing::{commit_files, stopped_merge_ids as stopped_merge};
    use refractor_base::scratch::Scratch;

    fn resolve_app(scratch: &Scratch) {
        std::fs::write(scratch.0.join("app.rs"), "a\nours and theirs\nc\n")
            .expect("write resolution");
        stage_resolved_file(&scratch.0, Path::new("app.rs")).expect("stage resolution");
    }

    fn file_in(repo: &Repository, oid: git2::Oid, name: &str) -> Option<String> {
        let tree = repo.find_commit(oid).ok()?.tree().ok()?;
        let entry = tree.get_path(Path::new(name)).ok()?;
        let blob = repo.find_blob(entry.id()).ok()?;
        Some(String::from_utf8_lossy(blob.content()).into_owned())
    }

    #[test]
    fn a_stopped_merge_is_seen_with_its_message_and_what_is_left_to_resolve() {
        let (scratch, _, _) = stopped_merge("merging-seen");
        assert!(is_merging(&scratch.0));
        let merge = merge_in_progress(&scratch.0).expect("a merge is in progress");
        assert_eq!(merge.unresolved, 1, "app.rs is unmerged");
        assert!(!merge.message.is_empty(), "git prepared a message");
        assert!(
            merge
                .message
                .lines()
                .all(|line| !line.starts_with('#')),
            "comment lines are git's notes, not the message: {:?}",
            merge.message
        );

        resolve_app(&scratch);
        assert_eq!(merge_in_progress(&scratch.0).map(|m| m.unresolved), Some(0));
    }

    #[test]
    fn there_is_no_merge_in_a_repository_that_is_not_merging_or_in_no_repository() {
        let scratch = Scratch::new("merging-none");
        assert_eq!(merge_in_progress(&scratch.0), None, "no repository");
        assert!(!is_merging(&scratch.0));
        let repo = Repository::init(&scratch.0).expect("init");
        commit_files(&repo, &[("a.txt", "a\n")], "first", &[]);
        assert_eq!(merge_in_progress(&scratch.0), None, "a repository at rest");
        assert!(!is_merging(&scratch.0));
    }

    #[test]
    fn the_merge_is_not_committed_while_a_file_is_unmerged() {
        let (scratch, ours, _) = stopped_merge("merging-unresolved");
        let err = commit_merge(&scratch.0, &[], "Merge feature").expect_err("app.rs is unmerged");
        assert!(err.contains("conflict"), "says why: {err}");

        let repo = Repository::open(&scratch.0).expect("open");
        assert_eq!(repo.state(), RepositoryState::Merge, "still merging");
        assert_eq!(
            repo.head().expect("head").target(),
            Some(ours),
            "nothing was committed"
        );
    }

    #[test]
    fn the_merge_commit_has_both_parents_keeps_what_merged_cleanly_and_ends_the_merge() {
        let (scratch, ours, theirs) = stopped_merge("merging-commit");
        resolve_app(&scratch);
        // What the git program (2.42 and later) writes when a merge stops, and removes with its commit.
        let auto_merge = scratch.0.join(".git").join("AUTO_MERGE");
        std::fs::write(&auto_merge, format!("{theirs}\n")).expect("write AUTO_MERGE");

        let id =
            commit_merge(&scratch.0, &[], "  Merge branch 'feature'\n").expect("commit the merge");

        let repo = Repository::open(&scratch.0).expect("open");
        let oid = git2::Oid::from_str(&id).expect("commit id");
        let made = repo.find_commit(oid).expect("the commit");
        assert_eq!(
            made.parent_ids().collect::<Vec<_>>(),
            vec![ours, theirs],
            "HEAD first, then the merged commit"
        );
        assert_eq!(made.message(), Some("Merge branch 'feature'"));
        assert_eq!(
            repo.head().expect("head").target(),
            Some(oid),
            "HEAD moved to it"
        );
        assert_eq!(
            file_in(&repo, oid, "app.rs").as_deref(),
            Some("a\nours and theirs\nc\n"),
            "the resolution"
        );
        assert_eq!(
            file_in(&repo, oid, "other.txt").as_deref(),
            Some("one\ntwo\n"),
            "the clean part of the merge"
        );

        assert_eq!(repo.state(), RepositoryState::Clean, "the merge is over");
        assert!(!repo.path().join("MERGE_HEAD").exists());
        assert!(!repo.path().join("MERGE_MSG").exists());
        assert!(!auto_merge.exists(), "git's AUTO_MERGE goes with the merge");
        assert_eq!(merge_in_progress(&scratch.0), None);
        assert!(!is_merging(&scratch.0));
    }

    #[test]
    fn the_selected_files_go_in_from_the_working_tree_and_the_others_stay_out() {
        let (scratch, _, _) = stopped_merge("merging-selected");
        resolve_app(&scratch);
        // Edited after the resolution was staged, and selected: the edit is part of the commit.
        std::fs::write(scratch.0.join("app.rs"), "a\nedited after\nc\n").expect("edit app.rs");
        // A new file the user did not select: not part of the commit.
        std::fs::write(scratch.0.join("notes.txt"), "scratch\n").expect("write notes");

        let id = commit_merge(&scratch.0, &[PathBuf::from("app.rs")], "Merge").expect("commit");

        let repo = Repository::open(&scratch.0).expect("open");
        let oid = git2::Oid::from_str(&id).expect("id");
        assert_eq!(
            file_in(&repo, oid, "app.rs").as_deref(),
            Some("a\nedited after\nc\n")
        );
        assert_eq!(file_in(&repo, oid, "notes.txt"), None);
        assert_eq!(
            file_in(&repo, oid, "other.txt").as_deref(),
            Some("one\ntwo\n")
        );
    }

    #[test]
    fn a_blank_message_or_no_merge_is_refused() {
        let (scratch, _, _) = stopped_merge("merging-refused");
        resolve_app(&scratch);
        assert!(
            commit_merge(&scratch.0, &[], " \n ").is_err(),
            "blank message"
        );

        let quiet = Scratch::new("merging-refused-quiet");
        let repo = Repository::init(&quiet.0).expect("init");
        commit_files(&repo, &[("a.txt", "a\n")], "first", &[]);
        let err = commit_merge(&quiet.0, &[], "Merge").expect_err("no merge in progress");
        assert!(err.contains("no merge"), "says why: {err}");
    }

    #[test]
    fn an_ordinary_commit_is_refused_during_a_merge() {
        let (scratch, ours, _) = stopped_merge("merging-ordinary");
        resolve_app(&scratch);
        let err = commit(&scratch.0, &[PathBuf::from("app.rs")], "fix")
            .expect_err("would drop the merge");
        assert!(err.contains("merge"), "says why: {err}");
        let repo = Repository::open(&scratch.0).expect("open");
        assert_eq!(repo.head().expect("head").target(), Some(ours));
        assert_eq!(repo.state(), RepositoryState::Merge);
    }

    #[test]
    fn the_prepared_message_loses_its_comment_lines_and_blank_edges() {
        assert_eq!(
            prepared_message("Merge branch 'main'\n\n# Conflicts:\n#\tapp.rs\n"),
            "Merge branch 'main'"
        );
        assert_eq!(
            prepared_message("Merge x\r\n\r\nbody\r\n# note\r\n"),
            "Merge x\n\nbody"
        );
        assert_eq!(prepared_message("\n\nMerge é\n\n\n"), "Merge é");
        assert_eq!(prepared_message(""), "");
        assert_eq!(prepared_message("# only notes\n"), "");
    }
}
