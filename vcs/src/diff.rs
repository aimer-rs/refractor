//! Loading file revisions from git (`HEAD` vs working tree, or parent commit vs commit) for the
//! diff view.

use std::path::{Path, PathBuf};

use git2::{Delta, Oid, Tree};

use super::Change;
use super::operations::{ChangedFile, open_repo};

/// Loaded content of one side of a file diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffFileContent {
    Text {
        left_label: String,
        left_text: String,
        right_label: String,
        right_text: String,
    },
    Binary {
        left_label: String,
        right_label: String,
    },
}

/// Lists all files changed by commit `commit_id` (compared to its first parent, or an empty tree
/// for a root commit).
pub fn commit_changed_files(dir: &Path, commit_id: &str) -> Result<Vec<ChangedFile>, String> {
    let repo = open_repo(dir)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| "bare repository".to_string())?;
    let oid = Oid::from_str(commit_id).map_err(|e| e.to_string())?;
    let commit = repo
        .find_commit(oid)
        .map_err(|e| e.to_string())?;
    let new_tree = commit.tree().map_err(|e| e.to_string())?;
    let old_tree = commit
        .parent(0)
        .ok()
        .and_then(|parent| parent.tree().ok());

    let diff = repo
        .diff_tree_to_tree(old_tree.as_ref(), Some(&new_tree), None)
        .map_err(|e| e.to_string())?;

    let mut files = Vec::new();
    for delta in diff.deltas() {
        let rel = delta
            .new_file()
            .path()
            .or_else(|| delta.old_file().path());
        let Some(rel) = rel else {
            continue;
        };
        let change = match delta.status() {
            Delta::Added => Change::Added,
            Delta::Deleted => Change::Deleted,
            Delta::Renamed | Delta::Copied => Change::Renamed,
            Delta::Conflicted => Change::Conflict,
            _ => Change::Modified,
        };
        let rel_path = rel.to_path_buf();
        files.push(ChangedFile {
            absolute_path: workdir.join(&rel_path),
            path: rel_path,
            change,
            staged: false,
        });
    }
    Ok(files)
}

/// Loads `HEAD` vs working tree (or `live_buffer` if the file is open in the editor) for
/// `rel_path`.
pub fn working_tree_diff_content(
    dir: &Path,
    rel_path: &Path,
    live_buffer: Option<&str>,
) -> Result<DiffFileContent, String> {
    let repo = open_repo(dir)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| "bare repository".to_string())?;

    let (left_label, left_bytes) = match repo
        .head()
        .ok()
        .and_then(|h| h.peel_to_commit().ok())
    {
        Some(head_commit) => {
            let short = short_oid(head_commit.id());
            let bytes = head_commit
                .tree()
                .ok()
                .and_then(|tree| read_blob_from_tree(&repo, &tree, rel_path))
                .unwrap_or_default();
            (short, bytes)
        }
        None => ("Empty".to_string(), Vec::new()),
    };

    let right_label = "Working Tree".to_string();
    let right_bytes = if let Some(text) = live_buffer {
        text.as_bytes().to_vec()
    } else {
        let abs = workdir.join(rel_path);
        if abs.is_file() {
            std::fs::read(&abs).map_err(|e| e.to_string())?
        } else {
            Vec::new()
        }
    };

    bytes_to_diff_content(left_label, &left_bytes, right_label, &right_bytes)
}

/// Loads parent-commit vs `commit_id` content for `rel_path`.
pub fn commit_diff_content(
    dir: &Path,
    commit_id: &str,
    rel_path: &Path,
) -> Result<DiffFileContent, String> {
    let repo = open_repo(dir)?;
    let oid = Oid::from_str(commit_id).map_err(|e| e.to_string())?;
    let commit = repo
        .find_commit(oid)
        .map_err(|e| e.to_string())?;
    let right_label = short_oid(oid);
    let right_tree = commit.tree().map_err(|e| e.to_string())?;
    let right_bytes = read_blob_from_tree(&repo, &right_tree, rel_path).unwrap_or_default();

    let (left_label, left_bytes) = match commit.parent(0).ok() {
        Some(parent) => {
            let label = short_oid(parent.id());
            let bytes = parent
                .tree()
                .ok()
                .and_then(|tree| read_blob_from_tree(&repo, &tree, rel_path))
                .unwrap_or_default();
            (label, bytes)
        }
        None => ("Empty".to_string(), Vec::new()),
    };

    bytes_to_diff_content(left_label, &left_bytes, right_label, &right_bytes)
}

fn short_oid(oid: Oid) -> String {
    let full = oid.to_string();
    full.get(..8).unwrap_or(&full).to_string()
}

fn read_blob_from_tree(
    repo: &git2::Repository,
    tree: &Tree<'_>,
    rel_path: &Path,
) -> Option<Vec<u8>> {
    let entry = tree.get_path(rel_path).ok()?;
    let blob = repo.find_blob(entry.id()).ok()?;
    Some(blob.content().to_vec())
}

