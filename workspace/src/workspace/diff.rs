//! Diff tab state and actions on [`Workspace`].

use std::path::{Path, PathBuf};

use refractor_git::Change;
use refractor_git::conflict::{
    ConflictFileContent, has_conflict_markers, load_conflict_content, stage_resolved_file,
};
use refractor_git::diff::{
    DiffFileContent, commit_changed_files, commit_diff_content, working_tree_diff_content,
};
use refractor_git::operations::{ChangedFile, CommitSummary, changed_files};
use refractor_text::diff::FileDiff;
use refractor_text::merge::MergeModel;

use super::Workspace;

/// Layout mode of the diff viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffViewMode {
    #[default]
    SideBySide,
    Unified,
}

/// Which revisions a [`DiffSession`] compares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSource {
    /// Uncommitted changes: `HEAD` vs working tree (or live unsaved editor buffer).
    WorkingTree,
    /// A single outgoing commit: first parent vs `id`.
    Commit {
        id: String,
        short_id: String,
        message: String,
    },
}

/// State of the Diff editor tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSession {
    pub source: DiffSource,
    pub files: Vec<ChangedFile>,
    pub current_file: usize,
    pub mode: DiffViewMode,
    pub collapse_unchanged: bool,
    /// Incremented whenever the active file or source changes so the UI reloads the diff.
    pub revision: u64,
}

impl DiffSession {
    pub fn current_entry(&self) -> Option<&ChangedFile> {
        self.files.get(self.current_file)
    }

    /// Short title displayed on the editor tab bar.
    pub fn tab_title(&self) -> String {
        match &self.source {
            DiffSource::WorkingTree => {
                if let Some(entry) = self.current_entry() {
                    let name = entry
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Diff");
                    if entry.change == Change::Conflict {
                        format!("Merge: {name}")
                    } else {
                        format!("Diff: {name}")
                    }
                } else {
                    "Diff".to_string()
                }
            }
            DiffSource::Commit { short_id, .. } => format!("Diff: {short_id}"),
        }
    }
}

/// Loaded and computed diff payload for the currently selected file in [`DiffSession`].
#[derive(Clone, Debug)]
pub enum LoadedDiff {
    Text {
        rel_path: PathBuf,
        abs_path: PathBuf,
        left_label: String,
        right_label: String,
        diff: FileDiff,
    },
    Conflict {
        rel_path: PathBuf,
        abs_path: PathBuf,
        ours_label: String,
        theirs_label: String,
        model: MergeModel,
    },
    Binary {
        rel_path: PathBuf,
        abs_path: PathBuf,
        left_label: String,
        right_label: String,
    },
    Error {
        rel_path: PathBuf,
        message: String,
    },
    Empty,
}

impl Workspace {
    /// Whether the Diff tab is currently active.
    pub fn diff_active(&self) -> bool {
        self.diff_open && self.active == Some(Self::DIFF_TAB)
    }

    /// Title of the Diff tab, if open.
    pub fn diff_tab_title(&self) -> Option<String> {
        self.diff_open
            .then(|| {
                self.diff_session
                    .as_ref()
                    .map(DiffSession::tab_title)
                    .unwrap_or_else(|| "Diff".to_string())
            })
    }

    /// Opens (or updates) the Diff tab comparing `HEAD` vs the working tree, focused on
    /// `target_rel` within `files`.
    pub fn open_working_tree_diff(&mut self, target_rel: &Path, files: Vec<ChangedFile>) {
        let current_file = files
            .iter()
            .position(|f| f.path == target_rel)
            .unwrap_or(0);
        let (mode, collapse, rev) = self
            .diff_session
            .as_ref()
            .map(|s| (s.mode, s.collapse_unchanged, s.revision + 1))
            .unwrap_or((DiffViewMode::SideBySide, false, 1));
        self.diff_session = Some(DiffSession {
            source: DiffSource::WorkingTree,
            files,
            current_file,
            mode,
            collapse_unchanged: collapse,
            revision: rev,
        });
        self.diff_open = true;
        self.active = Some(Self::DIFF_TAB);
    }

    /// Opens (or updates) the Diff tab for a `commit`, listing all files it changed.
    pub fn open_commit_diff(&mut self, commit: &CommitSummary) {
        self.open_commit_diff_at(commit, None);
    }

    /// Opens (or updates) the Diff tab for a `commit`, focused on `target_rel`.
    pub fn open_commit_file_diff(&mut self, commit: &CommitSummary, target_rel: &Path) {
        self.open_commit_diff_at(commit, Some(target_rel));
    }

