//! Loading 3-way merge conflict stages from the git index (with fallback to conflict markers in
//! the working tree) and staging resolved files.

use std::path::Path;

use git2::Repository;

use super::branch_of;
use super::diff::is_binary;
use super::operations::open_repo;

/// Loaded 3-way content for a conflicted file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictFileContent {
    Text {
        ours_label: String,
        base_text: Option<String>,
        ours_text: String,
        theirs_label: String,
        theirs_text: String,
        working_text: String,
    },
    Binary {
        ours_label: String,
        theirs_label: String,
    },
}

/// Result of parsing inline git conflict markers (`<<<<<<<`, optional `|||||||`, `=======`, `>>>>>>>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedConflictMarkers {
    pub ours_label: String,
    pub theirs_label: String,
    pub base_text: Option<String>,
    pub ours_text: String,
    pub theirs_text: String,
}

/// Fast check for whether `text` contains at least one complete git conflict marker block.
pub fn has_conflict_markers(text: &str) -> bool {
    let mut state = 0u8; // 0 = outside, 1 = saw <<<<<<<, 2 = saw =======
    for line in text.lines() {
        let trimmed = line.trim_end_matches('\r');
        match state {
            0 if trimmed.starts_with("<<<<<<<") => state = 1,
            1 if trimmed == "=======" => state = 2,
            2 if trimmed.starts_with(">>>>>>>") => return true,
            _ => {}
        }
    }
    false
}

/// Parses standard 2-way or diff3 3-way conflict markers from `text` into separate `ours`, `theirs`,
/// and optional `base` texts. Returns `None` if no complete conflict block is present.
pub fn parse_conflict_markers(text: &str) -> Option<ParsedConflictMarkers> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Common,
        Ours,
        Base,
        Theirs,
    }

    let mut section = Section::Common;
    let mut ours = String::new();
    let mut base = String::new();
    let mut theirs = String::new();
    let mut saw_base = false;
    let mut conflict_count = 0usize;
    let mut ours_label: Option<String> = None;
    let mut theirs_label: Option<String> = None;

    for raw_line in text.split_inclusive('\n') {
        let stripped = raw_line.trim_end_matches(&['\r', '\n'][..]);
        match section {
            Section::Common => {
                if let Some(rest) = stripped.strip_prefix("<<<<<<<") {
                    let label = rest.trim();
                    if ours_label.is_none() && !label.is_empty() {
                        ours_label = Some(label.to_string());
                    }
                    section = Section::Ours;
                } else {
                    ours.push_str(raw_line);
                    base.push_str(raw_line);
                    theirs.push_str(raw_line);
                }
            }
            Section::Ours => {
                if stripped.starts_with("|||||||") {
                    saw_base = true;
                    section = Section::Base;
                } else if stripped == "=======" {
                    section = Section::Theirs;
                } else {
                    ours.push_str(raw_line);
                }
            }
            Section::Base => {
                if stripped == "=======" {
                    section = Section::Theirs;
                } else {
                    base.push_str(raw_line);
                }
            }
            Section::Theirs => {
                if let Some(rest) = stripped.strip_prefix(">>>>>>>") {
                    let label = rest.trim();
                    if theirs_label.is_none() && !label.is_empty() {
                        theirs_label = Some(label.to_string());
                    }
                    conflict_count += 1;
                    section = Section::Common;
                } else {
                    theirs.push_str(raw_line);
                }
            }
        }
    }

    if conflict_count == 0 || section != Section::Common {
        return None;
    }

    Some(ParsedConflictMarkers {
        ours_label: ours_label.unwrap_or_else(|| "Ours".to_string()),
        theirs_label: theirs_label.unwrap_or_else(|| "Theirs".to_string()),
        base_text: saw_base.then_some(base),
        ours_text: ours,
        theirs_text: theirs,
    })
}

