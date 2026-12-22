//! The stash: changes put aside, and taken back.
//!
//! A stash is named by its commit id, and found by it each time: its place in the list moves as
//! stashes are made and dropped (in a terminal as well), and dropping the one now at that place
//! would lose another's changes.

use std::path::{Path, PathBuf};

use git2::{ErrorCode, Oid, Repository, RepositoryState, StashFlags, StashSaveOptions};

use crate::operations::{open_repo, signature};

/// A stash, as `git stash list` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    /// Its place in the list when it was listed: `0` is the newest, `stash@{0}`.
    pub index: usize,
    /// What it says: `On main: message`, or git's `WIP on main: <commit>` for one made without one.
    pub message: String,
    /// The id of its commit, which names it.
    pub id: String,
}

/// The stashes of the repository holding `dir`, the newest first.
pub fn stashes(dir: &Path) -> Result<Vec<StashEntry>, String> {
    let mut repo = open_repo(dir)?;
    list(&mut repo).map_err(|e| e.to_string())
}

/// Puts the changes of `files` (relative to the root, untracked ones as well) aside in a new stash
/// with `message` (git's own when it is blank), and returns the working files to `HEAD`.
///
/// # Errors
///
/// When no file is given, when one of them has no change, while a merge (a rebase, a cherry-pick)
/// is in progress, and while the index has conflicts.
pub fn stash_files(dir: &Path, files: &[PathBuf], message: &str) -> Result<StashEntry, String> {
    if files.is_empty() {
        return Err("Select at least one file to stash".to_owned());
    }
    let mut repo = open_repo(dir)?;
    // A stash in the middle of a merge (a rebase, a cherry-pick) would carry its changes off and
    // leave git's record of it behind, and git cannot stash a file that is not merged.
    if repo.state() != RepositoryState::Clean {
        return Err("Commit or abort the merge before stashing".to_owned());
    }
    if repo
        .index()
        .map_err(|e| e.to_string())?
        .has_conflicts()
    {
        return Err("Resolve the conflicts before stashing".to_owned());
    }
    let stasher = signature(&repo)?;
    let mut options = StashSaveOptions::new(stasher.clone());
    // libgit2 resets the whole working folder after a stash of some paths, and its untracked
    // commit takes every untracked file: `KEEP_ALL` keeps it from touching anything, and the
    // files chosen (untracked ones too) go into the stash's working tree, which is all that
    // applying it puts back. The files chosen are reset below, once the stash holds them.
    options.flags(Some(StashFlags::KEEP_ALL));
    for file in files {
        options.pathspec(repo_path(file));
    }
    let stashed = repo
        .stash_save_ext(Some(&mut options))
        .map_err(|e| match e.code() {
            ErrorCode::NotFound => "A file selected has no changes to stash".to_owned(),
            _ => e.to_string(),
        })?;
    let message = message.trim();
    if !message.is_empty() {
        let branch = match repo.head() {
            Ok(head) if head.is_branch() => head
                .shorthand()
                .unwrap_or("(no branch)")
                .to_owned(),
            _ => "(no branch)".to_owned(),
        };
        retitle(&repo, stashed, &stasher, &format!("On {branch}: {message}"))
            .map_err(|e| e.to_string())?;
    }
    let saved = list(&mut repo)
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "The stash was not saved".to_owned())?;
    reset_to_head(&repo, files)
        .map_err(|e| format!("Stashed, but the files were not reset: {e}"))?;
    Ok(saved)
}