    fn open_commit_diff_at(&mut self, commit: &CommitSummary, target_rel: Option<&Path>) {
        let files = match commit_changed_files(&self.root, &commit.id) {
            Ok(files) => files,
            Err(err) => {
                self.notify_error(format!("Could not load commit diff: {err}"));
                return;
            }
        };
        let current_file = target_rel
            .and_then(|rel| files.iter().position(|f| f.path == rel))
            .unwrap_or(0);
        let (mode, collapse, rev) = self
            .diff_session
            .as_ref()
            .map(|s| (s.mode, s.collapse_unchanged, s.revision + 1))
            .unwrap_or((DiffViewMode::SideBySide, false, 1));
        self.diff_session = Some(DiffSession {
            source: DiffSource::Commit {
                id: commit.id.clone(),
                short_id: commit.short_id.clone(),
                message: commit.message.clone(),
            },
            files,
            current_file,
            mode,
            collapse_unchanged: collapse,
            revision: rev,
        });
        self.diff_open = true;
        self.active = Some(Self::DIFF_TAB);
    }

    /// Steps to the previous (`-1`) or next (`+1`) changed file in the current diff session.
    pub fn diff_step_file(&mut self, delta: isize) {
        let Some(session) = self.diff_session.as_mut() else {
            return;
        };
        if session.files.is_empty() {
            return;
        }
        let len = session.files.len() as isize;
        let next = (session.current_file as isize + delta).rem_euclid(len) as usize;
        if next != session.current_file {
            session.current_file = next;
            session.revision += 1;
        }
    }

    /// Switches between side-by-side and unified diff modes.
    pub fn diff_set_mode(&mut self, mode: DiffViewMode) {
        if let Some(session) = self.diff_session.as_mut() {
            session.mode = mode;
        }
    }

    /// Toggles collapsing of unchanged context regions.
    pub fn diff_toggle_collapse(&mut self) {
        if let Some(session) = self.diff_session.as_mut() {
            session.collapse_unchanged = !session.collapse_unchanged;
        }
    }