/// Loads the 3-way conflict versions (`base`, `ours`, `theirs`) for `rel_path` from the git index.
///
/// If the file is not currently in git's unmerged index state, falls back to parsing inline
/// conflict markers from `live_buffer` or the working tree file on disk.
pub fn load_conflict_content(
    dir: &Path,
    rel_path: &Path,
    live_buffer: Option<&str>,
) -> Result<ConflictFileContent, String> {
    let repo = open_repo(dir).ok();
    let workdir = repo
        .as_ref()
        .and_then(|r| r.workdir())
        .unwrap_or(dir);

    let working_bytes = if let Some(text) = live_buffer {
        text.as_bytes().to_vec()
    } else {
        let abs = workdir.join(rel_path);
        if abs.is_file() {
            std::fs::read(&abs).map_err(|e| e.to_string())?
        } else {
            Vec::new()
        }
    };

    if let Some(repo) = repo.as_ref()
        && let Ok(index) = repo.index()
    {
        let target_str = rel_path.to_string_lossy();
        let mut found_conflict = None;

        if let Ok(conflicts) = index.conflicts() {
            for conflict in conflicts.flatten() {
                let entry_path = conflict
                    .our
                    .as_ref()
                    .or(conflict.their.as_ref())
                    .or(conflict.ancestor.as_ref())
                    .map(|e| String::from_utf8_lossy(&e.path).into_owned());
                if entry_path.as_deref() == Some(target_str.as_ref()) {
                    found_conflict = Some(conflict);
                    break;
                }
            }
        }

        if let Some(conflict) = found_conflict {
            let ours_label = branch_of(dir)
                .map(|b| format!("Ours ({b})"))
                .unwrap_or_else(|| "Ours".to_string());
            let theirs_label = incoming_label(repo);

            let base_bytes = conflict
                .ancestor
                .as_ref()
                .and_then(|e| read_blob(repo, e.id));
            let ours_bytes = conflict
                .our
                .as_ref()
                .and_then(|e| read_blob(repo, e.id))
                .unwrap_or_default();
            let theirs_bytes = conflict
                .their
                .as_ref()
                .and_then(|e| read_blob(repo, e.id))
                .unwrap_or_default();

            if base_bytes.as_deref().is_some_and(is_binary)
                || is_binary(&ours_bytes)
                || is_binary(&theirs_bytes)
                || is_binary(&working_bytes)
            {
                return Ok(ConflictFileContent::Binary {
                    ours_label,
                    theirs_label,
                });
            }

            let base_text = base_bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
            let ours_text = String::from_utf8_lossy(&ours_bytes).into_owned();
            let theirs_text = String::from_utf8_lossy(&theirs_bytes).into_owned();
            let working_text = String::from_utf8_lossy(&working_bytes).into_owned();

            return Ok(ConflictFileContent::Text {
                ours_label,
                base_text,
                ours_text,
                theirs_label,
                theirs_text,
                working_text,
            });
        }
    }

    if is_binary(&working_bytes) {
        return Ok(ConflictFileContent::Binary {
            ours_label: "Ours".to_string(),
            theirs_label: "Theirs".to_string(),
        });
    }

    let working_text = String::from_utf8_lossy(&working_bytes).into_owned();
    if let Some(parsed) = parse_conflict_markers(&working_text) {
        return Ok(ConflictFileContent::Text {
            ours_label: parsed.ours_label,
            base_text: parsed.base_text,
            ours_text: parsed.ours_text,
            theirs_label: parsed.theirs_label,
            theirs_text: parsed.theirs_text,
            working_text,
        });
    }

    Err("No merge conflict found for this file".to_string())
}

/// Stages `rel_path` in the git index, clearing any unmerged conflict stages and marking the file
/// as resolved.
pub fn stage_resolved_file(dir: &Path, rel_path: &Path) -> Result<(), String> {
    let repo = open_repo(dir)?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| "bare repository".to_string())?;
    let rel = if rel_path.is_absolute() {
        rel_path
            .strip_prefix(workdir)
            .map_err(|e| e.to_string())?
    } else {
        rel_path
    };
    let mut index = repo.index().map_err(|e| e.to_string())?;
    if workdir.join(rel).exists() {
        index.add_path(rel).map_err(|e| e.to_string())?;
    } else {
        index
            .remove_path(rel)
            .map_err(|e| e.to_string())?;
    }
    index.write().map_err(|e| e.to_string())
}

fn read_blob(repo: &Repository, oid: git2::Oid) -> Option<Vec<u8>> {
    let blob = repo.find_blob(oid).ok()?;
    Some(blob.content().to_vec())
}

