//! Workspace-level file tree operations: creating, renaming, deleting, cutting/copying/pasting, copying paths, and revealing
//! entries in the system's file manager, keeping open documents, LSP notifications, and expanded folders in sync.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::tree_menu::Action as TreeAction;
use crate::tree_ops::{self, FileClipboard};
use crate::tree_prompt::TreePrompt;
use crate::workspace::{SidePanelTab, Workspace, notifier, refresh_status};
use aimer::{FocusNode, ProviderHandle};

impl Workspace {
    /// The floating prompt shared by the file tree, menu bar commands, and prompt card.
    pub fn tree_prompt(&self) -> Rc<TreePrompt> {
        Rc::clone(&self.tree_prompt)
    }

    /// The focus node of the file tree sidebar.
    pub fn tree_focus(&self) -> FocusNode {
        self.tree_focus.clone()
    }

    /// Moves keyboard focus to the active editor document (`CmdOrCtrl+0`).
    pub fn focus_editor(&mut self) {
        if let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Moves keyboard focus to the file tree sidebar (`CmdOrCtrl+1`), switching the sidebar to
    /// `Files` if needed. Does not toggle back to the editor when the file tree is already focused.
    pub fn focus_file_tree(&mut self) {
        self.side_panel_tab = SidePanelTab::Files;
        if self.tree_cursor.is_none() && !self.rows.is_empty() {
            let target_idx = self
                .active_document()
                .and_then(|doc| {
                    self.rows
                        .iter()
                        .position(|row| row.path == doc.path)
                })
                .unwrap_or(0);
            let (path, is_dir) = (
                self.rows[target_idx].path.clone(),
                self.rows[target_idx].is_dir,
            );
            self.select_entry(path, is_dir);
        }
        self.tree_focus.request_focus();
        aimer::events::window::request_animation_frame();
    }

    /// Moves to the previous (`delta < 0`) or next (`delta > 0`) open tab, wrapping around the ends.
    /// Navigates terminal tabs when the terminal viewport has focus, and editor tabs otherwise.
    pub fn step_tab(&mut self, delta: isize) {
        if self.terminal_open && self.terminal_focus.has_focus() {
            if self.terminals.step(delta) {
                self.terminal_focus.request_focus();
                aimer::events::window::request_animation_frame();
            }
            return;
        }
        let mut tabs: Vec<u64> = self
            .documents
            .iter()
            .map(|doc| doc.id)
            .collect();
        if self.diff_open {
            tabs.push(Self::DIFF_TAB);
        }
        if self.settings_open {
            tabs.push(Self::SETTINGS_TAB);
        }
        if tabs.len() < 2 {
            return;
        }
        let current = self
            .active
            .and_then(|id| tabs.iter().position(|&t| t == id))
            .unwrap_or(0);
        let len = tabs.len() as isize;
        let next = ((current as isize + delta).rem_euclid(len)) as usize;
        let next_id = tabs[next];
        let keep_editor_focus = !self.tree_focus.has_focus();
        self.activate(next_id);
        if keep_editor_focus && let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Spawns a new terminal tab when the terminal panel currently has keyboard focus (`CmdOrCtrl+T`).
    pub fn new_terminal_if_focused(&mut self) {
        if self.terminal_open && self.terminal_focus.has_focus() {
            self.new_terminal();
        }
    }

    /// Requests closing the currently active tab (`CmdOrCtrl+W`). Closes (or prompts to confirm
    /// closing when a foreground process is running) the active terminal tab when the terminal
    /// panel has focus, and the active editor tab otherwise.
    pub fn close_active_tab(&mut self) {
        if self.pending_terminal_close.is_some() {
            return;
        }
        if self.terminal_open && self.terminal_focus.has_focus() {
            if let Some(id) = self.active_terminal_id() {
                self.request_close_terminal(id);
            }
            return;
        }
        if let Some(id) = self.active {
            self.request_close(id);
        }
    }

    /// Selects a single entry, clearing any previous multi-selection.
    pub fn select_entry(&mut self, path: PathBuf, is_dir: bool) {
        self.selected_entries.clear();
        self.selected_entries.insert(path.clone());
        self.tree_cursor = Some(path.clone());
        self.selected_entry = Some((path, is_dir));
    }

    /// Toggles `path` in or out of the multi-selection set (Cmd/Ctrl-click).
    pub fn toggle_select_entry(&mut self, path: PathBuf, is_dir: bool) {
        if !self.selected_entries.remove(&path) {
            self.selected_entries.insert(path.clone());
            self.tree_cursor = Some(path.clone());
            self.selected_entry = Some((path, is_dir));
        } else if self
            .selected_entry
            .as_ref()
            .is_some_and(|(anchor, _)| anchor == &path)
        {
            self.selected_entry = self
                .rows
                .iter()
                .find(|row| self.selected_entries.contains(&row.path))
                .map(|row| (row.path.clone(), row.is_dir));
            self.tree_cursor = self
                .selected_entry
                .as_ref()
                .map(|(p, _)| p.clone());
        }
    }

    /// Selects the contiguous range of visible tree rows between the current anchor and `path` (Shift-click / Shift-arrow).
    pub fn select_range_to(&mut self, path: PathBuf, is_dir: bool) {
        let Some((anchor_path, _)) = &self.selected_entry else {
            self.select_entry(path, is_dir);
            return;
        };
        let start = self
            .rows
            .iter()
            .position(|row| &row.path == anchor_path);
        let end = self
            .rows
            .iter()
            .position(|row| row.path == path);
        match (start, end) {
            (Some(a), Some(b)) => {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                self.selected_entries.clear();
                for row in &self.rows[lo..=hi] {
                    self.selected_entries.insert(row.path.clone());
                }
                self.tree_cursor = Some(path);
            }
            _ => self.select_entry(path, is_dir),
        }
    }

    /// Clears the file tree selection (both multi-selection and anchor).
    pub fn clear_selection(&mut self) {
        self.selected_entries.clear();
        self.selected_entry = None;
        self.tree_cursor = None;
    }

    /// The index of the current keyboard cursor row in `self.rows`, falling back to the selection anchor or active document.
    pub fn tree_cursor_index(&self) -> Option<usize> {
        let target = self
            .tree_cursor
            .as_deref()
            .or_else(|| {
                self.selected_entry
                    .as_ref()
                    .map(|(p, _)| p.as_path())
            })
            .or_else(|| self.active_document().map(|d| d.path.as_path()))?;
        self.rows
            .iter()
            .position(|row| row.path == target)
    }

    /// Moves the file tree cursor by `delta` rows (`Up`/`Down`/`PageUp`/`PageDown`), optionally extending the selection (`Shift`).
    /// Returns the newly selected row index so the view can scroll it into sight.
    pub fn navigate_tree(&mut self, delta: isize, extend: bool) -> Option<usize> {
        let len = self.rows.len();
        if len == 0 {
            return None;
        }
        let next = match self.tree_cursor_index() {
            Some(current) => current
                .saturating_add_signed(delta)
                .min(len - 1),
            None if delta >= 0 => 0,
            None => len - 1,
        };
        let (path, is_dir) = (self.rows[next].path.clone(), self.rows[next].is_dir);
        if extend {
            self.select_range_to(path, is_dir);
        } else {
            self.select_entry(path, is_dir);
        }
        Some(next)
    }

    /// Moves the file tree cursor to the first (`end == false`, `Home`) or last (`end == true`, `End`) visible row.
    pub fn navigate_tree_edge(&mut self, end: bool, extend: bool) -> Option<usize> {
        let len = self.rows.len();
        if len == 0 {
            return None;
        }
        let next = if end { len - 1 } else { 0 };
        let (path, is_dir) = (self.rows[next].path.clone(), self.rows[next].is_dir);
        if extend {
            self.select_range_to(path, is_dir);
        } else {
            self.select_entry(path, is_dir);
        }
        Some(next)
    }

    /// Handles `Right` arrow on the file tree: expands a collapsed folder, or moves to the first child of an expanded folder.
    pub fn tree_expand_or_descend(&mut self) -> Option<usize> {
        let index = self.tree_cursor_index()?;
        let row = &self.rows[index];
        if !row.is_dir {
            return None;
        }
        if !row.expanded {
            let path = row.path.clone();
            self.toggle(&path);
            return Some(index);
        }
        if let Some(child) = self.rows.get(index + 1)
            && child.depth > row.depth
        {
            let (path, is_dir) = (child.path.clone(), child.is_dir);
            self.select_entry(path, is_dir);
            return Some(index + 1);
        }
        None
    }

    /// Handles `Left` arrow on the file tree: collapses an expanded folder, or moves to the enclosing parent folder.
    pub fn tree_collapse_or_ascend(&mut self) -> Option<usize> {
        let index = self.tree_cursor_index()?;
        let row = &self.rows[index];
        if row.is_dir && row.expanded {
            let path = row.path.clone();
            self.toggle(&path);
            return Some(index);
        }
        let depth = row.depth;
        if depth == 0 {
            return None;
        }
        let parent_idx = (0..index)
            .rev()
            .find(|&i| self.rows[i].depth < depth)?;
        let (path, is_dir) = (
            self.rows[parent_idx].path.clone(),
            self.rows[parent_idx].is_dir,
        );
        self.select_entry(path, is_dir);
        Some(parent_idx)
    }

    /// Selects every currently visible row in the file tree (`CmdOrCtrl+A`).
    pub fn select_all_tree(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        self.selected_entries.clear();
        for row in self.rows.iter() {
            self.selected_entries.insert(row.path.clone());
        }
        if self.selected_entry.is_none() {
            let first = &self.rows[0];
            self.selected_entry = Some((first.path.clone(), first.is_dir));
        }
        if self.tree_cursor.is_none() {
            self.tree_cursor = self.rows.last().map(|r| r.path.clone());
        }
    }

    /// Activates the currently selected tree row (`Enter` / `Space`): toggles a folder, or opens a file as
    /// [`open_or_resolve`](Self::open_or_resolve) does (focusing its text when `focus_editor` is `true`).
    pub fn activate_selected_tree_row(&mut self, notify: Rc<dyn Fn()>, focus_editor: bool) {
        let Some(index) = self.tree_cursor_index() else {
            return;
        };
        let (path, is_dir) = (self.rows[index].path.clone(), self.rows[index].is_dir);
        if is_dir {
            self.toggle(&path);
        } else if self.open_or_resolve(&path, notify).is_ok() && focus_editor {
            if let Some(doc) = self.active_document() {
                doc.focus.request_focus();
            }
        }
    }

    /// Ensures `path` is selected before opening a context menu: keeps the multi-selection if `path` is already part of it,
    /// otherwise switches to single-selecting `path`.
    pub fn ensure_selected_for_context_menu(&mut self, path: PathBuf, is_dir: bool) {
        if !self.selected_entries.contains(&path) {
            self.select_entry(path, is_dir);
        }
    }

    /// Whether `path` is currently selected in the file tree.
    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected_entries.contains(path)
    }

    /// Selected entries in visible tree order (falling back to any selected paths not currently expanded).
    pub fn selected_entries_list(&self) -> Vec<(PathBuf, bool)> {
        let mut ordered: Vec<(PathBuf, bool)> = self
            .rows
            .iter()
            .filter(|row| self.selected_entries.contains(&row.path))
            .map(|row| (row.path.clone(), row.is_dir))
            .collect();
        for path in &self.selected_entries {
            if !ordered.iter().any(|(p, _)| p == path) && path.symlink_metadata().is_ok() {
                ordered.push((path.clone(), path.is_dir()));
            }
        }
        ordered
    }

    /// Marks `paths` as currently being dragged so their rows render at lower opacity.
    pub fn set_dragging(&mut self, paths: Vec<PathBuf>) {
        self.dragging_paths = paths.into_iter().collect();
    }

    /// Clears the active drag visual state.
    pub fn clear_dragging(&mut self) {
        self.dragging_paths.clear();
    }

    /// Whether `path` is currently being dragged.
    pub fn is_dragging(&self, path: &Path) -> bool {
        self.dragging_paths.contains(path)
    }

    /// The entry that File menu commands act on: the last selected tree entry if it still exists, otherwise the active document.
    pub fn target_for_menu_bar(&self) -> Option<(PathBuf, bool)> {
        if let Some((path, is_dir)) = &self.selected_entry
            && path.symlink_metadata().is_ok()
        {
            return Some((path.clone(), *is_dir));
        }
        self.active_document()
            .map(|doc| (doc.path.clone(), false))
    }

    /// Expands `dir` and every ancestor between `self.root` and `dir` so entries inside `dir` are visible in the tree.
    pub fn expand(&mut self, dir: &Path) {
        if dir == self.root || !dir.starts_with(&self.root) {
            return;
        }
        let mut cursor = Some(dir);
        while let Some(current) = cursor {
            if current == self.root {
                break;
            }
            self.expanded.insert(current.to_path_buf());
            cursor = current.parent();
        }
    }

    /// Shows `path` in the file tree and selects it: the folders above it are opened, and so is the folder if `path` is one, so
    /// what is in it is shown. The tree is brought to the front of the side panel. It is not scrolled to: the tree does that for
    /// what it moves itself. Returns `false`, and changes nothing, for a path that is not in the folder or is not there, and for
    /// the folder itself, which is the whole tree.
    pub fn reveal_in_tree(&mut self, path: &Path) -> bool {
        if path == self.root || !path.starts_with(&self.root) {
            return false;
        }
        let Ok(metadata) = std::fs::metadata(path) else {
            return false;
        };
        let is_dir = metadata.is_dir();
        self.expand(if is_dir {
            path
        } else {
            path.parent().unwrap_or(path)
        });
        self.side_panel_tab = SidePanelTab::Files;
        self.refresh();
        self.select_entry(path.to_path_buf(), is_dir);
        true
    }

    /// Stages `paths` on the file tree clipboard for Cut (`cut == true`) or Copy (`cut == false`).
    pub fn copy_to_clipboard(&mut self, paths: Vec<PathBuf>, cut: bool) {
        let pruned = tree_ops::prune_descendants(&paths);
        if pruned.is_empty() {
            self.clipboard = None;
        } else {
            self.clipboard = Some(FileClipboard { paths: pruned, cut });
        }
    }

    /// Whether the file tree clipboard currently holds any entries to paste.
    pub fn can_paste(&self) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clip| !clip.paths.is_empty())
    }

    /// Whether `path` is currently staged for Cut, so its row can be dimmed.
    pub fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clip| clip.cut && clip.paths.iter().any(|p| p == path))
    }

    /// Creates a new file `name` inside `dir`, expands `dir`, refreshes the tree, notifies the LSP
    /// of the new file on disk, and opens it in a tab.
    pub fn create_file(
        &mut self,
        dir: &Path,
        name: &str,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<PathBuf> {
        let created = tree_ops::create_file(dir, name)?;
        self.lsp.notify_watched_files(vec![(
            created.clone(),
            refractor_lsp::WatchEventKind::Created,
        )]);
        self.expand(dir);
        self.select_entry(created.clone(), false);
        self.refresh();
        let _ = self.open(&created, notify);
        Ok(created)
    }

    /// Creates a new folder `name` inside `dir`, expands `dir`, notifies the LSP, and refreshes the tree.
    pub fn create_folder(&mut self, dir: &Path, name: &str) -> io::Result<PathBuf> {
        let created = tree_ops::create_folder(dir, name)?;
        self.lsp.notify_watched_files(vec![(
            created.clone(),
            refractor_lsp::WatchEventKind::Created,
        )]);
        self.expand(dir);
        self.select_entry(created.clone(), true);
        self.refresh();
        Ok(created)
    }

    /// Renames `old` to `new_name`, keeping open documents (including unsaved edits), LSP VFS,
    /// expanded folders, and selection in sync.
    pub fn rename_path(
        &mut self,
        old: &Path,
        new_name: &str,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<PathBuf> {
        let old_paths = collect_watch_paths(old);
        let new_path = tree_ops::rename_entry(old, new_name)?;
        let mut watch_events: Vec<_> = old_paths
            .into_iter()
            .map(|p| (p, refractor_lsp::WatchEventKind::Deleted))
            .collect();
        watch_events.extend(
            collect_watch_paths(&new_path)
                .into_iter()
                .map(|p| (p, refractor_lsp::WatchEventKind::Created)),
        );
        self.lsp.notify_watched_files(watch_events);
        self.remap_after_move(old, &new_path, notify);
        self.refresh();
        Ok(new_path)
    }

    /// Deletes `path` from disk, closing any open tabs at or inside `path`, pruning expanded folders, and refreshing the tree.
    pub fn delete_path(&mut self, path: &Path) -> io::Result<()> {
        self.delete_paths(&[path.to_path_buf()])
    }

    /// Deletes all `paths` (pruning nested descendants first), closing any open tabs inside them,
    /// notifying the LSP, and refreshing the tree.
    pub fn delete_paths(&mut self, paths: &[PathBuf]) -> io::Result<()> {
        let pruned = tree_ops::prune_descendants(paths);
        let mut watch_events = Vec::new();
        for path in &pruned {
            let deleted_paths = collect_watch_paths(path);
            tree_ops::delete_entry(path)?;
            watch_events.extend(
                deleted_paths
                    .into_iter()
                    .map(|p| (p, refractor_lsp::WatchEventKind::Deleted)),
            );
            let affected: Vec<u64> = self
                .documents
                .iter()
                .filter(|doc| doc.path == *path || doc.path.starts_with(path))
                .map(|doc| doc.id)
                .collect();
            for id in affected {
                self.close(id);
            }
            self.expanded
                .retain(|entry| entry != path && !entry.starts_with(path));
            self.selected_entries
                .retain(|entry| entry != path && !entry.starts_with(path));
            if self
                .selected_entry
                .as_ref()
                .is_some_and(|(selected, _)| selected == path || selected.starts_with(path))
            {
                self.selected_entry = None;
            }
            if let Some(clip) = &mut self.clipboard {
                clip.paths
                    .retain(|entry| entry != path && !entry.starts_with(path));
                if clip.paths.is_empty() {
                    self.clipboard = None;
                }
            }
        }
        self.lsp.notify_watched_files(watch_events);
        self.refresh();
        Ok(())
    }

    /// Pastes the entries on the file tree clipboard into `dest_dir` (moving on Cut, copying on Copy).
    pub fn paste_into(
        &mut self,
        dest_dir: &Path,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<Vec<PathBuf>> {
        let Some(clip) = self.clipboard.clone() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "nothing to paste",
            ));
        };
        let sources = tree_ops::prune_descendants(&clip.paths);
        if sources.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "nothing to paste",
            ));
        }
        let mut results = Vec::with_capacity(sources.len());
        let mut watch_events = Vec::new();
        if clip.cut {
            for src in &sources {
                let old_paths = collect_watch_paths(src);
                let moved = tree_ops::move_entry(src, dest_dir)?;
                watch_events.extend(
                    old_paths
                        .into_iter()
                        .map(|p| (p, refractor_lsp::WatchEventKind::Deleted)),
                );
                watch_events.extend(
                    collect_watch_paths(&moved)
                        .into_iter()
                        .map(|p| (p, refractor_lsp::WatchEventKind::Created)),
                );
                self.remap_after_move(src, &moved, Rc::clone(&notify));
                results.push(moved);
            }
            self.clipboard = None;
        } else {
            for src in &sources {
                let copied = tree_ops::copy_entry(src, dest_dir)?;
                watch_events.extend(
                    collect_watch_paths(&copied)
                        .into_iter()
                        .map(|p| (p, refractor_lsp::WatchEventKind::Created)),
                );
                results.push(copied);
            }
        }
        self.lsp.notify_watched_files(watch_events);
        self.expand(dest_dir);
        self.selected_entries.clear();
        for path in &results {
            self.selected_entries.insert(path.clone());
        }
        if let Some(last) = results.last() {
            self.selected_entry = Some((last.clone(), last.is_dir()));
        }
        self.refresh();
        Ok(results)
    }

    /// Moves `src` into `dest_dir` (e.g. via drag and drop), updating open documents, expanded folders, selection, and tree rows.
    pub fn move_path_to(
        &mut self,
        src: &Path,
        dest_dir: &Path,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<PathBuf> {
        let mut moved = self.move_paths_to(&[src.to_path_buf()], dest_dir, notify)?;
        Ok(moved.pop().expect("one moved path"))
    }

    /// Moves all `sources` into `dest_dir` (pruning nested descendants first), updating open documents, expanded folders, and selection.
    pub fn move_paths_to(
        &mut self,
        sources: &[PathBuf],
        dest_dir: &Path,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<Vec<PathBuf>> {
        let pruned = tree_ops::prune_descendants(sources);
        let mut moved_all = Vec::with_capacity(pruned.len());
        let mut watch_events = Vec::new();
        for src in &pruned {
            let old_paths = collect_watch_paths(src);
            let moved = tree_ops::move_entry(src, dest_dir)?;
            watch_events.extend(
                old_paths
                    .into_iter()
                    .map(|p| (p, refractor_lsp::WatchEventKind::Deleted)),
            );
            watch_events.extend(
                collect_watch_paths(&moved)
                    .into_iter()
                    .map(|p| (p, refractor_lsp::WatchEventKind::Created)),
            );
            self.remap_after_move(src, &moved, Rc::clone(&notify));
            moved_all.push(moved);
        }
        self.lsp.notify_watched_files(watch_events);
        self.expand(dest_dir);
        self.selected_entries.clear();
        for path in &moved_all {
            self.selected_entries.insert(path.clone());
        }
        if let Some(last) = moved_all.last() {
            self.selected_entry = Some((last.clone(), last.is_dir()));
        }
        self.refresh();
        Ok(moved_all)
    }

    /// Copies the display strings of `paths` (joined by newlines) to the system clipboard, reporting any error in the status bar.
    pub fn copy_paths_to_clipboard(&mut self, paths: &[PathBuf]) {
        let text = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        match aimer::clipboard::clipboard::set_text(&text) {
            Ok(()) => {}
            Err(error) => {
                self.notify_error(format!("Could not copy path: {error}"));
            }
        }
    }

    /// Reveals `path` in Finder (macOS) or Explorer / file manager (other platforms), reporting any error in the status bar.
    pub fn reveal_in_file_manager(&mut self, path: &Path) {
        let open_directly = path == self.root;
        match tree_ops::reveal_in_file_manager(path, open_directly) {
            Ok(()) => {}
            Err(error) => {
                self.notify_error(format!("Could not reveal {}: {error}", path.display()));
            }
        }
    }

    /// Updates open documents, LSP registrations, expanded folders, selection, and clipboard after `old` moved to `new_path`.
    fn remap_after_move(&mut self, old: &Path, new_path: &Path, notify: Rc<dyn Fn()>) {
        let updated_expanded: Vec<PathBuf> = self
            .expanded
            .iter()
            .map(|entry| {
                tree_ops::remap_path(entry, old, new_path).unwrap_or_else(|| entry.clone())
            })
            .collect();
        self.expanded = updated_expanded.into_iter().collect();

        self.selected_entries = self
            .selected_entries
            .iter()
            .map(|entry| {
                tree_ops::remap_path(entry, old, new_path).unwrap_or_else(|| entry.clone())
            })
            .collect();
        if let Some((selected, is_dir)) = &mut self.selected_entry
            && let Some(remapped) = tree_ops::remap_path(selected, old, new_path)
        {
            *selected = remapped;
            let _ = is_dir;
        }
        if let Some(clip) = &mut self.clipboard {
            for path in &mut clip.paths {
                if let Some(remapped) = tree_ops::remap_path(path, old, new_path) {
                    *path = remapped;
                }
            }
        }

        for index in 0..self.documents.len() {
            let Some(remapped) = tree_ops::remap_path(&self.documents[index].path, old, new_path)
            else {
                continue;
            };
            let previous = Rc::clone(&self.documents[index]);
            let was_active = self.active == Some(previous.id);
            self.lsp.close(&previous.path);

            let new_id = Self::new_document_id();
            let doc = previous.relocated(new_id, &remapped, Rc::clone(&notify));
            // A file that was unlocked stays so, and one that came into the project needs no lock.
            doc.set_read_only(previous.is_read_only() && self.is_library_file(&remapped));
            let (auto_save, weak) = (Rc::clone(&self.auto_save), Rc::downgrade(&doc));
            doc.on_edit(Rc::new(move || {
                if let Some(doc) = weak.upgrade() {
                    let _ = auto_save.edited(&doc);
                }
            }));
            if self.lsp.supports(&remapped) {
                self.lsp
                    .open(&remapped, &doc.controller, Rc::clone(&notify));
            }
            self.set_completion_source(&doc);
            if self.svg_previews.remove(&previous.id) {
                self.svg_previews.insert(new_id);
            }
            self.documents[index] = doc;
            if was_active {
                self.active = Some(new_id);
            }
        }
    }
}

/// Dispatches a file tree menu or File menu bar command against `target` (`Some((path, is_dir))` for an entry, or `None` for the
/// workspace root). When `target` is part of a multi-selection, bulk operations (`Cut`, `Copy`, `CopyPath`, `Delete`) act on all
/// selected entries.
pub fn run_tree_action(
    action: TreeAction,
    target: Option<(PathBuf, bool)>,
    store: &ProviderHandle<Workspace>,
) {
    let (root, prompt, selected) = {
        let space = store.read();
        let selected = match &target {
            Some((path, _)) if space.is_selected(path) && space.selected_entries.len() > 1 => {
                space.selected_entries_list()
            }
            Some(entry) => vec![entry.clone()],
            None => Vec::new(),
        };
        (space.root.clone(), space.tree_prompt(), selected)
    };
    let target_ref = target
        .as_ref()
        .map(|(path, is_dir)| (path.as_path(), *is_dir));

    match action {
        TreeAction::NewFile => {
            let dir = tree_ops::target_dir(&root, target_ref);
            prompt.open_new_file(dir);
        }
        TreeAction::NewFolder => {
            let dir = tree_ops::target_dir(&root, target_ref);
            prompt.open_new_folder(dir);
        }
        TreeAction::Cut => {
            if !selected.is_empty() {
                let paths: Vec<PathBuf> = selected.into_iter().map(|(p, _)| p).collect();
                store.update(|space| space.copy_to_clipboard(paths, true));
            }
        }
        TreeAction::Copy => {
            if !selected.is_empty() {
                let paths: Vec<PathBuf> = selected.into_iter().map(|(p, _)| p).collect();
                store.update(|space| space.copy_to_clipboard(paths, false));
            }
        }
        TreeAction::Paste => {
            let dest_dir = tree_ops::target_dir(&root, target_ref);
            let notify = notifier(store);
            let mut ok = false;
            store.update(|space| match space.paste_into(&dest_dir, notify) {
                Ok(_) => {
                    ok = true;
                }
                Err(error) => {
                    space.notify_error(format!("Could not paste: {error}"));
                }
            });
            if ok {
                refresh_status(store);
            }
        }
        TreeAction::CopyPath => {
            let paths: Vec<PathBuf> = if selected.is_empty() {
                vec![root]
            } else {
                selected.into_iter().map(|(p, _)| p).collect()
            };
            store.update(|space| space.copy_paths_to_clipboard(&paths));
        }
        TreeAction::ShowInFileManager => {
            let path = target.map_or(root, |(path, _)| path);
            store.update(|space| space.reveal_in_file_manager(&path));
        }
        TreeAction::SearchInFolder => {
            // The folder that is the entry, or the one that holds it; the project for none, which a search is anyway.
            let dir = tree_ops::target_dir(&root, target_ref);
            let query = refractor_search::Scope::query_in(&root, &dir);
            let launcher = store.read().search_launcher();
            launcher.launch(query);
        }
        TreeAction::ShowIgnored => store.update(|space| space.toggle_show_ignored()),
        TreeAction::Rename => {
            if selected.len() == 1
                && let Some((path, is_dir)) = selected.into_iter().next()
            {
                let old = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                prompt.open_rename(path, old, is_dir);
            }
        }
        TreeAction::Delete => {
            if !selected.is_empty() {
                let entries = selected
                    .into_iter()
                    .map(|(path, is_dir)| {
                        let name = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |name| name.to_string_lossy().into_owned(),
                        );
                        (path, name, is_dir)
                    })
                    .collect();
                prompt.open_delete_many(entries);
            }
        }
    }
}

