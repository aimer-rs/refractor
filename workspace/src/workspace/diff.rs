//! Diff tab state and actions on [`Workspace`].

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::input::input::TextSnapshot;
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
        self.diff_open.then(|| {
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

    /// Opens the file `path` as the tree, Quick Open and the Finder ask: in the 3-pane conflict
    /// resolver while git says it conflicts and its text still has git's markers, and in a tab
    /// otherwise. What asks for a place in the file (a definition, a line) opens its text with
    /// [`open`](Self::open), as does the resolver's Edit as Text.
    ///
    /// A file with markers that git does not say conflicts is text: git has no sides to resolve it
    /// from. A file whose markers are gone is text too, though git still says it conflicts until it is
    /// staged: the resolver starts again from git's sides, and would drop what was written by hand.
    pub fn open_or_resolve(&mut self, path: &Path, notify: Rc<dyn Fn()>) -> io::Result<()> {
        if self.still_conflicts(path) {
            self.open_conflict_resolver(path);
            return Ok(());
        }
        self.open(path, notify)
    }

    /// Whether git says `path` conflicts and its text, as open or else as saved, has git's markers.
    /// Only a conflicted file is read, and only when it is opened.
    fn still_conflicts(&self, path: &Path) -> bool {
        if self.change_of(path) != Some(Change::Conflict)
            || refractor_base::image_file::is_image(path)
        {
            return false;
        }
        match self
            .documents
            .iter()
            .find(|document| document.path == path)
        {
            Some(document) => snapshot_has_conflict_markers(&document.controller.snapshot()),
            None => std::fs::read_to_string(path).is_ok_and(|text| has_conflict_markers(&text)),
        }
    }

    /// Writes `resolved_text` to `abs_path`, reloads any matching open document, stages the file
    /// in git to mark the conflict resolved, and updates the active diff session.
    pub fn apply_conflict_resolution(
        &mut self,
        rel_path: &Path,
        abs_path: &Path,
        resolved_text: &str,
    ) -> Result<(), String> {
        std::fs::write(abs_path, resolved_text)
            .map_err(|e| format!("Failed to write file: {e}"))?;

        if let Some(doc) = self
            .documents
            .iter()
            .find(|d| d.path == abs_path)
            .cloned()
        {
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
            if let Some(entry) = session
                .files
                .iter_mut()
                .find(|f| f.path == rel_path)
            {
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

            let has_markers = live
                .as_deref()
                .is_some_and(has_conflict_markers)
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

/// Whether the bytes of `snapshot` from `start` are `marker`. It compares bytes and does not slice the text: seven bytes
/// into a line may be the middle of a character, and a slice there panics. A line stops at its first byte that differs,
/// which for most lines is the first.
fn starts_with(snapshot: &TextSnapshot, start: usize, marker: &[u8; 7]) -> bool {
    marker
        .iter()
        .enumerate()
        .all(|(offset, byte)| snapshot.byte_at(start + offset) == Some(*byte))
}

/// Whether `snapshot` has a block of git's conflict markers: a line starting `<<<<<<<`, then a line
/// that is `=======`, then one starting `>>>>>>>`. Reads the first bytes of each line and copies none
/// of the text.
pub fn snapshot_has_conflict_markers(snapshot: &TextSnapshot) -> bool {
    let mut state = 0u8;
    for i in 0..snapshot.line_count() {
        let range = snapshot.line_range(i);
        let mut end = range.end;
        if end > range.start && snapshot.byte_at(end - 1) == Some(b'\n') {
            end -= 1;
        }
        if end > range.start && snapshot.byte_at(end - 1) == Some(b'\r') {
            end -= 1;
        }
        let len = end.saturating_sub(range.start);
        if len < 7 {
            continue;
        }
        match state {
            0 if starts_with(snapshot, range.start, b"<<<<<<<") => state = 1,
            1 if len == 7 && starts_with(snapshot, range.start, b"=======") => state = 2,
            2 if starts_with(snapshot, range.start, b">>>>>>>") => return true,
            _ => {}
        }
    }
    false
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

    fn notify() -> Rc<dyn Fn()> {
        Rc::new(|| {})
    }

    fn shown_path(space: &Workspace) -> Option<PathBuf> {
        if space.diff_active() {
            return None;
        }
        space
            .active_document()
            .map(|document| document.path.clone())
    }

    #[test]
    fn a_conflicted_file_opens_in_the_resolver_while_it_has_markers_and_as_text_otherwise() {
        let scratch = refractor_git::testing::stopped_merge("open_or_resolve");
        let root = scratch.0.clone();
        let mut space = Workspace::new(root.clone());
        let root = space.root.clone();
        space.set_status(
            &root,
            refractor_git::status_of(&root).expect("a repository"),
        );
        let (app, other) = (root.join("app.rs"), root.join("other.txt"));

        // Conflicted, with git's markers: the resolver, and no tab of its text.
        space
            .open_or_resolve(&app, notify())
            .expect("opens");
        assert!(
            space.diff_active(),
            "app.rs conflicts: it opens in the resolver"
        );
        assert_eq!(space.diff_tab_title().as_deref(), Some("Merge: app.rs"));
        assert!(
            space.documents.is_empty(),
            "the text is not opened beside it"
        );

        // Merged cleanly: its text.
        space
            .open_or_resolve(&other, notify())
            .expect("opens");
        assert_eq!(shown_path(&space), Some(other.clone()));

        // Edit as Text opens the text itself, markers and all.
        space.open(&app, notify()).expect("opens");
        assert_eq!(shown_path(&space), Some(app.clone()));

        // Resolved by hand and not yet saved: git still says it conflicts, but the resolver would start
        // again from git's sides and drop the edit, so its text is shown.
        let document = space
            .active_document()
            .cloned()
            .expect("app.rs is open");
        document
            .controller
            .set_text("a\nours and theirs\nc\n");
        space
            .open_or_resolve(&other, notify())
            .expect("opens");
        space
            .open_or_resolve(&app, notify())
            .expect("opens");
        assert_eq!(
            shown_path(&space),
            Some(app.clone()),
            "the hand edit is shown, not the resolver"
        );
    }

    #[test]
    fn a_file_resolved_by_hand_on_disk_or_with_markers_git_does_not_know_of_opens_as_text() {
        let scratch = refractor_git::testing::stopped_merge("open_or_resolve_text");
        let mut space = Workspace::new(scratch.0.clone());
        let root = space.root.clone();
        let (app, fixture) = (root.join("app.rs"), root.join("fixture.txt"));
        std::fs::write(&app, "a\nours and theirs\nc\n").expect("resolve by hand");
        std::fs::write(&fixture, "<<<<<<< a\nx\n=======\ny\n>>>>>>> b\n").expect("write fixture");
        space.set_status(
            &root,
            refractor_git::status_of(&root).expect("a repository"),
        );
        assert_eq!(
            space.change_of(&app),
            Some(Change::Conflict),
            "git still says it conflicts"
        );

        space
            .open_or_resolve(&app, notify())
            .expect("opens");
        assert_eq!(shown_path(&space), Some(app));
        space
            .open_or_resolve(&fixture, notify())
            .expect("opens");
        assert_eq!(
            shown_path(&space),
            Some(fixture),
            "markers alone are text: git has no sides for them"
        );
    }

    fn has_markers(text: &str) -> bool {
        snapshot_has_conflict_markers(&TextSnapshot::from_text(text))
    }

    #[test]
    fn markers_are_found_in_a_block_with_lf_and_crlf_line_endings() {
        assert!(has_markers(
            "a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> topic\nb\n"
        ));
        assert!(has_markers(
            "<<<<<<< HEAD\r\nx\r\n=======\r\ny\r\n>>>>>>> topic"
        ));
    }

    #[test]
    fn text_without_a_whole_block_has_no_markers() {
        assert!(!has_markers(""));
        assert!(!has_markers("<<<<<<< HEAD\nx\n=======\n"));
        assert!(!has_markers("=======\n>>>>>>> topic\n"));
        assert!(!has_markers(
            "<<<<<<< HEAD\nx\n======= not a divider\ny\n>>>>>>> topic\n"
        ));
        assert!(!has_markers("<<<<<<"));
    }

    /// Regression: a line of 7 bytes or more whose 7th byte falls inside a multi-byte character (a banner of
    /// box-drawing characters, an accented word, an emoji) made the check slice the text in the middle of a
    /// character, which panics, and the editor closed the moment such a file was shown.
    #[test]
    fn a_line_whose_seventh_byte_is_inside_a_character_is_not_a_marker_and_does_not_panic() {
        // `// ` is 3 bytes and each `─` is 3, so the 7th byte of the line is the middle of the 3rd character.
        assert!(!has_markers("fn a() {}\n// ──── Tests ────\nfn b() {}\n"));
        assert!(!has_markers("// ─────\r\n"));
        assert!(!has_markers("ééé─é\n"));
        assert!(!has_markers("😀😀😀\n"));
        // The same lines inside a real block, and a block after them, are still seen.
        assert!(has_markers(
            "// ──── Tests\n<<<<<<< HEAD\n─ééé─é\n=======\n😀😀😀\n>>>>>>> topic\n"
        ));
    }

    #[test]
    fn a_very_long_line_is_read_by_its_start_only() {
        let long = "─".repeat(100_000);
        assert!(!has_markers(&format!("{long}\n")));
        assert!(has_markers(&format!(
            "<<<<<<< {long}\n=======\n>>>>>>> {long}"
        )));
    }
}
