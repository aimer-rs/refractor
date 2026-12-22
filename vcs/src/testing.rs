//! Repositories in a known state, for the tests of this crate and, behind `test-util`, of the crates
//! above it.

use std::path::Path;

use git2::Repository;
use refractor_base::scratch::Scratch;

/// A repository in a new scratch folder `tag`, stopped in the middle of merging `feature`: `app.rs`
/// conflicts (`a`, then `ours` against `theirs`, then `c`, with git's markers in the working file),
/// and `other.txt` was merged cleanly from `feature`. `HEAD` is the commit merged into, and
/// `MERGE_HEAD` is `feature`'s.
pub fn stopped_merge(tag: &str) -> Scratch {
    stopped_merge_ids(tag).0
}

/// [`stopped_merge`], with `HEAD` before the merge and `feature`'s commit.
pub(crate) fn stopped_merge_ids(tag: &str) -> (Scratch, git2::Oid, git2::Oid) {
    let scratch = Scratch::new(tag);
    let repo = Repository::init(&scratch.0).expect("init repo");
    let base = commit_files(
        &repo,
        &[("app.rs", "a\nbase\nc\n"), ("other.txt", "one\n")],
        "base",
        &[],
    );
    let base = repo.find_commit(base).expect("base");
    repo.branch("feature", &base, false)
        .expect("feature branch");
    let ours = commit_files(&repo, &[("app.rs", "a\nours\nc\n")], "ours", &[&base]);
    // `master` or `main`, whatever the machine's git configuration names the first branch.
    let home = repo
        .head()
        .expect("head")
        .name()
        .expect("branch name")
        .to_owned();

    repo.set_head("refs/heads/feature")
        .expect("switch to feature");
    repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
        .expect("checkout feature");
    let theirs = commit_files(
        &repo,
        &[("app.rs", "a\ntheirs\nc\n"), ("other.txt", "one\ntwo\n")],
        "theirs",
        &[&base],
    );
    repo.set_head(&home).expect("switch back");
    repo.checkout_head(Some(git2::build::CheckoutBuilder::new().force()))
        .expect("checkout ours");

    let annotated = repo
        .find_annotated_commit(theirs)
        .expect("annotated");
    repo.merge(&[&annotated], None, None)
        .expect("merge stops on the conflict");
    assert!(
        repo.index().expect("index").has_conflicts(),
        "the merge must stop on app.rs"
    );
    (scratch, ours, theirs)
}

/// Writes `files` into the working folder of `repo`, stages them and commits them on `HEAD` with
/// `parents`.
pub(crate) fn commit_files(
    repo: &Repository,
    files: &[(&str, &str)],
    message: &str,
    parents: &[&git2::Commit],
) -> git2::Oid {
    let sig = git2::Signature::now("Test", "test@example.com").expect("signature");
    let workdir = repo.workdir().expect("workdir").to_path_buf();
    let mut index = repo.index().expect("index");
    for (name, text) in files {
        std::fs::write(workdir.join(name), text).expect("write file");
        index.add_path(Path::new(name)).expect("add");
    }
    index.write().expect("write index");
    let tree = repo
        .find_tree(index.write_tree().expect("tree"))
        .expect("find tree");
    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, parents)
        .expect("commit")
}