/// Collects `path` itself plus any descendant files (skipping `.git` and `target`) so directory
/// moves, renames, copies, and deletions report every affected file to `rust-analyzer`'s VFS.
pub(super) fn collect_watch_paths(path: &Path) -> Vec<PathBuf> {
    let mut out = vec![path.to_path_buf()];
    if !path.is_dir() {
        return out;
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let child = entry.path();
            let name = entry.file_name();
            if name == ".git" || name == "target" {
                continue;
            }
            if child.is_dir() {
                stack.push(child);
            } else {
                out.push(child);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    fn notify() -> Rc<dyn Fn()> {
        Rc::new(|| {})
    }

    #[test]
    fn creating_a_file_expands_its_folder_refreshes_rows_and_opens_it() {
        let scratch = Scratch::new("ws-create-file");
        let dir = scratch.0.join("src");
        std::fs::create_dir(&dir).unwrap();
        let mut space = Workspace::new(scratch.0.clone());

        let created = space
            .create_file(&dir, "lib.rs", notify())
            .unwrap();
        assert!(created.is_file());
        assert_eq!(
            space.active_document().map(|d| d.path.clone()),
            Some(created.clone())
        );
        assert!(
            space
                .rows()
                .iter()
                .any(|row| row.path == created),
            "the parent folder was expanded so the new file is visible"
        );
    }

    #[test]
    fn creating_a_folder_expands_its_parent_and_updates_rows() {
        let scratch = Scratch::new("ws-create-folder");
        let dir = scratch.0.join("src");
        std::fs::create_dir(&dir).unwrap();
        let mut space = Workspace::new(scratch.0.clone());

        let created = space.create_folder(&dir, "nested").unwrap();
        assert!(created.is_dir());
        assert!(
            space
                .rows()
                .iter()
                .any(|row| row.path == created)
        );
    }

    #[test]
    fn renaming_an_open_dirty_file_preserves_its_unsaved_edits_and_active_tab() {
        let scratch = Scratch::new("ws-rename-dirty");
        let old = scratch.file("a.rs", "original");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&old, notify()).unwrap();
        space.documents[0]
            .controller
            .set_text("unsaved edits");
        assert!(space.documents[0].is_dirty());

        let renamed = space
            .rename_path(&old, "b.rs", notify())
            .unwrap();
        assert_eq!(space.documents.len(), 1);
        let active = space.active_document().expect("still active");
        assert_eq!(active.path, renamed);
        assert_eq!(active.name, "b.rs");
        assert_eq!(active.controller.value().text(), "unsaved edits");
        assert!(
            active.is_dirty(),
            "unsaved state is preserved across rename"
        );
    }

    #[test]
    fn revealing_a_file_opens_the_folders_above_it_and_selects_it() {
        let scratch = Scratch::new("ws-reveal-file");
        let file = scratch.file("pkg/sub/mod.rs", "pub fn hi() {}");
        let mut space = Workspace::new(scratch.0.clone());
        space.side_panel_tab = SidePanelTab::Git;
        assert!(space.reveal_in_tree(&file));
        assert_eq!(space.side_panel_tab, SidePanelTab::Files);
        assert!(space.rows().iter().any(|row| row.path == file));
        assert!(space.is_selected(&file));
    }

    #[test]
    fn revealing_a_folder_opens_it_as_well() {
        let scratch = Scratch::new("ws-reveal-folder");
        let file = scratch.file("pkg/sub/mod.rs", "pub fn hi() {}");
        let pkg = scratch.0.join("pkg");
        let mut space = Workspace::new(scratch.0.clone());
        assert!(space.reveal_in_tree(&pkg));
        assert!(
            space
                .rows()
                .iter()
                .any(|row| row.path == pkg.join("sub")),
            "what is in the folder is shown"
        );
        assert!(space.is_selected(&pkg));
        assert!(!space.rows().iter().any(|row| row.path == file));
    }

    #[test]
    fn what_is_outside_the_folder_or_is_not_there_is_not_revealed() {
        let scratch = Scratch::new("ws-reveal-outside");
        scratch.file("a.rs", "");
        let other = Scratch::new("ws-reveal-other");
        let elsewhere = other.file("b.rs", "");
        let mut space = Workspace::new(scratch.0.clone());
        assert!(!space.reveal_in_tree(&elsewhere));
        assert!(!space.reveal_in_tree(&scratch.0.join("missing.rs")));
        assert!(
            !space.reveal_in_tree(&scratch.0),
            "the folder itself is the whole tree"
        );
        assert!(!space.is_selected(&elsewhere));
    }

    #[test]
    fn renaming_a_folder_remaps_open_files_and_expanded_paths_inside_it() {
        let scratch = Scratch::new("ws-rename-folder");
        let file = scratch.file("pkg/sub/mod.rs", "pub fn hi() {}");
        let pkg = scratch.0.join("pkg");
        let sub = pkg.join("sub");
        let mut space = Workspace::new(scratch.0.clone());
        space.expand(&sub);
        space.open(&file, notify()).unwrap();

        let renamed_pkg = space
            .rename_path(&pkg, "core", notify())
            .unwrap();
        let expected_file = renamed_pkg.join("sub/mod.rs");
        assert_eq!(
            space.active_document().map(|d| d.path.clone()),
            Some(expected_file.clone())
        );
        assert!(
            space
                .rows()
                .iter()
                .any(|row| row.path == expected_file),
            "expanded folders inside the renamed folder stay expanded"
        );
    }

    #[test]
    fn deleting_a_folder_closes_open_files_inside_it_and_clears_clipboard() {
        let scratch = Scratch::new("ws-delete-folder");
        let file = scratch.file("temp/a.rs", "fn a() {}");
        let folder = scratch.0.join("temp");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&file, notify()).unwrap();
        space.copy_to_clipboard(vec![file.clone()], true);

        space.delete_path(&folder).unwrap();
        assert!(!folder.exists());
        assert!(space.documents.is_empty());
        assert!(space.active.is_none());
        assert!(!space.can_paste());
    }

    #[test]
    fn cut_and_paste_moves_file_updates_open_tab_and_clears_clipboard() {
        let scratch = Scratch::new("ws-cut-paste");
        let file = scratch.file("a.rs", "hello");
        let dest = scratch.0.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&file, notify()).unwrap();

        space.copy_to_clipboard(vec![file.clone()], true);
        assert!(space.is_cut(&file));

        let moved = space.paste_into(&dest, notify()).unwrap();
        assert_eq!(moved, vec![dest.join("a.rs")]);
        assert!(!file.exists());
        assert!(!space.can_paste(), "cut clears clipboard after paste");
        assert_eq!(
            space.active_document().map(|d| d.path.clone()),
            Some(dest.join("a.rs"))
        );
    }

    #[test]
    fn copy_and_paste_duplicates_file_and_keeps_clipboard_for_repeated_pastes() {
        let scratch = Scratch::new("ws-copy-paste");
        let file = scratch.file("a.rs", "hello");
        let mut space = Workspace::new(scratch.0.clone());

        space.copy_to_clipboard(vec![file.clone()], false);
        assert!(!space.is_cut(&file));

        let first = space.paste_into(&scratch.0, notify()).unwrap();
        assert_eq!(first[0].file_name().unwrap(), "a copy.rs");
        assert!(space.can_paste(), "copy keeps clipboard for further pastes");

        let second = space.paste_into(&scratch.0, notify()).unwrap();
        assert_eq!(second[0].file_name().unwrap(), "a copy 2.rs");
    }

    #[test]
    fn multi_selection_supports_toggle_range_and_bulk_move_and_delete() {
        let scratch = Scratch::new("ws-multi-select");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let c = scratch.file("c.rs", "c");
        let dest = scratch.0.join("dest");
        std::fs::create_dir(&dest).unwrap();
        let mut space = Workspace::new(scratch.0.clone());

        space.select_entry(a.clone(), false);
        space.select_range_to(c.clone(), false);
        assert!(space.is_selected(&a) && space.is_selected(&b) && space.is_selected(&c));

        space.toggle_select_entry(b.clone(), false);
        assert!(!space.is_selected(&b));
        assert_eq!(space.selected_entries.len(), 2);

        // Right-clicking an already-selected item preserves the multi-selection.
        space.ensure_selected_for_context_menu(a.clone(), false);
        assert_eq!(space.selected_entries.len(), 2);

        let moved = space
            .move_paths_to(&[a.clone(), c.clone()], &dest, notify())
            .unwrap();
        assert_eq!(moved, vec![dest.join("a.rs"), dest.join("c.rs")]);
        assert!(!a.exists() && !c.exists());
        assert!(dest.join("a.rs").is_file() && dest.join("c.rs").is_file());

        space.delete_paths(&moved).unwrap();
        assert!(!dest.join("a.rs").exists() && !dest.join("c.rs").exists());

        space.select_entry(b.clone(), false);
        assert!(space.is_selected(&b));
        space.clear_selection();
        assert!(!space.is_selected(&b));
        assert!(space.selected_entries.is_empty());
        assert!(space.selected_entry.is_none());
    }

    #[test]
    fn keyboard_navigation_moves_expands_collapses_and_extends_selection() {
        let scratch = Scratch::new("ws-kbd-nav");
        let main_rs = scratch.file("src/main.rs", "fn main() {}");
        let lib_rs = scratch.file("src/lib.rs", "");
        let readme = scratch.file("README.md", "# hi");
        let src_dir = scratch.0.join("src");
        let mut space = Workspace::new(scratch.0.clone());

        // Rows initially: [src (dir), README.md]
        assert_eq!(space.navigate_tree(1, false), Some(0));
        assert!(space.is_selected(&src_dir));

        // Right arrow expands collapsed `src` folder.
        assert_eq!(space.tree_expand_or_descend(), Some(0));
        assert_eq!(space.rows().len(), 4);

        // Right arrow again descends into first child (`lib.rs`).
        assert_eq!(space.tree_expand_or_descend(), Some(1));
        assert!(space.is_selected(&lib_rs));

        // Shift+Down extends selection to `main.rs`.
        assert_eq!(space.navigate_tree(1, true), Some(2));
        assert!(space.is_selected(&lib_rs) && space.is_selected(&main_rs));
        assert!(!space.is_selected(&readme));

        // Left arrow on file ascends to parent `src` folder.
        assert_eq!(space.tree_collapse_or_ascend(), Some(0));
        assert!(space.is_selected(&src_dir));
        assert_eq!(space.selected_entries.len(), 1);

        // Left arrow on expanded `src` folder collapses it.
        assert_eq!(space.tree_collapse_or_ascend(), Some(0));
        assert_eq!(space.rows().len(), 2);

        // End jumps to last row (`README.md`); Enter opens it.
        assert_eq!(space.navigate_tree_edge(true, false), Some(1));
        assert!(space.is_selected(&readme));
        space.activate_selected_tree_row(notify(), false);
        assert_eq!(
            space.active_document().map(|d| d.path.clone()),
            Some(readme)
        );

        // Select all selects every visible row.
        space.select_all_tree();
        assert_eq!(space.selected_entries.len(), 2);
    }

    #[test]
    fn move_path_to_relocates_open_file_expands_destination_and_updates_rows() {
        let scratch = Scratch::new("ws-move-to");
        let file = scratch.file("a.rs", "fn a() {}");
        let dest = scratch.0.join("src");
        std::fs::create_dir(&dest).unwrap();
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&file, notify()).unwrap();
        space.documents[0]
            .controller
            .set_text("fn edited() {}");

        let moved = space
            .move_path_to(&file, &dest, notify())
            .unwrap();
        assert_eq!(moved, dest.join("a.rs"));
        assert!(!file.exists());
        let active = space.active_document().expect("still active");
        assert_eq!(active.path, moved);
        assert_eq!(active.controller.value().text(), "fn edited() {}");
        assert!(
            active.is_dirty(),
            "unsaved changes survive drag-and-drop move"
        );
        assert!(
            space.rows().iter().any(|row| row.path == moved),
            "destination folder expanded so moved entry is visible"
        );
    }

    #[test]
    fn step_tab_cycles_through_open_documents_and_settings_and_close_active_tab_closes_shown() {
        let scratch = Scratch::new("ws-step-tabs");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        space.open_settings();

        let id_a = space.documents[0].id;
        let id_b = space.documents[1].id;
        assert_eq!(space.active, Some(Workspace::SETTINGS_TAB));

        // Stepping forward wraps from Settings -> a.rs -> b.rs -> Settings.
        space.step_tab(1);
        assert_eq!(space.active, Some(id_a));
        space.step_tab(1);
        assert_eq!(space.active, Some(id_b));
        space.step_tab(-1);
        assert_eq!(space.active, Some(id_a));
        space.step_tab(-1);
        assert_eq!(space.active, Some(Workspace::SETTINGS_TAB));

        // Closing active tab closes Settings, then b.rs.
        space.close_active_tab();
        assert!(!space.settings_open);
        assert_eq!(space.active, Some(id_b));
        space.close_active_tab();
        assert_eq!(space.documents.len(), 1);
        assert_eq!(space.active, Some(id_a));
    }

    #[cfg(not(windows))]
    #[test]
    fn step_tab_navigates_terminal_tabs_when_terminal_has_focus_and_editor_tabs_otherwise() {
        let scratch = Scratch::new("ws-step-term-tabs");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        let doc_a = space.documents[0].id;
        let doc_b = space.documents[1].id;
        assert_eq!(space.active, Some(doc_b));

        space.new_terminal();
        let term_1 = space
            .active_terminal_id()
            .expect("first terminal");
        space.new_terminal();
        let term_2 = space
            .active_terminal_id()
            .expect("second terminal");
        assert_eq!(space.active_terminal_id(), Some(term_2));

        // While terminal is focused, step_tab navigates terminal tabs without touching editor tabs.
        space.terminal_focus.set_focused(true);
        space.step_tab(-1);
        assert_eq!(space.active_terminal_id(), Some(term_1));
        assert_eq!(space.active, Some(doc_b));
        space.step_tab(1);
        assert_eq!(space.active_terminal_id(), Some(term_2));
        assert_eq!(space.active, Some(doc_b));

        // Once terminal loses focus, step_tab navigates editor tabs without touching terminal tabs.
        space.terminal_focus.set_focused(false);
        space.step_tab(-1);
        assert_eq!(space.active, Some(doc_a));
        assert_eq!(space.active_terminal_id(), Some(term_2));
    }

    #[test]
    fn focus_file_tree_stays_on_tree_when_already_focused_and_focus_editor_moves_to_document() {
        let scratch = Scratch::new("ws-focus-tree-editor");
        let a = scratch.file("a.rs", "a");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&a, notify()).unwrap();

        space.tree_focus.set_focused(true);
        space.focus_file_tree();
        assert!(
            space.tree_focus.has_focus(),
            "Cmd+1 must not jump back to editor when file tree is already focused"
        );
        assert!(
            !space.documents[0].focus.has_focus(),
            "editor must not steal focus on repeated Cmd+1"
        );

        space.focus_editor();
        assert!(
            space.documents[0].focus.request().is_some(),
            "Cmd+0 must request focus on the active editor document"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn cmd_t_and_cmd_w_create_and_close_terminal_tabs_only_when_terminal_has_focus() {
        let scratch = Scratch::new("ws-term-cmd-tw");
        let a = scratch.file("a.rs", "a");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&a, notify()).unwrap();
        let doc_a = space.documents[0].id;

        // When terminal is closed or unfocused, Cmd+T does nothing.
        space.new_terminal_if_focused();
        assert!(space.terminals().is_empty());

        space.toggle_terminal();
        assert_eq!(space.terminals().len(), 1);
        space.terminal_focus.set_focused(false);
        space.new_terminal_if_focused();
        assert_eq!(
            space.terminals().len(),
            1,
            "unfocused terminal ignores Cmd+T"
        );

        // When terminal has focus, Cmd+T creates a new terminal tab.
        space.terminal_focus.set_focused(true);
        space.new_terminal_if_focused();
        assert_eq!(space.terminals().len(), 2);

        // Cmd+W closes the active terminal tab without touching the open editor document.
        space.close_active_tab();
        assert_eq!(space.terminals().len(), 1);
        assert!(space.terminal_open);
        assert_eq!(space.active, Some(doc_a));
        assert_eq!(space.documents.len(), 1);

        // Closing the last terminal tab hides the terminal panel and leaves the editor intact.
        space.close_active_tab();
        assert!(space.terminals().is_empty());
        assert!(!space.terminal_open);
        assert_eq!(space.documents.len(), 1);
    }
}