/// Best-effort label for the incoming side (`MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REBASE_HEAD`).
fn incoming_label(repo: &Repository) -> String {
    let git_dir = repo.path();
    if let Ok(msg) = std::fs::read_to_string(git_dir.join("MERGE_MSG"))
        && let Some(first) = msg.lines().next()
    {
        // Standard git merge messages: `Merge branch 'feature'` or `Merge remote-tracking branch '...'`.
        if let Some(start) = first.find('\'')
            && let Some(end) = first[start + 1..].find('\'')
        {
            let name = &first[start + 1..start + 1 + end];
            if !name.is_empty() {
                return format!("Theirs ({name})");
            }
        }
    }
    for (file, kind) in [
        ("MERGE_HEAD", "Merge"),
        ("REBASE_HEAD", "Rebase"),
        ("CHERRY_PICK_HEAD", "Cherry-pick"),
    ] {
        if let Ok(raw) = std::fs::read_to_string(git_dir.join(file)) {
            let trimmed = raw.trim();
            if trimmed.len() >= 7 {
                return format!("Theirs ({kind} {})", &trimmed[..7]);
            }
        }
    }
    "Theirs".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;
    use crate::operations::changed_files;
    use refractor_base::scratch::Scratch;

    fn make_conflicted_repo(tag: &str) -> Scratch {
        let scratch = Scratch::new(tag);
        let repo = Repository::init(&scratch.0).expect("init repo");
        let sig = git2::Signature::now("Test", "test@example.com").expect("sig");

        // Base commit
        std::fs::write(scratch.0.join("app.rs"), "line1\nbase\nline3\n").expect("write base");
        let base_oid = {
            let mut idx = repo.index().expect("idx");
            idx.add_path(Path::new("app.rs")).expect("add");
            let tree_id = idx.write_tree().expect("tree");
            let tree = repo.find_tree(tree_id).expect("find tree");
            repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
                .expect("base commit")
        };
        let base_commit = repo.find_commit(base_oid).expect("base commit");

        // Create "feature" branch from base and commit their change
        let feature_branch = repo
            .branch("feature", &base_commit, false)
            .expect("feature branch");
        let feature_ref = feature_branch.into_reference();
        let feature_name = feature_ref
            .name()
            .expect("ref name")
            .to_string();

        // Commit ours on HEAD
        std::fs::write(scratch.0.join("app.rs"), "line1\nours\nline3\n").expect("write ours");
        {
            let mut idx = repo.index().expect("idx");
            idx.add_path(Path::new("app.rs")).expect("add");
            let tree_id = idx.write_tree().expect("tree");
            let tree = repo.find_tree(tree_id).expect("find tree");
            repo.commit(Some("HEAD"), &sig, &sig, "ours", &tree, &[&base_commit])
                .expect("ours commit");
        }

        // Create theirs commit on feature branch
        let theirs_blob = repo
            .blob(b"line1\ntheirs\nline3\n")
            .expect("theirs blob");
        let mut tb = repo.treebuilder(None).expect("tb");
        tb.insert("app.rs", theirs_blob, 0o100644)
            .expect("insert");
        let theirs_tree_id = tb.write().expect("write tree");
        let theirs_tree = repo
            .find_tree(theirs_tree_id)
            .expect("find tree");
        let theirs_oid = repo
            .commit(
                Some(&feature_name),
                &sig,
                &sig,
                "theirs",
                &theirs_tree,
                &[&base_commit],
            )
            .expect("theirs commit");

        // Merge theirs into ours, producing a real index conflict and working-tree conflict markers.
        let annotated = repo
            .find_annotated_commit(theirs_oid)
            .expect("annotated commit");
        repo.merge(&[&annotated], None, None)
            .expect("git merge with conflict");
        assert!(
            repo.index().expect("repo idx").has_conflicts(),
            "expected a real merge conflict"
        );

        scratch
    }

    #[test]
    fn loads_three_way_stages_from_git_index_and_stages_resolution() {
        let scratch = make_conflicted_repo("conflict_index");

        let files = changed_files(&scratch.0).expect("changed files");
        assert!(
            files
                .iter()
                .any(|f| f.path == Path::new("app.rs") && f.change == Change::Conflict),
            "app.rs should be reported as Change::Conflict"
        );

        let content = load_conflict_content(&scratch.0, Path::new("app.rs"), None)
            .expect("load conflict content");
        match content {
            ConflictFileContent::Text {
                base_text,
                ours_text,
                theirs_text,
                ..
            } => {
                assert_eq!(base_text.as_deref(), Some("line1\nbase\nline3\n"));
                assert_eq!(ours_text, "line1\nours\nline3\n");
                assert_eq!(theirs_text, "line1\ntheirs\nline3\n");
            }
            ConflictFileContent::Binary { .. } => panic!("expected text conflict"),
        }

        // Write resolved text and stage it
        std::fs::write(scratch.0.join("app.rs"), "line1\nours + theirs\nline3\n")
            .expect("write resolved");
        stage_resolved_file(&scratch.0, Path::new("app.rs")).expect("stage resolved");

        let files_after = changed_files(&scratch.0).expect("changed files after");
        let app = files_after
            .iter()
            .find(|f| f.path == Path::new("app.rs"))
            .expect("app.rs should still appear as staged modified");
        assert_eq!(app.change, Change::Modified);
        assert!(app.staged);
    }

    #[test]
    fn detects_and_parses_standard_and_diff3_conflict_markers() {
        let standard = "top\n<<<<<<< HEAD\nours_line\n=======\ntheirs_line\n>>>>>>> feat\nbottom\n";
        assert!(has_conflict_markers(standard));
        let parsed = parse_conflict_markers(standard).expect("parse standard");
        assert_eq!(parsed.ours_label, "HEAD");
        assert_eq!(parsed.theirs_label, "feat");
        assert_eq!(parsed.base_text, None);
        assert_eq!(parsed.ours_text, "top\nours_line\nbottom\n");
        assert_eq!(parsed.theirs_text, "top\ntheirs_line\nbottom\n");

        let diff3 =
            "top\n<<<<<<< main\nours\n||||||| base\norig\n=======\ntheirs\n>>>>>>> topic\nbottom\n";
        assert!(has_conflict_markers(diff3));
        let parsed3 = parse_conflict_markers(diff3).expect("parse diff3");
        assert_eq!(parsed3.ours_label, "main");
        assert_eq!(parsed3.theirs_label, "topic");
        assert_eq!(parsed3.base_text.as_deref(), Some("top\norig\nbottom\n"));
        assert_eq!(parsed3.ours_text, "top\nours\nbottom\n");
        assert_eq!(parsed3.theirs_text, "top\ntheirs\nbottom\n");

        assert!(!has_conflict_markers("plain code\nno markers here\n"));
        assert_eq!(parse_conflict_markers("plain code\n"), None);
    }
}