    /// Opens the 3-pane conflict resolver tab for `abs_path` (called from the editor conflict
    /// banner or other entry points outside the Git panel).
    pub fn open_conflict_resolver(&mut self, abs_path: &Path) {
        let rel_path = abs_path
            .strip_prefix(&self.root)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| {
                abs_path
                    .file_name()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| abs_path.to_path_buf())
            });
        let mut files = changed_files(&self.root).unwrap_or_default();
        if !files.iter().any(|f| f.path == rel_path) {
            files.push(ChangedFile {
                path: rel_path.clone(),
                absolute_path: abs_path.to_path_buf(),
                change: Change::Conflict,
                staged: false,
            });
        }
        self.open_working_tree_diff(&rel_path, files);
    }

    /// Writes `resolved_text` to `abs_path`, reloads any matching open document, stages the file
    /// in git to mark the conflict resolved, and updates the active diff session.
    pub fn apply_conflict_resolution(
        &mut self,
        rel_path: &Path,
        abs_path: &Path,
        resolved_text: &str,
    ) -> Result<(), String> {
        std::fs::write(abs_path, resolved_text).map_err(|e| format!("Failed to write file: {e}"))?;

        if let Some(doc) = self.documents.iter().find(|d| d.path == abs_path).cloned() {
            let _ = doc.reload();
        }

        // Stage the resolved file in git (clears conflict stages 1/2/3 in the index).
        if let Err(err) = stage_resolved_file(&self.root, rel_path) {
            // If the workspace is not a git repo (e.g. standalone marker file), keep the file save
            // and report a warning rather than failing the write.
            if !err.contains("could not find repository") {
                return Err(format!("Saved file, but failed to stage in git: {err}"));
            }
        }

        if let Some(session) = self.diff_session.as_mut() {
            if let Some(entry) = session.files.iter_mut().find(|f| f.path == rel_path) {
                entry.change = Change::Modified;
                entry.staged = true;
            }
            session.revision += 1;
        }

        let name = rel_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        self.notify_success(format!("Resolved and staged {name}"));
        Ok(())
    }

    /// Loads the current diff file's content from git (using live unsaved buffer content when
    /// comparing the working tree and the file is open in `Workspace`).
    ///
    /// When the active file is a merge conflict (either in git's index or via inline conflict
    /// markers), returns [`LoadedDiff::Conflict`] so the UI opens the 3-pane merge resolver.
    pub fn load_active_diff(&self) -> LoadedDiff {
        let Some(session) = self.diff_session.as_ref() else {
            return LoadedDiff::Empty;
        };
        let Some(entry) = session.current_entry() else {
            return LoadedDiff::Empty;
        };

        if matches!(session.source, DiffSource::WorkingTree) {
            let live = self
                .documents
                .iter()
                .find(|doc| doc.path == entry.absolute_path)
                .map(|doc| doc.controller.snapshot().to_string());

            let has_markers = live.as_deref().is_some_and(has_conflict_markers)
                || (live.is_none()
                    && std::fs::read_to_string(&entry.absolute_path)
                        .ok()
                        .is_some_and(|s| has_conflict_markers(&s)));

            if entry.change == Change::Conflict || has_markers {
                match load_conflict_content(&self.root, &entry.path, live.as_deref()) {
                    Ok(ConflictFileContent::Text {
                        ours_label,
                        base_text,
                        ours_text,
                        theirs_label,
                        theirs_text,
                        ..
                    }) => {
                        return LoadedDiff::Conflict {
                            rel_path: entry.path.clone(),
                            abs_path: entry.absolute_path.clone(),
                            ours_label,
                            theirs_label,
                            model: MergeModel::compute(
                                base_text.as_deref(),
                                &ours_text,
                                &theirs_text,
                            ),
                        };
                    }
                    Ok(ConflictFileContent::Binary {
                        ours_label,
                        theirs_label,
                    }) => {
                        return LoadedDiff::Binary {
                            rel_path: entry.path.clone(),
                            abs_path: entry.absolute_path.clone(),
                            left_label: ours_label,
                            right_label: theirs_label,
                        };
                    }
                    Err(message) if entry.change == Change::Conflict => {
                        return LoadedDiff::Error {
                            rel_path: entry.path.clone(),
                            message,
                        };
                    }
                    Err(_) => {}
                }
            }

            return match working_tree_diff_content(&self.root, &entry.path, live.as_deref()) {
                Ok(DiffFileContent::Text {
                    left_label,
                    left_text,
                    right_label,
                    right_text,
                }) => LoadedDiff::Text {
                    rel_path: entry.path.clone(),
                    abs_path: entry.absolute_path.clone(),
                    left_label,
                    right_label,
                    diff: FileDiff::compute(&left_text, &right_text),
                },
                Ok(DiffFileContent::Binary {
                    left_label,
                    right_label,
                }) => LoadedDiff::Binary {
                    rel_path: entry.path.clone(),
                    abs_path: entry.absolute_path.clone(),
                    left_label,
                    right_label,
                },
                Err(message) => LoadedDiff::Error {
                    rel_path: entry.path.clone(),
                    message,
                },
            };
        }

        let result = match &session.source {
            DiffSource::Commit { id, .. } => commit_diff_content(&self.root, id, &entry.path),
            DiffSource::WorkingTree => unreachable!(),
        };

        match result {
            Ok(DiffFileContent::Text {
                left_label,
                left_text,
                right_label,
                right_text,
            }) => LoadedDiff::Text {
                rel_path: entry.path.clone(),
                abs_path: entry.absolute_path.clone(),
                left_label,
                right_label,
                diff: FileDiff::compute(&left_text, &right_text),
            },
            Ok(DiffFileContent::Binary {
                left_label,
                right_label,
            }) => LoadedDiff::Binary {
                rel_path: entry.path.clone(),
                abs_path: entry.absolute_path.clone(),
                left_label,
                right_label,
            },
            Err(message) => LoadedDiff::Error {
                rel_path: entry.path.clone(),
                message,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;
    use refractor_git::Change;

    #[test]
    fn diff_tab_opens_navigates_files_and_closes() {
        let scratch = Scratch::new("diff_tab_ws");
        let mut space = Workspace::new(scratch.0.clone());
        let files = vec![
            ChangedFile {
                path: PathBuf::from("a.rs"),
                absolute_path: scratch.0.join("a.rs"),
                change: Change::Modified,
                staged: false,
            },
            ChangedFile {
                path: PathBuf::from("b.rs"),
                absolute_path: scratch.0.join("b.rs"),
                change: Change::Added,
                staged: false,
            },
        ];

        assert!(!space.diff_open);
        space.open_working_tree_diff(Path::new("b.rs"), files);
        assert!(space.diff_open);
        assert!(space.diff_active());
        assert_eq!(space.diff_tab_title().as_deref(), Some("Diff: b.rs"));

        space.diff_step_file(1);
        assert_eq!(space.diff_tab_title().as_deref(), Some("Diff: a.rs"));

        space.diff_set_mode(DiffViewMode::Unified);
        assert_eq!(
            space.diff_session.as_ref().map(|s| s.mode),
            Some(DiffViewMode::Unified)
        );

        space.request_close(Workspace::DIFF_TAB);
        assert!(!space.diff_open);
        assert!(!space.diff_active());
    }

    #[test]
    fn conflict_resolver_loads_markers_and_applies_resolution() {
        let scratch = Scratch::new("conflict_ws");
        let file = scratch.file(
            "main.rs",
            "fn main() {\n<<<<<<< HEAD\n    println!(\"ours\");\n=======\n    println!(\"theirs\");\n>>>>>>> feat\n}\n",
        );
        let mut space = Workspace::new(scratch.0.clone());
        space.open_conflict_resolver(&file);
        assert!(space.diff_active());
        assert_eq!(space.diff_tab_title().as_deref(), Some("Merge: main.rs"));

        let loaded = space.load_active_diff();
        let LoadedDiff::Conflict {
            rel_path,
            abs_path,
            mut model,
            ..
        } = loaded
        else {
            panic!("expected LoadedDiff::Conflict");
        };
        assert_eq!(model.unresolved_conflict_count(), 1);
        model.accept_all_left();
        let resolved = model.result_text();

        space
            .apply_conflict_resolution(&rel_path, &abs_path, &resolved)
            .expect("apply resolution");
        assert_eq!(
            std::fs::read_to_string(&file).expect("read resolved"),
            "fn main() {\n    println!(\"ours\");\n}\n"
        );
        assert_eq!(space.diff_tab_title().as_deref(), Some("Diff: main.rs"));
    }
}