/// Returns `files` (relative to the root) to `HEAD`, in the index and the working folder: a file
/// `HEAD` has is checked out, one it does not have is removed. Other files are not touched.
fn reset_to_head(repo: &Repository, files: &[PathBuf]) -> Result<(), git2::Error> {
    let head = repo.head()?.peel_to_commit()?;
    let tree = head.tree()?;
    let specs: Vec<String> = files
        .iter()
        .map(|file| repo_path(file))
        .collect();
    repo.reset_default(Some(head.as_object()), specs.iter())?;

    let workdir = repo
        .workdir()
        .expect("stash_files refuses a bare repository")
        .to_path_buf();
    let mut checkout = git2::build::CheckoutBuilder::new();
    checkout.force().disable_pathspec_match(true);
    let mut any_tracked = false;
    for (file, spec) in files.iter().zip(&specs) {
        if tree.get_path(file).is_ok() {
            checkout.path(spec);
            any_tracked = true;
        } else {
            let path = workdir.join(file);
            if path.symlink_metadata().is_ok() {
                std::fs::remove_file(&path).map_err(|e| git2::Error::from_str(&e.to_string()))?;
            }
            // As git does, a folder the file leaves empty goes with it.
            let mut parent = path.parent();
            while let Some(dir) = parent.filter(|dir| *dir != workdir && dir.starts_with(&workdir))
            {
                if std::fs::remove_dir(dir).is_err() {
                    break;
                }
                parent = dir.parent();
            }
        }
    }
    if any_tracked {
        repo.checkout_tree(tree.as_object(), Some(&mut checkout))?;
    }
    Ok(())
}