fn bytes_to_diff_content(
    left_label: String,
    left_bytes: &[u8],
    right_label: String,
    right_bytes: &[u8],
) -> Result<DiffFileContent, String> {
    if is_binary(left_bytes) || is_binary(right_bytes) {
        return Ok(DiffFileContent::Binary {
            left_label,
            right_label,
        });
    }
    let left_text = String::from_utf8_lossy(left_bytes).into_owned();
    let right_text = String::from_utf8_lossy(right_bytes).into_owned();
    Ok(DiffFileContent::Text {
        left_label,
        left_text,
        right_label,
        right_text,
    })
}

/// Heuristic matching git's binary check: a NUL byte in the first 8 KiB marks a file as binary.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(8192)];
    sample.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    fn init_repo_with_file(tag: &str, name: &str, content: &str) -> (Scratch, String) {
        let scratch = Scratch::new(tag);
        let repo = git2::Repository::init(&scratch.0).expect("init repo");
        let file = scratch.0.join(name);
        std::fs::write(&file, content).expect("write initial file");
        let mut index = repo.index().expect("index");
        index
            .add_path(Path::new(name))
            .expect("add path");
        let tree_id = index.write_tree().expect("write tree");
        let tree = repo.find_tree(tree_id).expect("find tree");
        let sig = git2::Signature::now("Test", "test@example.com").expect("sig");
        let oid = repo
            .commit(Some("HEAD"), &sig, &sig, "initial", &tree, &[])
            .expect("commit");
        (scratch, oid.to_string())
    }

    #[test]
    fn working_tree_diff_reads_head_and_disk_or_live_buffer() {
        let (scratch, first_oid) = init_repo_with_file("wt_diff", "hello.rs", "fn main() {}\n");
        std::fs::write(
            scratch.0.join("hello.rs"),
            "fn main() { println!(\"hi\"); }\n",
        )
        .expect("modify file");

        let disk = working_tree_diff_content(&scratch.0, Path::new("hello.rs"), None)
            .expect("load disk diff");
        assert_eq!(
            disk,
            DiffFileContent::Text {
                left_label: first_oid[..8].to_string(),
                left_text: "fn main() {}\n".to_string(),
                right_label: "Working Tree".to_string(),
                right_text: "fn main() { println!(\"hi\"); }\n".to_string(),
            }
        );

        let live =
            working_tree_diff_content(&scratch.0, Path::new("hello.rs"), Some("fn unsaved() {}\n"))
                .expect("load live diff");
        assert_eq!(
            live,
            DiffFileContent::Text {
                left_label: first_oid[..8].to_string(),
                left_text: "fn main() {}\n".to_string(),
                right_label: "Working Tree".to_string(),
                right_text: "fn unsaved() {}\n".to_string(),
            }
        );
    }

    #[test]
    fn commit_diff_lists_changed_files_and_loads_parent_vs_commit() {
        let (scratch, first_oid) = init_repo_with_file("commit_diff", "a.rs", "let a = 1;\n");
        let repo = open_repo(&scratch.0).expect("open");
        std::fs::write(scratch.0.join("a.rs"), "let a = 2;\n").expect("edit a.rs");
        std::fs::write(scratch.0.join("b.rs"), "let b = 3;\n").expect("add b.rs");
        let mut index = repo.index().expect("index");
        index
            .add_path(Path::new("a.rs"))
            .expect("add a");
        index
            .add_path(Path::new("b.rs"))
            .expect("add b");
        let tree_id = index.write_tree().expect("write tree");
        let tree = repo.find_tree(tree_id).expect("find tree");
        let parent = repo
            .find_commit(Oid::from_str(&first_oid).expect("oid"))
            .expect("parent");
        let sig = git2::Signature::now("Test", "test@example.com").expect("sig");
        let second_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "second", &tree, &[&parent])
            .expect("second commit")
            .to_string();

        let files = commit_changed_files(&scratch.0, &second_oid).expect("commit files");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, PathBuf::from("a.rs"));
        assert_eq!(files[0].change, Change::Modified);
        assert_eq!(files[1].path, PathBuf::from("b.rs"));
        assert_eq!(files[1].change, Change::Added);

        let content =
            commit_diff_content(&scratch.0, &second_oid, Path::new("a.rs")).expect("diff a");
        assert_eq!(
            content,
            DiffFileContent::Text {
                left_label: first_oid[..8].to_string(),
                left_text: "let a = 1;\n".to_string(),
                right_label: second_oid[..8].to_string(),
                right_text: "let a = 2;\n".to_string(),
            }
        );
    }

    #[test]
    fn binary_file_is_detected() {
        let (scratch, _) = init_repo_with_file("bin_diff", "bin.dat", "text");
        std::fs::write(scratch.0.join("bin.dat"), [0u8, 1, 2, 3]).expect("write bin");
        let content =
            working_tree_diff_content(&scratch.0, Path::new("bin.dat"), None).expect("load");
        assert!(matches!(content, DiffFileContent::Binary { .. }));
    }
}
