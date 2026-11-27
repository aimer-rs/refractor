//! Diff tab state and actions on [`Workspace`].

use std::path::{Path, PathBuf};

use crate::model::diff::FileDiff;
use crate::services::git::diff::{
    DiffFileContent, commit_changed_files, commit_diff_content, working_tree_diff_content,
};
use crate::services::git::operations::{ChangedFile, CommitSummary};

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
                    format!("Diff: {name}")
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
                self.message = Some(format!("Could not load commit diff: {err}"));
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

    /// Loads the current diff file's content from git (using live unsaved buffer content when
    /// comparing the working tree and the file is open in `Workspace`).
    pub fn load_active_diff(&self) -> LoadedDiff {
        let Some(session) = self.diff_session.as_ref() else {
            return LoadedDiff::Empty;
        };
        let Some(entry) = session.current_entry() else {
            return LoadedDiff::Empty;
        };

        let result = match &session.source {
            DiffSource::WorkingTree => {
                let live = self
                    .documents
                    .iter()
                    .find(|doc| doc.path == entry.absolute_path)
                    .map(|doc| doc.controller.snapshot().to_string());
                working_tree_diff_content(&self.root, &entry.path, live.as_deref())
            }
            DiffSource::Commit { id, .. } => commit_diff_content(&self.root, id, &entry.path),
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
    use crate::model::tree::Scratch;
    use crate::services::git::Change;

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
}