/// `path` as git spells a path relative to the root: `/` between its parts on every system.
fn repo_path(path: &Path) -> String {
    path.iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Puts the changes of `stash` back into the working files, and keeps the stash.
///
/// # Errors
///
/// When the stash is no longer there, and when a working file it changes has changes of its own:
/// then nothing is changed.
pub fn apply_stash(dir: &Path, stash: &StashEntry) -> Result<(), String> {
    let mut repo = open_repo(dir)?;
    let index = find(&mut repo, stash)?;
    repo.stash_apply(index, None)
        .map_err(taking_back)
}

/// Puts the changes of `stash` back into the working files, and drops it once they are. See
/// [`apply_stash`]: a stash that cannot be applied is kept.
pub fn pop_stash(dir: &Path, stash: &StashEntry) -> Result<(), String> {
    let mut repo = open_repo(dir)?;
    let index = find(&mut repo, stash)?;
    repo.stash_pop(index, None).map_err(taking_back)
}

/// Drops `stash` and its changes.
pub fn drop_stash(dir: &Path, stash: &StashEntry) -> Result<(), String> {
    let mut repo = open_repo(dir)?;
    let index = find(&mut repo, stash)?;
    repo.stash_drop(index)
        .map_err(|e| e.to_string())
}

fn list(repo: &mut Repository) -> Result<Vec<StashEntry>, git2::Error> {
    let mut entries = Vec::new();
    repo.stash_foreach(|index, message, id| {
        entries.push(StashEntry {
            index,
            message: message.to_owned(),
            id: id.to_string(),
        });
        true
    })?;
    Ok(entries)
}

/// Where `stash` is in the list now.
fn find(repo: &mut Repository, stash: &StashEntry) -> Result<usize, String> {
    let mut found = None;
    repo.stash_foreach(|index, _, id| {
        if id.to_string() == stash.id {
            found = Some(index);
            return false;
        }
        true
    })
    .map_err(|e| e.to_string())?;
    found.ok_or_else(|| "That stash is no longer there".to_owned())
}

fn taking_back(error: git2::Error) -> String {
    match error.code() {
        ErrorCode::Conflict | ErrorCode::MergeConflict => {
            "Files the stash changes have changes of their own: commit or stash them first"
                .to_owned()
        }
        _ => error.to_string(),
    }
}

/// Gives the stash just made, `stash`, the `message` (`git stash push -m` does; `git2` cannot):
/// a commit of the same tree and parents with it takes the stash's place at the top of the list,
/// in one entry.
fn retitle(
    repo: &Repository,
    stash: Oid,
    stasher: &git2::Signature<'_>,
    message: &str,
) -> Result<(), git2::Error> {
    let made = repo.find_commit(stash)?;
    let parents: Vec<git2::Commit<'_>> = made.parents().collect();
    let parents: Vec<&git2::Commit<'_>> = parents.iter().collect();
    let titled = repo.commit(
        None,
        &made.author(),
        &made.committer(),
        message,
        &made.tree()?,
        &parents,
    )?;
    repo.find_reference(STASH_REF)?
        .set_target(titled, message)?;
    let mut log = repo.reflog(STASH_REF)?;
    // Moving the reference logged the titled commit over the stash just made, or logged nothing.
    if log
        .get(0)
        .is_some_and(|entry| entry.id_new() == titled)
    {
        log.remove(1, true)?;
    } else {
        log.remove(0, true)?;
        log.append(titled, stasher, Some(message))?;
    }
    log.write()
}

const STASH_REF: &str = "refs/stash";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::commit_files;
    use git2::Repository;
    use refractor_base::scratch::Scratch;

    /// A repository with `a.txt` and `b.txt` committed, and both changed in the working folder.
    fn changed(tag: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(tag);
        let repo = Repository::init(&scratch.0).expect("init repo");
        commit_files(&repo, &[("a.txt", "a\n"), ("b.txt", "b\n")], "first", &[]);
        let root = scratch.0.clone();
        std::fs::write(root.join("a.txt"), "a changed\n").expect("write a");
        std::fs::write(root.join("b.txt"), "b changed\n").expect("write b");
        (scratch, root)
    }

    fn read(root: &Path, name: &str) -> String {
        std::fs::read_to_string(root.join(name)).expect("read")
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_stash_takes_the_files_chosen_untracked_ones_too_and_leaves_the_others() {
        let (_scratch, root) = changed("stash-chosen");
        std::fs::write(root.join("new.txt"), "new\n").expect("write new");
        std::fs::create_dir(root.join("notes")).expect("mkdir");
        std::fs::write(root.join("notes/keep.txt"), "keep\n").expect("write keep");
        let stash = stash_files(&root, &paths(&["a.txt", "new.txt"]), "tidy").expect("stash");
        assert_eq!(
            read(&root, "notes/keep.txt"),
            "keep\n",
            "an untracked file not chosen stays"
        );
        assert_eq!(read(&root, "a.txt"), "a\n", "back to HEAD");
        assert!(
            !root.join("new.txt").exists(),
            "the untracked file chosen went with it"
        );
        assert_eq!(read(&root, "b.txt"), "b changed\n", "not chosen, untouched");
        assert!(stash.message.ends_with(": tidy"), "{}", stash.message);
        assert!(stash.message.starts_with("On "), "{}", stash.message);
        assert_eq!(stashes(&root).expect("list"), vec![stash.clone()]);

        apply_stash(&root, &stash).expect("apply");
        assert_eq!(read(&root, "a.txt"), "a changed\n");
        assert_eq!(
            read(&root, "new.txt"),
            "new\n",
            "the untracked file comes back"
        );
        assert_eq!(read(&root, "b.txt"), "b changed\n");
    }

    #[test]
    fn a_deleted_file_and_a_new_file_in_a_folder_are_stashed_and_put_back() {
        let (_scratch, root) = changed("stash-deleted");
        std::fs::remove_file(root.join("a.txt")).expect("delete a");
        std::fs::create_dir(root.join("fresh")).expect("mkdir");
        std::fs::write(root.join("fresh/one.txt"), "one\n").expect("write one");
        let stash = stash_files(&root, &paths(&["a.txt", "fresh/one.txt"]), "").expect("stash");
        assert_eq!(read(&root, "a.txt"), "a\n", "the deleted file is back");
        assert!(
            !root.join("fresh").exists(),
            "the folder the new file leaves empty goes"
        );
        pop_stash(&root, &stash).expect("pop");
        assert!(!root.join("a.txt").exists(), "deleted again");
        assert_eq!(read(&root, "fresh/one.txt"), "one\n");
    }

    #[test]
    fn a_stash_with_no_message_says_what_git_says() {
        let (_scratch, root) = changed("stash-no-message");
        let stash = stash_files(&root, &paths(&["b.txt"]), "  ").expect("stash");
        assert!(stash.message.starts_with("WIP on "), "{}", stash.message);
        assert_eq!(read(&root, "b.txt"), "b\n");
    }

    #[test]
    fn apply_keeps_the_stash_pop_drops_it_and_drop_loses_its_changes() {
        let (_scratch, root) = changed("stash-apply-pop-drop");
        let first = stash_files(&root, &paths(&["a.txt"]), "first").expect("first");
        let second = stash_files(&root, &paths(&["b.txt"]), "second").expect("second");
        let listed = stashes(&root).expect("list");
        assert_eq!(
            listed
                .iter()
                .map(|s| (s.index, s.message.ends_with("second")))
                .collect::<Vec<_>>(),
            vec![(0, true), (1, false)],
            "the newest first"
        );

        // `first` is found by its id, though it is now the second in the list.
        apply_stash(&root, &first).expect("apply");
        assert_eq!(read(&root, "a.txt"), "a changed\n");
        assert_eq!(stashes(&root).expect("list").len(), 2, "apply keeps it");

        std::fs::write(root.join("a.txt"), "a\n").expect("undo the apply");
        pop_stash(&root, &listed[1]).expect("pop");
        assert_eq!(read(&root, "a.txt"), "a changed\n");
        let left = stashes(&root).expect("list");
        assert_eq!(left.len(), 1, "pop drops it");
        assert_eq!(left[0].id, second.id);

        drop_stash(&root, &left[0]).expect("drop");
        assert!(stashes(&root).expect("list").is_empty());
        assert_eq!(read(&root, "b.txt"), "b\n", "its changes are gone with it");
    }

    #[test]
    fn a_stash_no_longer_there_is_not_taken_for_another() {
        let (_scratch, root) = changed("stash-gone");
        let kept = stash_files(&root, &paths(&["a.txt"]), "kept").expect("kept");
        let gone = StashEntry {
            index: 0,
            message: kept.message.clone(),
            id: "0".repeat(40),
        };
        assert!(drop_stash(&root, &gone).is_err());
        assert!(pop_stash(&root, &gone).is_err());
        assert_eq!(
            stashes(&root).expect("list"),
            vec![kept],
            "the stash at its place is left alone"
        );
    }

    #[test]
    fn nothing_to_stash_and_a_merge_in_progress_are_refused() {
        let (_scratch, root) = changed("stash-refused");
        assert!(stash_files(&root, &[], "none").is_err(), "no file chosen");
        stash_files(&root, &paths(&["a.txt"]), "a").expect("stash");
        assert!(
            stash_files(&root, &paths(&["a.txt"]), "again").is_err(),
            "a.txt has no changes now"
        );

        let merging = crate::testing::stopped_merge("stash-merging");
        let error =
            stash_files(&merging.0, &paths(&["app.rs"]), "conflicted").expect_err("refused");
        assert!(error.contains("merge"), "{error}");

        // Resolved but not committed: the stash would carry the merge's changes off without it.
        std::fs::write(merging.0.join("app.rs"), "a\nours\nc\n").expect("resolve");
        let repo = Repository::open(&merging.0).expect("open");
        let mut index = repo.index().expect("index");
        index
            .add_path(Path::new("app.rs"))
            .expect("stage");
        index.write().expect("write index");
        let error = stash_files(&merging.0, &paths(&["app.rs"]), "resolved").expect_err("refused");
        assert!(error.contains("merge"), "{error}");
        assert_eq!(
            read(&merging.0, "app.rs"),
            "a\nours\nc\n",
            "nothing was touched"
        );
    }

    #[test]
    fn a_file_named_like_a_pattern_stashes_itself_alone() {
        // `x[1].txt` is a pattern that matches `x1.txt`: the paths are taken as they are.
        let (_scratch, root) = changed("stash-pattern-name");
        std::fs::write(root.join("x[1].txt"), "brackets\n").expect("write");
        std::fs::write(root.join("x1.txt"), "plain\n").expect("write");
        stash_files(&root, &paths(&["x[1].txt"]), "").expect("stash");
        assert!(!root.join("x[1].txt").exists());
        assert!(
            root.join("x1.txt").exists(),
            "not chosen, though `x[1].txt` matches it as a pattern"
        );
    }

    #[test]
    fn a_repository_with_no_stash_lists_none() {
        let (_scratch, root) = changed("stash-none");
        assert!(stashes(&root).expect("list").is_empty());
    }
}
