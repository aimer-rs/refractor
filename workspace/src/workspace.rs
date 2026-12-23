//! What is open: the folder, the files in it that are open, and which one is shown.

use aimer::console::info;
use aimer::time::Duration;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use aimer::{FocusNode, ProviderHandle, Venus};

use crate::cargo_output::{CargoOutput, format_diagnostic_ansi, format_summary_ansi};
use crate::lsp_notice::LspNotice;
use crate::notifications::{Level, NotificationId, Notifications};
use crate::recent_workspaces::RecentWorkspaces;
use crate::run_anything::{self, MAX_RECENT_COMMANDS};
use crate::search_launch::SearchLauncher;
use crate::terminal::{TerminalStore, TerminalTab};
use crate::tree_ops::FileClipboard;
use crate::tree_prompt::TreePrompt;
use crate::workspace_watch::WorkspaceWatch;
use refractor_base::language::Language;
use refractor_base::tree;
use refractor_cargo::features::FeatureIndex;
use refractor_cargo::source::ManifestSource;
use refractor_git::{self as git, Change};
use refractor_lsp::{FileProblems, FlycheckEvent, Lsp, Place, Problem, Summary, Weight};
use refractor_text::auto_save::AutoSave;
use refractor_text::completion::{IncludeSource, LspSource, WebSource};
use refractor_text::document::Document;
use refractor_text::file_sync::FileSync;
use refractor_text::find::FindState;
use refractor_text::go_to_line::GoToLinePrompt;

/// How long the save or file-sync animation stays visible in the top-right LSP badge (at least 1 second).
pub const FILE_ACTIVITY_DURATION: Duration = Duration::from_millis(1000);

/// A file-transfer activity shown in the top-right LSP badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileActivityKind {
    /// A file changed on disk and was reloaded into the editor (`hard-drive-upload`).
    Sync,
    /// A file was saved to disk (`hard-drive-download`).
    Save,
}

/// One occurrence of a file sync or save, stamped with a monotonic sequence number so
/// consecutive events each restart the badge animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileActivity {
    pub kind: FileActivityKind,
    pub seq: u64,
}

/// A pending confirmation to close a terminal tab that has a running foreground process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTerminalClose {
    pub request_id: u64,
    pub tab_id: u64,
    pub process_name: Option<String>,
}

/// Which view is shown in the left side panel (`CmdOrCtrl+1` for Files, `CmdOrCtrl+2` for Git).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidePanelTab {
    #[default]
    Files,
    Git,
}

/// Which scope the Problems panel displays (`CmdOrCtrl+P` for File, `CmdOrCtrl+Shift+P` for Project).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProblemsTab {
    #[default]
    File,
    Project,
}

/// The state of the editor, shared by the file tree, the tabs and the editor. It is cloned cheaply:
/// the documents are shared.
#[derive(Clone)]
pub struct Workspace {
    /// Whether a folder workspace is currently open; when `false`, the `Workspaces` welcome screen is shown.
    pub has_workspace: bool,
    pub root: PathBuf,
    /// The branch the folder is on, if it is in a repository.
    pub branch: Option<String>,
    /// Which tool view is currently active in the left sidebar (`Files` or `Git`).
    pub side_panel_tab: SidePanelTab,
    pub documents: Vec<Rc<Document>>,
    /// The tab being shown, by its identity: a document's, or [`Self::SETTINGS_TAB`] for the settings.
    pub active: Option<u64>,
    /// Open document tabs that are pinned to the left of the tab bar and skipped by bulk closes.
    pinned: HashSet<u64>,
    /// The SVG tabs that show their picture beside the text.
    svg_previews: HashSet<u64>,
    /// Whether the settings are open in a tab, which is the last of the row.
    pub settings_open: bool,
    /// Whether the diff viewer is open in a tab.
    pub diff_open: bool,
    /// Whether the game of Sudoku is open in a tab (see [`Self::open_sudoku`]).
    pub sudoku_open: bool,
    /// The game that is played, kept when its tab is closed.
    sudoku: Option<crate::sudoku::Game>,
    /// State of the diff viewer tab, when open.
    pub diff_session: Option<diff::DiffSession>,
    /// The folders that are open in the file tree.
    expanded: HashSet<PathBuf>,
    /// What the editor has told the user: shown as toasts, and kept in the notification center.
    pub notifications: Notifications,
    /// Whether the notification center is open.
    pub notifications_open: bool,
    /// Where the notification of the language server's start stands.
    lsp_notice: LspNotice,
    /// The tab whose close was asked for while it had changes: asking again closes it.
    pub closing: Option<u64>,
    /// The rows of the file tree, made when the folder or what is open in it changes, and not each
    /// time something is drawn.
    rows: Rc<Vec<tree::Row>>,
    /// Whether the tree shows the files git ignores, which it does not until asked.
    show_ignored: bool,
    /// The crate of each folder among `rows` that holds one of another name than its own, made with them.
    crate_names: Rc<HashMap<PathBuf, Rc<str>>>,
    /// What git says of the files, read again when the folder is opened and after a save. Nothing
    /// until the first answer, or for a folder that is not in a repository.
    status: Rc<git::Status>,
    /// The language server, told of the Rust files that are open.
    lsp: Lsp,
    /// Whether the panel of problems is open under the editor.
    pub problems_open: bool,
    /// Which scope the Problems panel is showing (`File` or `Project`).
    pub problems_tab: ProblemsTab,
    /// Whether the embedded terminal panel is open under the editor.
    pub terminal_open: bool,
    /// Whether the read-only Cargo output panel is open under the editor.
    pub cargo_output_open: bool,
    /// Read-only terminal buffer for integrated Cargo commands (`cargo check` via rust-analyzer).
    cargo_output: CargoOutput,
    /// Whether an integrated `cargo check` run initiated by the user is awaiting completion.
    cargo_check_pending: bool,
    /// Whether the pending `cargo check` run should auto-navigate to the first error on completion.
    cargo_auto_navigate_pending: bool,
    /// Whether the Git Log panel is open under the editor.
    pub git_log_open: bool,
    /// Embedded terminal sessions owned by this workspace so shells survive hiding the panel.
    terminals: TerminalStore,
    /// Pending confirmation dialog when closing a terminal tab with a running foreground process.
    pending_terminal_close: Option<PendingTerminalClose>,
    next_terminal_close_seq: u64,
    /// Recently executed commands in Run Anything for this workspace, most recent first.
    recent_commands: Vec<String>,
    /// Counts the times the documents' changes were reported, so what watches the workspace is told
    /// when a document becomes changed or unchanged, which the list of documents does not show.
    pub changes: u64,
    /// Saves a changed file by itself, when the user has asked for that. Shared by the copies of the workspace.
    auto_save: Rc<AutoSave>,
    /// Looks at the open files now and then, for what something else changed. Shared by the copies of the workspace.
    file_sync: Rc<FileSync>,
    /// Watches the workspace folder on a background thread for externally created, modified, or deleted files.
    workspace_watch: Rc<WorkspaceWatch>,
    /// Ensures only one `Session::keep` background loop is spawned for this workspace store.
    session_keeper_started: Rc<std::cell::Cell<bool>>,
    /// The entry last clicked or right-clicked in the file tree, `(path, is_dir)`: used as the Shift-click anchor and by File menu commands.
    pub selected_entry: Option<(PathBuf, bool)>,
    /// The active cursor row in the file tree for keyboard navigation and Shift-range extension.
    pub tree_cursor: Option<PathBuf>,
    /// All entries currently selected in the file tree (supports Cmd/Ctrl-click and Shift-click multi-selection).
    pub selected_entries: HashSet<PathBuf>,
    /// Entries currently being dragged in the file tree, so their rows render at lower opacity.
    pub dragging_paths: HashSet<PathBuf>,
    /// File or folder currently staged by Cut or Copy in the file tree.
    pub clipboard: Option<FileClipboard>,
    /// Floating prompt state for New File, New Folder, Rename, and Delete. Shared by the copies of the workspace.
    tree_prompt: Rc<TreePrompt>,
    /// Modal prompt state for Go to Line / Column (`CmdOrCtrl+L`). Shared by the copies of the workspace.
    go_to_line: Rc<GoToLinePrompt>,
    /// In-editor Find bar state (`CmdOrCtrl+F`). Shared by the copies of the workspace.
    find: Rc<FindState>,
    /// What the file tree's menu opens the search through. Shared by the copies of the workspace.
    search_launcher: Rc<SearchLauncher>,
    /// Opens Run Anything with something typed, for what is far from its layer (see [`Workspace::run_launcher`]).
    run_launcher: Rc<SearchLauncher>,
    /// Modal prompt state for Git Commit (`CmdOrCtrl+K`) and Git Push (`CmdOrCtrl+Shift+K`).
    git_prompt: Rc<git::GitPrompt>,
    /// Focus node of the file tree sidebar, shared so `CmdOrCtrl+1` focuses the tree.
    tree_focus: FocusNode,
    /// Focus node of the embedded terminal viewport, shared so `CmdOrCtrl+[` / `CmdOrCtrl+]`
    /// navigate terminal tabs while the terminal is focused.
    terminal_focus: FocusNode,
    /// Active save or external file-sync notification shown in the top-right LSP badge.
    file_activity: Option<FileActivity>,
    next_activity_seq: u64,
    /// Whether a `Cargo.toml` manifest was saved or updated externally since the last LSP reload.
    manifest_dirty: bool,
    /// The Cargo features of the packages whose files are shown, read again when a manifest changes.
    feature_index: Rc<FeatureIndex>,
    /// Counts doc-comment render toggles invoked through workspace commands (e.g. the menu bar),
    /// so the active editor pane rebuilds to reflect updated rendering and read-only guards.
    doc_render_epoch: u64,
}

impl Workspace {
    /// The identity of the settings tab. Documents are numbered from 1, so no document has it.
    pub const SETTINGS_TAB: u64 = 0;
    /// The identity of the diff tab. Never collides with documents or [`Self::SETTINGS_TAB`].
    pub const DIFF_TAB: u64 = u64::MAX;

    /// An id for a document that no other document of the app has or had, whichever workspace it is in: what draws a
    /// document keeps its state by this.
    pub(crate) fn new_document_id() -> u64 {
        // Not 0, which is the settings tab.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// A workspace on the folder `root`, with nothing open.
    pub fn new(root: PathBuf) -> Self {
        let branch = git::branch_of(&root);
        let lsp = Lsp::new(root.clone());
        let mut space = Self {
            has_workspace: true,
            root,
            branch,
            side_panel_tab: SidePanelTab::Files,
            documents: Vec::new(),
            active: None,
            pinned: HashSet::new(),
            svg_previews: HashSet::new(),
            settings_open: false,
            diff_open: false,
            sudoku_open: false,
            sudoku: None,
            diff_session: None,
            expanded: HashSet::new(),
            notifications: Notifications::default(),
            notifications_open: false,
            lsp_notice: LspNotice::default(),
            closing: None,
            rows: Rc::new(Vec::new()),
            status: Rc::default(),
            show_ignored: false,
            crate_names: Rc::default(),
            lsp,
            problems_open: false,
            problems_tab: ProblemsTab::File,
            terminal_open: false,
            cargo_output_open: false,
            cargo_output: CargoOutput::new(),
            cargo_check_pending: false,
            cargo_auto_navigate_pending: false,
            git_log_open: false,
            terminals: TerminalStore::new(),
            pending_terminal_close: None,
            next_terminal_close_seq: 1,
            recent_commands: Vec::new(),
            changes: 0,
            auto_save: AutoSave::new(),
            file_sync: FileSync::new(),
            workspace_watch: WorkspaceWatch::new(),
            session_keeper_started: Rc::new(std::cell::Cell::new(false)),
            selected_entry: None,
            tree_cursor: None,
            selected_entries: HashSet::new(),
            dragging_paths: HashSet::new(),
            clipboard: None,
            tree_prompt: Rc::default(),
            go_to_line: Rc::default(),
            find: Rc::default(),
            search_launcher: Rc::default(),
            run_launcher: Rc::default(),
            git_prompt: Rc::default(),
            tree_focus: FocusNode::new(),
            terminal_focus: FocusNode::new(),
            file_activity: None,
            next_activity_seq: 1,
            manifest_dirty: false,
            feature_index: Rc::default(),
            doc_render_epoch: 0,
        };
        space.refresh();
        space
    }

    /// An empty workspace with no folder open yet: shows the `Workspaces` welcome screen without
    /// walking any directory or starting a language server.
    pub fn empty() -> Self {
        let placeholder = PathBuf::new();
        let lsp = Lsp::new(placeholder.clone());
        Self {
            has_workspace: false,
            root: placeholder,
            branch: None,
            side_panel_tab: SidePanelTab::Files,
            documents: Vec::new(),
            active: None,
            pinned: HashSet::new(),
            svg_previews: HashSet::new(),
            settings_open: false,
            diff_open: false,
            sudoku_open: false,
            sudoku: None,
            diff_session: None,
            expanded: HashSet::new(),
            notifications: Notifications::default(),
            notifications_open: false,
            lsp_notice: LspNotice::default(),
            closing: None,
            rows: Rc::new(Vec::new()),
            status: Rc::default(),
            show_ignored: false,
            crate_names: Rc::default(),
            lsp,
            problems_open: false,
            problems_tab: ProblemsTab::File,
            terminal_open: false,
            cargo_output_open: false,
            cargo_output: CargoOutput::new(),
            cargo_check_pending: false,
            cargo_auto_navigate_pending: false,
            git_log_open: false,
            terminals: TerminalStore::new(),
            pending_terminal_close: None,
            next_terminal_close_seq: 1,
            recent_commands: Vec::new(),
            changes: 0,
            auto_save: AutoSave::new(),
            file_sync: FileSync::new(),
            workspace_watch: WorkspaceWatch::new(),
            session_keeper_started: Rc::new(std::cell::Cell::new(false)),
            selected_entry: None,
            tree_cursor: None,
            selected_entries: HashSet::new(),
            dragging_paths: HashSet::new(),
            clipboard: None,
            tree_prompt: Rc::default(),
            go_to_line: Rc::default(),
            find: Rc::default(),
            search_launcher: Rc::default(),
            run_launcher: Rc::default(),
            git_prompt: Rc::default(),
            tree_focus: FocusNode::new(),
            terminal_focus: FocusNode::new(),
            file_activity: None,
            next_activity_seq: 1,
            manifest_dirty: false,
            feature_index: Rc::default(),
            doc_render_epoch: 0,
        }
    }

    /// The workspace the app starts with: opens an explicit CLI argument or `REFRACTOR_ROOT`
    /// folder directly, or starts on the `Workspaces` welcome screen when no workspace is passed.
    pub fn initial() -> Self {
        let first_argument = std::env::args_os().nth(1).map(PathBuf::from);
        info!("first args: {first_argument:?}");
        let from_env = std::env::var_os("REFRACTOR_ROOT").map(PathBuf::from);
        if let Some(root) = explicit_root(first_argument, from_env) {
            RecentWorkspaces::record_and_save(&root);
            Self::new(root)
        } else {
            Self::empty()
        }
    }

    /// Returns to the `Workspaces` welcome screen, closing open documents and panels.
    pub fn close_workspace(&mut self) {
        self.has_workspace = false;
        self.root = PathBuf::new();
        self.documents.clear();
        self.active = None;
        self.pinned.clear();
        self.svg_previews.clear();
        self.settings_open = false;
        self.diff_open = false;
        self.sudoku_open = false;
        self.sudoku = None;
        self.diff_session = None;
        self.problems_open = false;
        self.problems_tab = ProblemsTab::File;
        self.terminal_open = false;
        self.cargo_output_open = false;
        self.cargo_output = CargoOutput::new();
        self.cargo_check_pending = false;
        self.cargo_auto_navigate_pending = false;
        self.git_log_open = false;
        self.pending_terminal_close = None;
        self.terminals = TerminalStore::new();
        self.expanded.clear();
        self.rows = Rc::new(Vec::new());
        self.crate_names = Rc::default();
        self.show_ignored = false;
        self.branch = None;
        self.status = Rc::default();
        self.notifications_open = false;
        self.lsp_notice.reset(&mut self.notifications);
        self.tree_prompt.close();
        self.go_to_line.close();
        self.find.close(None);
        self.git_prompt.close();
        // The layouts of the text that was shown are of no more use.
        aimer::text::trigger_gc();
    }

    /// Reads the folders that are open again, for what changed on disk.
    pub fn refresh(&mut self) {
        let rows = self.read_rows();
        self.crate_names = Rc::new(Self::read_crate_names(&rows));
        self.rows = Rc::new(rows);
    }

    /// The name of the folder, for the title.
    pub fn name(&self) -> String {
        self.root.file_name().map_or_else(
            || self.root.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// Makes `root` the folder, and closes nothing: the files stay open.
    pub fn set_root(&mut self, root: PathBuf) {
        self.has_workspace = true;
        self.branch = git::branch_of(&root);
        // The server is run on the folder, so it follows: an app opened by a folder dropped on its icon starts on
        // the folder it was run from, and is given the dropped one after.
        self.lsp.set_root(root.clone());
        self.root = root;
        self.expanded.clear();
        self.selected_entry = None;
        self.tree_cursor = None;
        self.selected_entries.clear();
        self.dragging_paths.clear();
        self.clipboard = None;
        self.tree_prompt.close();
        self.go_to_line.close();
        self.find.close(None);
        self.git_prompt.close();
        self.status = Rc::default();
        self.show_ignored = false;
        self.manifest_dirty = false;
        self.lock_library_files();
        self.refresh();
    }

    /// Closes every folder of the tree.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.refresh();
    }

    /// The Go to Line / Column prompt shared by the menu bar command and its modal host.
    pub fn go_to_line_prompt(&self) -> Rc<GoToLinePrompt> {
        Rc::clone(&self.go_to_line)
    }

    /// Opens the Go to Line / Column modal when a document with text is active.
    pub fn open_go_to_line(&self) {
        if self
            .active_document()
            .is_some_and(|document| !document.is_image())
        {
            self.go_to_line.open();
        }
    }

    /// What opens Run Anything for something that is far from it, such as the status bar and the menu, with what is
    /// given typed in.
    pub fn run_launcher(&self) -> Rc<SearchLauncher> {
        Rc::clone(&self.run_launcher)
    }

    /// What opens the search for something that is far from it, with a query typed in.
    pub fn search_launcher(&self) -> Rc<SearchLauncher> {
        Rc::clone(&self.search_launcher)
    }

    /// The in-editor Find bar state shared by the editor pane and floating find bar.
    pub fn find_state(&self) -> Rc<FindState> {
        Rc::clone(&self.find)
    }

    /// Opens the in-editor Find bar for the active document, if it has text.
    pub fn open_find(&self) {
        if let Some(document) = self
            .active_document()
            .filter(|document| !document.is_image())
        {
            self.find.open_for(document);
        }
    }

    /// Closes the in-editor Find bar and returns focus to the active document.
    pub fn close_find(&self) {
        self.find
            .close(self.active_document().map(Rc::as_ref));
    }

    /// The Git Commit / Push sidebar state.
    pub fn git_prompt(&self) -> Rc<git::GitPrompt> {
        Rc::clone(&self.git_prompt)
    }

    /// Switches the left sidebar between `Files` and `Git`.
    pub fn set_side_panel_tab(&mut self, tab: SidePanelTab) {
        self.side_panel_tab = tab;
    }

    /// Takes what git said of `root`, unless the folder has changed since it was asked.
    pub fn set_status(&mut self, root: &Path, status: git::Status) {
        if self.root == root {
            // Only the paths git ignores are of the rows, and a save changes the others: the folders are read again for the first.
            let hidden_differently = !self.show_ignored && !self.status.same_ignored(&status);
            self.status = Rc::new(status);
            if hidden_differently {
                self.refresh();
            }
        }
    }

    /// How git sees the file or folder `path`, if it is not as committed.
    pub fn change_of(&self, path: &Path) -> Option<Change> {
        self.status.change_of(path)
    }

    /// Whether something inside the folder `path` is changed.
    pub fn has_changes_inside(&self, path: &Path) -> bool {
        self.status.has_changes_inside(path)
    }

    /// Whether anything in the repository is changed.
    pub fn git_dirty(&self) -> bool {
        self.status.is_dirty()
    }

    /// The rows of the file tree.
    pub fn rows(&self) -> Rc<Vec<tree::Row>> {
        Rc::clone(&self.rows)
    }

    /// Opens or closes the folder `path` in the tree.
    pub fn toggle(&mut self, path: &Path) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        self.refresh();
    }

    /// The folders that are open in the tree, sorted, so that the same tree is always the same list.
    pub fn expanded_folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        folders.sort_unstable();
        folders
    }

    /// Whether a session keeper runs for this workspace store, as a flag that is the store's own.
    pub(crate) fn session_keeper(&self) -> Rc<std::cell::Cell<bool>> {
        Rc::clone(&self.session_keeper_started)
    }

    /// Ends what runs for the folder, its shells and language servers, for a workspace that is closed.
    pub(crate) fn stop_processes(&self) {
        self.terminals.hang_up_all();
        self.lsp.shutdown();
    }

    /// Claims the single background session-keeper slot for this workspace store.
    pub(crate) fn claim_session_keeper(&self) -> bool {
        !self.session_keeper_started.replace(true)
    }

    /// Opens `folders` in the tree, keeping the ones that are open already. A path that is not a folder inside the root any more is
    /// left out: what was remembered may have been moved or deleted since.
    pub fn restore_expanded(&mut self, folders: impl IntoIterator<Item = PathBuf>) {
        let before = self.expanded.len();
        for folder in folders {
            let folder = if folder.starts_with(&self.root) {
                folder
            } else {
                std::fs::canonicalize(&folder).unwrap_or(folder)
            };
            if folder != self.root && folder.starts_with(&self.root) && folder.is_dir() {
                self.expanded.insert(folder);
            }
        }
        if self.expanded.len() != before {
            self.refresh();
        }
    }

    /// Opens `path` in a tab and shows it, or shows the tab it is already in. `notify` is told when
    /// the new document becomes changed or unchanged. Says why if the file cannot be opened.
    pub fn open(&mut self, path: &Path, notify: Rc<dyn Fn()>) -> io::Result<()> {
        if let Some(document) = self
            .documents
            .iter()
            .find(|document| document.path == path)
        {
            self.active = Some(document.id);
            return Ok(());
        }
        let told = Rc::clone(&notify);
        // A picture is shown and not read as text, and nothing is told of it to a language server or saved for it.
        let image = refractor_base::image_file::is_image(path);
        let id = Self::new_document_id();
        let opened = if image {
            Document::open_image(id, path, notify)
        } else {
            Document::open(id, path, notify)
        };
        let document = match opened {
            Ok(document) => document,
            Err(error) => {
                self.notify_error(format!("Could not open {}: {error}", path.display()));
                return Err(error);
            }
        };
        self.active = Some(document.id);
        document.set_read_only(self.is_library_file(path));
        if image {
            self.documents.push(document);
            return Ok(());
        }
        if refractor_base::image_file::is_svg(path) {
            self.svg_previews.insert(document.id);
        }
        // A change of its text may be saved by itself a moment after: the document is not kept alive by what watches it.
        let (auto_save, weak) = (Rc::clone(&self.auto_save), Rc::downgrade(&document));
        document.on_edit(Rc::new(move || {
            if let Some(document) = weak.upgrade() {
                let _ = auto_save.edited(&document);
            }
        }));
        if self.lsp.supports(path) {
            // The server is run and told later, and not inside this update: `told` is how what shows it
            // is drawn again when it has something to say.
            self.lsp.open(path, &document.controller, told);
        }
        self.set_completion_source(&document);
        self.documents.push(document);
        Ok(())
    }

    /// What looks at the open files for what something else changed.
    pub fn file_sync(&self) -> Rc<FileSync> {
        Rc::clone(&self.file_sync)
    }

    /// Background watcher for externally created, modified, or deleted workspace files.
    pub fn workspace_watch(&self) -> Rc<WorkspaceWatch> {
        Rc::clone(&self.workspace_watch)
    }

    /// Applies external filesystem events detected by [`WorkspaceWatch`]: notifies `rust-analyzer`,
    /// refreshes the file tree when files are created or deleted, and flags `Cargo.toml` changes.
    pub fn report_workspace_events(
        &mut self,
        events: Vec<(PathBuf, refractor_lsp::WatchEventKind)>,
    ) {
        use refractor_lsp::WatchEventKind;
        if events.is_empty() {
            return;
        }
        let tree_changed = events
            .iter()
            .any(|(_, kind)| matches!(kind, WatchEventKind::Created | WatchEventKind::Deleted));
        let manifest_touched = events.iter().any(|(path, _)| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "Cargo.toml")
        });
        self.lsp.notify_watched_files(events);
        if manifest_touched {
            self.mark_manifest_dirty();
        }
        if tree_changed {
            self.refresh();
        }
    }

    /// What saves a changed file by itself, when the user has asked for that.
    pub fn auto_save(&self) -> Rc<AutoSave> {
        Rc::clone(&self.auto_save)
    }

    /// The language server of the workspace, for what asks it something of a file that is open.
    pub fn lsp(&self) -> Lsp {
        self.lsp.clone()
    }

    /// Says where the items that complete a word of `document` are asked for: its language server where it has one,
    /// with the files of its include macros for Rust, and the schema for a manifest.
    pub(crate) fn set_completion_source(&self, document: &Document) {
        let path = document.path.clone();
        let server = self
            .lsp
            .supports(&path)
            .then(|| LspSource::new(self.lsp.clone(), path.clone()));
        let language = Language::of_path(&path);
        if language == Language::Rust {
            document.set_completions(IncludeSource::new(
                path,
                document.controller.clone(),
                server,
            ));
        } else if matches!(language, Language::Html | Language::Css) {
            document.set_completions(WebSource::new(
                self.root.clone(),
                path,
                language,
                document.controller.clone(),
                document.syntax.clone(),
                web_pages::lister(self.root.clone()),
                server,
            ));
        } else if let Some(server) = server {
            document.set_completions(server);
        } else if let Some(kind) = refractor_cargo::schema::ManifestKind::of_document(document) {
            // A Cargo/Aimer/Rust config manifest has no server: the schema says what could be written, and is read as it is asked.
            document.set_completions(ManifestSource::for_file(
                kind,
                path,
                document.controller.clone(),
            ));
        }
    }

    /// Applies updated LSP server configurations from `settings`, shutting down removed servers
    /// and opening any currently open matching documents in their newly configured server.
    pub fn reconfigure_lsp(
        &mut self,
        settings: &refractor_base::settings::Settings,
        notify: Rc<dyn Fn()>,
    ) {
        self.lsp.reconfigure(settings);
        for document in &self.documents {
            if self.lsp.supports(&document.path) {
                self.lsp
                    .open(&document.path, &document.controller, Rc::clone(&notify));
                self.set_completion_source(document);
            }
        }
        // A server that is for the project is run with no file open (a moment later, and not here).
        self.lsp.start();
        self.touch();
    }

    /// Shows the place `place`, opening its file if it is not open: the caret at where the name starts, and the name in
    /// the middle of the view with a mark on it, so that it is found at a glance. The positions are as the language server
    /// says them: a line, and a character of it, and one past the end of the text is the end. A file that cannot be
    /// opened is not gone to, and what is shown is as it was.
    pub fn go_to_place(&mut self, place: &Place, notify: Rc<dyn Fn()>) -> io::Result<()> {
        self.open(&place.path, notify)?;
        let document = self
            .documents
            .iter()
            .find(|document| document.path == place.path)
            .expect("a file that was opened is open");
        let snapshot = document.controller.snapshot();
        document.show(
            self.lsp
                .byte_of_for(&place.path, &snapshot, place.at)
                ..self
                    .lsp
                    .byte_of_for(&place.path, &snapshot, place.end),
        );
        Ok(())
    }

    /// Shows the bytes `range` of the file `path`, opening the file if it is not open: for a place that was found by reading the text, with
    /// no server to say it. A range past the end is the end. A file that cannot be opened is not gone to.
    pub fn go_to_bytes(
        &mut self,
        path: &Path,
        range: std::ops::Range<usize>,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<()> {
        self.open(path, notify)?;
        let document = self
            .documents
            .iter()
            .find(|document| document.path == path)
            .expect("a file that was opened is open");
        let len = document.controller.snapshot().len();
        let start = range.start.min(len);
        document.show(start..range.end.clamp(start, len));
        Ok(())
    }

    /// Shows `len` bytes at the byte `column` of the line `line` (counted from 1) of the file `path`, opening the file if it is not
    /// open, as [`go_to_place`](Self::go_to_place) does for a place the server named. This is for a place that was found by reading
    /// the file, which counts bytes. A line past the end is the last, a column past the end of its line is its end, and a line of
    /// 0 is the first. A file that cannot be opened is not gone to.
    pub fn go_to_line(
        &mut self,
        path: &Path,
        line: usize,
        column: usize,
        len: usize,
        notify: Rc<dyn Fn()>,
    ) -> io::Result<()> {
        self.open(path, notify)?;
        let document = self
            .documents
            .iter()
            .find(|document| document.path == path)
            .expect("a file that was opened is open");
        let snapshot = document.controller.snapshot();
        let row = line
            .saturating_sub(1)
            .min(snapshot.line_count().saturating_sub(1));
        let row = snapshot.line_range(row);
        let start = (row.start + column).min(row.end);
        document.show(start..start.saturating_add(len));
        Ok(())
    }

    /// Shows the tab `id`: a document's, or the settings if they are open. A tab that is not open is not shown.
    pub fn activate(&mut self, id: u64) {
        if self
            .documents
            .iter()
            .any(|document| document.id == id)
            || (id == Self::SETTINGS_TAB && self.settings_open)
            || (id == Self::DIFF_TAB && self.diff_open)
            || (id == Self::SUDOKU_TAB && self.sudoku_open)
        {
            self.active = Some(id);
            self.selected_entries.clear();
        }
    }

    /// Opens the settings in a tab after the files, or shows the tab if it is open already.
    pub fn open_settings(&mut self) {
        self.settings_open = true;
        self.active = Some(Self::SETTINGS_TAB);
    }

    /// Whether the settings are the tab being shown.
    pub fn settings_active(&self) -> bool {
        self.settings_open && self.active == Some(Self::SETTINGS_TAB)
    }

    /// Asks to close the tab `id`. A tab with no unsaved changes closes at once. One with changes
    /// does not: the status bar says so, and asking again closes it and throws the changes away.
    pub fn request_close(&mut self, id: u64) {
        if id == Self::SETTINGS_TAB || id == Self::DIFF_TAB || id == Self::SUDOKU_TAB {
            // Settings, diff and game tabs are read-only / auto-persisted (a game is kept), so there is nothing to lose.
            return self.close(id);
        }
        let Some(document) = self
            .documents
            .iter()
            .find(|document| document.id == id)
        else {
            return;
        };
        if document.is_dirty() && self.closing != Some(id) {
            self.notify_warning(format!(
                "{} has unsaved changes: save it, or close it again to discard them",
                document.name
            ));
            self.closing = Some(id);
            return;
        }
        self.close(id);
    }

    /// Closes the tab `id`, and shows the one that was beside it. The changes of a document that is
    /// closed are lost: see [`request_close`](Self::request_close).
    pub fn close(&mut self, id: u64) {
        self.closing = None;
        if id == Self::DIFF_TAB {
            if self.diff_open {
                self.diff_open = false;
                if self.active == Some(id) {
                    self.active = self
                        .documents
                        .last()
                        .map(|document| document.id)
                        .or_else(|| self.settings_open.then_some(Self::SETTINGS_TAB));
                }
            }
            return;
        }
        if id == Self::SUDOKU_TAB {
            if self.sudoku_open {
                self.sudoku_open = false;
                if self.active == Some(id) {
                    // What is before it in the tab bar: the last file, the diff or the settings.
                    self.active = self
                        .documents
                        .last()
                        .map(|document| document.id)
                        .or_else(|| self.diff_open.then_some(Self::DIFF_TAB))
                        .or_else(|| self.settings_open.then_some(Self::SETTINGS_TAB));
                }
            }
            return;
        }
        if id == Self::SETTINGS_TAB {
            if self.settings_open {
                self.settings_open = false;
                if self.active == Some(id) {
                    // The tab is the last, so the one before it is the last file.
                    self.active = self
                        .documents
                        .last()
                        .map(|document| document.id);
                }
            }
            return;
        }
        let Some(index) = self
            .documents
            .iter()
            .position(|document| document.id == id)
        else {
            return;
        };
        let closed = self.documents.remove(index);
        self.pinned.remove(&id);
        self.svg_previews.remove(&id);
        self.lsp.close(&closed.path);
        // The framework keeps the layouts of text it has drawn, and this document's will not be drawn
        // again. What is shown next is laid out afresh. It costs nothing when there is nothing to free.
        aimer::text::trigger_gc();
        if self.active == Some(id) {
            self.active = self
                .documents
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| self.documents.get(previous))
                })
                .map(|document| document.id);
        }
    }

    /// The text of the file `path` as the editor has it, with the changes that are not saved, if it is open.
    pub fn buffer_of(&self, path: &Path) -> Option<aimer::input::input::TextSnapshot> {
        self.documents
            .iter()
            .find(|document| document.path == path)
            .map(|document| document.controller.snapshot())
    }

    /// The document being edited.
    pub fn active_document(&self) -> Option<&Rc<Document>> {
        self.documents
            .iter()
            .find(|document| Some(document.id) == self.active)
    }

    /// Counts doc-comment render toggles invoked through workspace commands (e.g. the menu bar).
    pub fn doc_render_epoch(&self) -> u64 {
        self.doc_render_epoch
    }

    /// Toggles rendered doc comment view for the block containing the active document's caret.
    pub fn toggle_active_doc_render_at_caret(&mut self) -> bool {
        let Some(document) = self.active_document() else {
            return false;
        };
        let Some(syntax) = &document.syntax else {
            return false;
        };
        let text = document.controller.snapshot();
        let caret_byte = document
            .controller
            .value()
            .selection()
            .range()
            .end;
        let line = text.byte_to_line(caret_byte.min(text.len()));
        if syntax.toggle_doc_block_at(&text, line) {
            self.doc_render_epoch = self.doc_render_epoch.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Toggles rendered doc comment view for every doc comment block in the active document.
    pub fn toggle_active_all_doc_render(&mut self) -> bool {
        let Some(document) = self.active_document() else {
            return false;
        };
        let Some(syntax) = &document.syntax else {
            return false;
        };
        if syntax.toggle_all_doc_blocks() {
            self.doc_render_epoch = self.doc_render_epoch.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// What the language server says of the document being edited, if it is one it is told of.
    pub fn lsp_summary(&self) -> Option<Summary> {
        let document = self
            .active_document()
            .filter(|document| self.lsp.supports(&document.path))?;
        let summary = self.lsp.summary(&document.path);
        summary.status.is_some().then_some(summary)
    }

    /// Whether the language server is ready and idle for the active Rust document.
    pub fn lsp_idle(&self) -> bool {
        self.lsp_summary().is_some_and(|summary| {
            summary.status == Some(refractor_lsp::Status::Ready) && summary.progress.is_none()
        })
    }

    /// The cargo target triple overridden for this workspace, or `None` for the host default.
    pub fn lsp_target(&self) -> Option<String> {
        self.lsp.target()
    }

    /// Workspace-wide language server summary, independent of whether the active tab is supported.
    pub fn lsp_workspace_summary(&self) -> Option<Summary> {
        self.lsp.workspace_summary()
    }

    /// Opens the panel of problems if it is shut, and shuts it if it is open.
    pub fn toggle_problems(&mut self) {
        self.problems_open = !self.problems_open;
    }

    /// Opens the Problems panel on `tab`, or closes it if already open on `tab`.
    pub fn toggle_problems_tab(&mut self, tab: ProblemsTab) {
        if self.problems_open && self.problems_tab == tab {
            self.problems_open = false;
        } else {
            self.problems_open = true;
            self.problems_tab = tab;
        }
    }

    /// Selects `tab` in the Problems panel and ensures the panel is open.
    pub fn select_problems_tab(&mut self, tab: ProblemsTab) {
        self.problems_tab = tab;
        self.problems_open = true;
    }

    /// Shuts the panel of problems.
    pub fn close_problems(&mut self) {
        self.problems_open = false;
    }

    /// Toggles the embedded terminal panel (`CmdOrCtrl+\``). Hiding keeps existing shells running;
    /// showing spawns an initial shell in the workspace root if none are open and focuses the terminal.
    pub fn toggle_terminal(&mut self) {
        if self.terminal_open {
            self.terminal_open = false;
            if let Some(doc) = self.active_document() {
                doc.focus.request_focus();
            }
        } else {
            self.terminal_open = true;
            if self.terminals.is_empty() {
                self.spawn_terminal_session();
            }
            self.terminal_focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Hides the terminal panel without terminating running terminal sessions.
    pub fn close_terminal_panel(&mut self) {
        self.terminal_open = false;
        if let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Spawns a new terminal session in the workspace root, opens the terminal panel, and focuses it.
    pub fn new_terminal(&mut self) {
        self.terminal_open = true;
        self.spawn_terminal_session();
        self.terminal_focus.request_focus();
        aimer::events::window::request_animation_frame();
    }

    /// Switches the active terminal session to `id` and focuses the terminal.
    pub fn select_terminal(&mut self, id: u64) {
        self.terminals.select(id);
        self.terminal_focus.request_focus();
        aimer::events::window::request_animation_frame();
    }

    /// Closes terminal session `id`. If no terminal sessions remain, hides the terminal panel.
    pub fn close_terminal(&mut self, id: u64) {
        if self
            .pending_terminal_close
            .as_ref()
            .is_some_and(|pending| pending.tab_id == id)
        {
            self.pending_terminal_close = None;
        }
        if self.terminals.close(id) && self.terminals.is_empty() {
            self.terminal_open = false;
        }
    }

    /// Requests closing terminal session `id`: if a foreground process is running inside the tab,
    /// stages a confirmation modal instead of closing immediately; otherwise closes it at once.
    pub fn request_close_terminal(&mut self, id: u64) {
        let running = self
            .terminals
            .tabs()
            .iter()
            .find(|tab| tab.id == id)
            .filter(|tab| tab.session.has_running_foreground_process())
            .map(|tab| tab.session.foreground_process_name());
        if let Some(process_name) = running {
            let request_id = self.next_terminal_close_seq;
            self.next_terminal_close_seq += 1;
            self.pending_terminal_close = Some(PendingTerminalClose {
                request_id,
                tab_id: id,
                process_name,
            });
            // Release terminal focus so the confirmation modal's Enter / Escape shortcuts receive keys.
            self.terminal_focus.unfocus();
            aimer::events::window::request_animation_frame();
            return;
        }
        self.close_terminal(id);
        if self.terminal_open {
            self.terminal_focus.request_focus();
        } else if let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Confirms the staged terminal tab close and terminates its session.
    pub fn confirm_close_terminal(&mut self) {
        let Some(pending) = self.pending_terminal_close.take() else {
            return;
        };
        self.close_terminal(pending.tab_id);
        if self.terminal_open {
            self.terminal_focus.request_focus();
        } else if let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
        aimer::events::window::request_animation_frame();
    }

    /// Cancels the staged terminal tab close and keeps the running process alive.
    pub fn cancel_close_terminal(&mut self) {
        if self.pending_terminal_close.take().is_some() {
            if self.terminal_open {
                self.terminal_focus.request_focus();
            }
            aimer::events::window::request_animation_frame();
        }
    }

    /// Toggles the independent Git Log bottom panel (`CmdOrCtrl+Shift+G`).
    pub fn toggle_git_log(&mut self) {
        self.git_log_open = !self.git_log_open;
    }

    /// The currently staged terminal close confirmation, if any.
    pub fn pending_terminal_close(&self) -> Option<PendingTerminalClose> {
        self.pending_terminal_close.clone()
    }

    /// Recently executed Run Anything commands for this workspace, most recent first.
    pub fn recent_commands(&self) -> &[String] {
        &self.recent_commands
    }

    /// Restores persisted recent Run Anything commands for this workspace.
    pub fn set_recent_commands(&mut self, mut commands: Vec<String>) {
        commands.truncate(MAX_RECENT_COMMANDS);
        self.recent_commands = commands;
    }

    /// Records `command` (trimmed) first among the recent Run Anything commands of this workspace.
    pub fn remember_command(&mut self, command: &str) {
        run_anything::record_recent(
            &mut self.recent_commands,
            command.trim(),
            MAX_RECENT_COMMANDS,
        );
    }

    /// Records `command` in the workspace's recent history, opens a new terminal tab rooted at the
    /// workspace directory, focuses the terminal panel, and executes `command`.
    pub fn run_command_in_terminal(&mut self, command: &str) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        self.remember_command(trimmed);
        self.terminal_open = true;
        match self.terminals.spawn(&self.root) {
            Ok(id) => {
                self.terminals.set_title(id, trimmed.to_owned());
                if let Some(tab) = self
                    .terminals
                    .tabs()
                    .iter()
                    .find(|t| t.id == id)
                {
                    let mut line = String::with_capacity(trimmed.len() + 1);
                    line.push_str(trimmed);
                    line.push('\n');
                    let _ = tab.session.write_bytes(line.as_bytes());
                }
                self.terminal_focus.request_focus();
            }
            Err(err) => {
                self.notify_error(format!("Could not start terminal: {err}"));
            }
        }
        aimer::events::window::request_animation_frame();
    }

    /// Read-only terminal buffer for integrated Cargo command output.
    pub fn cargo_output(&self) -> &CargoOutput {
        &self.cargo_output
    }

    /// Closes the Cargo output panel and returns focus to the active editor if one is open.
    pub fn close_cargo_output(&mut self) {
        self.cargo_output_open = false;
        if let Some(doc) = self.active_document() {
            doc.focus.request_focus();
        }
    }

    /// Opens the read-only Cargo output panel and triggers `rust-analyzer`'s flycheck.
    /// Returns `true` when flycheck was dispatched.
    pub fn start_cargo_check(&mut self, auto_navigate_first_error: bool) -> bool {
        self.cargo_output_open = true;
        self.cargo_output.clear("cargo check");
        self.cargo_output
            .write_line("\x1b[1;36m$ cargo check\x1b[0m \x1b[90m(via rust-analyzer)\x1b[0m");
        if self.lsp.run_flycheck() {
            self.cargo_check_pending = true;
            self.cargo_auto_navigate_pending = auto_navigate_first_error;
            self.cargo_output
                .write_line("\x1b[90mRunning cargo check...\x1b[0m");
            true
        } else {
            self.cargo_check_pending = false;
            self.cargo_auto_navigate_pending = false;
            self.cargo_output.set_running(false);
            self.cargo_output.write_line(
                "\x1b[1;33mrust-analyzer is not ready yet.\x1b[0m Open a Rust file or wait for rust-analyzer to finish starting, then run `cargo check` again.",
            );
            false
        }
    }

    /// Processes a `rust-analyzer` flycheck progress or completion event for an active
    /// integrated `cargo check` run, streaming output and optionally navigating to the first error.
    pub fn handle_flycheck_event(&mut self, event: &FlycheckEvent, notify: Rc<dyn Fn()>) {
        if !self.cargo_check_pending {
            return;
        }
        match event {
            FlycheckEvent::Progress {
                message,
                percentage,
            } => {
                let line = match (message.as_deref().filter(|m| !m.is_empty()), percentage) {
                    (Some(msg), Some(pct)) => {
                        format!("\x1b[32m  Checking\x1b[0m {msg} \x1b[90m({pct}%)\x1b[0m")
                    }
                    (Some(msg), None) => format!("\x1b[32m  Checking\x1b[0m {msg}"),
                    (None, Some(pct)) => {
                        format!("\x1b[32m  Checking\x1b[0m \x1b[90m({pct}%)\x1b[0m")
                    }
                    (None, None) => return,
                };
                self.cargo_output.write_progress(&line);
            }
            FlycheckEvent::Finished => {
                self.cargo_check_pending = false;
                let auto_navigate = std::mem::take(&mut self.cargo_auto_navigate_pending);
                self.cargo_output.set_running(false);

                let files = self.lsp.project_problems();
                let mut errors = 0usize;
                let mut warnings = 0usize;
                let mut first_error_place = None;
                let mut body = String::new();

                for file in &files {
                    for problem in &file.problems {
                        match problem.weight {
                            Weight::Error => {
                                errors += 1;
                                if first_error_place.is_none() {
                                    first_error_place = Some(problem.place.clone());
                                }
                                body.push_str(&format_diagnostic_ansi(problem, &self.root));
                            }
                            Weight::Warning => {
                                warnings += 1;
                                body.push_str(&format_diagnostic_ansi(problem, &self.root));
                            }
                            Weight::Weak => {}
                        }
                    }
                }

                if !body.is_empty() {
                    self.cargo_output.write_line("");
                    self.cargo_output.write_ansi(&body);
                }
                self.cargo_output
                    .write_line(&format_summary_ansi(errors, warnings));

                if auto_navigate
                    && let Some(place) = first_error_place
                    && self.go_to_place(&place, notify).is_ok()
                    && let Some(doc) = self.active_document()
                {
                    doc.focus.request_focus();
                }
            }
        }
    }

    /// Updates the display title of terminal session `id`, returning `true` if it changed.
    pub fn set_terminal_title(&mut self, id: u64, title: String) -> bool {
        self.terminals.set_title(id, title)
    }

    /// All open terminal tabs, in creation order.
    pub fn terminals(&self) -> &[TerminalTab] {
        self.terminals.tabs()
    }

    /// The active terminal tab, if any.
    pub fn active_terminal(&self) -> Option<&TerminalTab> {
        self.terminals.active()
    }

    /// The id of the active terminal tab, if any.
    pub fn active_terminal_id(&self) -> Option<u64> {
        self.terminals.active_id()
    }

    /// The focus node shared with the embedded terminal viewport.
    pub fn terminal_focus(&self) -> FocusNode {
        self.terminal_focus.clone()
    }

    fn spawn_terminal_session(&mut self) {
        if let Err(err) = self.terminals.spawn(&self.root) {
            self.notify_error(format!("Could not start terminal: {err}"));
        }
    }

    /// The problems of the document being edited, worst first, while the panel that shows them is open. Finding
    /// them copies the text a time, so while the panel is shut there are none to find.
    pub fn problems(&self) -> Vec<Problem> {
        if !self.problems_open || self.problems_tab != ProblemsTab::File {
            return Vec::new();
        }
        match self
            .active_document()
            .filter(|document| self.lsp.supports(&document.path))
        {
            Some(document) => self.lsp.problems(&document.path),
            None => Vec::new(),
        }
    }

    /// All problems across the workspace, grouped by file, while the panel is open on the Project tab.
    pub fn project_problems(&self) -> Vec<FileProblems> {
        if !self.problems_open || self.problems_tab != ProblemsTab::Project {
            return Vec::new();
        }
        self.lsp.project_problems()
    }

    /// `(errors, warnings, weak)` for the active file, when the Problems panel is open.
    pub fn file_problem_counts(&self) -> (usize, usize, usize) {
        if !self.problems_open {
            return (0, 0, 0);
        }
        match self
            .active_document()
            .filter(|document| self.lsp.supports(&document.path))
        {
            Some(document) => self.lsp.problem_counts(&document.path),
            None => (0, 0, 0),
        }
    }

    /// `(errors, warnings, weak)` across all workspace files, when the Problems panel is open.
    pub fn project_problem_counts(&self) -> (usize, usize, usize) {
        if !self.problems_open {
            return (0, 0, 0);
        }
        self.lsp.project_problem_counts()
    }

    /// Whether the file `path` is open and has changes that are not saved.
    pub fn is_changed(&self, path: &Path) -> bool {
        self.documents
            .iter()
            .any(|document| document.path == path && document.is_dirty())
    }

    /// Records that a document became changed or unchanged.
    pub fn touch(&mut self) {
        self.changes += 1;
        // The language server tells what it is doing by touching the workspace (see `Lsp::open`).
        let summary = self.lsp_summary();
        self.lsp_notice.step(
            &mut self.notifications,
            aimer::time::Instant::now(),
            summary.as_ref(),
        );
    }

    /// Tells the user `message`: as a toast, and in the notification center.
    pub fn notify(&mut self, level: Level, message: impl Into<String>) {
        self.notifications.push(level, message);
    }

    pub fn notify_info(&mut self, message: impl Into<String>) {
        self.notify(Level::Info, message);
    }

    pub fn notify_success(&mut self, message: impl Into<String>) {
        self.notify(Level::Success, message);
    }

    pub fn notify_warning(&mut self, message: impl Into<String>) {
        self.notify(Level::Warning, message);
    }

    pub fn notify_error(&mut self, message: impl Into<String>) {
        self.notify(Level::Error, message);
    }

    /// Whether the language server is at rest while its start is still told as going on, which ends once it has been at rest for
    /// a while: the workspace has to be touched again then, whether or not the server says anything (see [`notifier`]).
    pub fn lsp_notice_is_settling(&self) -> bool {
        self.lsp_notice.is_settling()
    }

    /// How long until the rest of the language server that is going on has lasted long enough to end the notification of its start, if
    /// there is one: see [`LspNotice::settles_in`].
    pub fn lsp_notice_settles_in(&self) -> Option<Duration> {
        self.lsp_notice
            .settles_in(aimer::time::Instant::now())
    }

    /// Whether a job of the language server that says how far it is has begun and is not shown as a fill yet, which it is once it has
    /// gone on for [`refractor_lsp::FILL_AFTER`]: the workspace is to be touched then, whether or not the server says anything meanwhile.
    pub fn lsp_fill_pending(&self) -> bool {
        self.lsp_summary()
            .is_some_and(|summary| summary.fill_pending)
    }

    /// Opens the notification center, or closes it. What it holds was looked at when it opened, and is when it closes: it is
    /// in front of the user for as long as it is open.
    pub fn toggle_notifications(&mut self) {
        self.notifications_open = !self.notifications_open;
        self.notifications.mark_all_read();
    }

    /// Closes the notification center.
    pub fn close_notifications(&mut self) {
        if self.notifications_open {
            self.toggle_notifications();
        }
    }

    /// Tells the user that something is going on, until [`finish_loading`](Self::finish_loading) tells how it ended.
    pub fn begin_loading(&mut self, message: impl Into<String>) -> NotificationId {
        self.notifications.begin(message)
    }

    /// Tells the user how what [`begin_loading`](Self::begin_loading) told of ended.
    pub fn finish_loading(&mut self, id: NotificationId, level: Level, message: impl Into<String>) {
        self.notifications.finish(id, level, message);
    }

    /// The current save or external file-sync notification for the top-right LSP badge, if active.
    pub fn file_activity(&self) -> Option<FileActivity> {
        self.file_activity
    }

    /// Records a file save or external sync notification for the top-right LSP badge and returns its sequence id.
    pub fn record_file_activity(&mut self, kind: FileActivityKind) -> u64 {
        let seq = self.next_activity_seq;
        self.next_activity_seq += 1;
        self.file_activity = Some(FileActivity { kind, seq });
        seq
    }

    /// Clears the badge notification if it still matches `seq` (leaving any newer save or sync intact).
    pub fn clear_file_activity(&mut self, seq: u64) {
        if self
            .file_activity
            .is_some_and(|activity| activity.seq == seq)
        {
            self.file_activity = None;
        }
    }

    /// Whether a `Cargo.toml` manifest has been edited, saved, or reloaded since the last LSP reload.
    pub fn needs_manifest_reload(&self) -> bool {
        self.manifest_dirty
            || self
                .documents
                .iter()
                .any(|document| document.is_cargo_manifest() && document.is_dirty())
    }

    /// Marks that a `Cargo.toml` manifest changed and the language server should be reloaded.
    pub fn mark_manifest_dirty(&mut self) {
        self.manifest_dirty = true;
        self.feature_index.clear();
    }

    /// The Cargo features of the packages of the folder.
    pub fn feature_index(&self) -> Rc<FeatureIndex> {
        Rc::clone(&self.feature_index)
    }

    /// Stops asking the language server for features that the manifests no longer declare, which
    /// would fail its whole check. Not to be called inside an update of the workspace, which the
    /// language server touches when what it is asked changes.
    pub fn retain_declared_features(&self) {
        let mut ticked = self.lsp.features();
        self.feature_index.retain_declared(&mut ticked);
        self.lsp.set_features(ticked);
    }

    /// Clears the pending `Cargo.toml` reload indicator after reloading the language server.
    pub fn clear_manifest_dirty(&mut self) {
        self.manifest_dirty = false;
    }

    /// Records how saving `name` went: triggers the badge save animation if it went well, and reports
    /// why in the status bar if it did not.
    ///
    /// Saving is not done here, and must not be done inside an update of the workspace: a document
    /// that becomes unchanged tells the workspace so, which is an update of its own.
    pub fn report_save(&mut self, name: &str, result: io::Result<()>) {
        match result {
            Ok(()) => {
                self.record_file_activity(FileActivityKind::Save);
            }
            Err(error) => {
                self.notify_error(format!("Could not save {name}: {error}"));
            }
        }
        self.closing = None;
    }

    /// Records what was found of the file of `document` when it was looked at, because something else may have changed it:
    /// a clean reload triggers the badge sync animation, while conflicts/deletions/errors are reported in the status bar.
    /// The tree is read again, since what changed a file may have changed the folder as well.
    pub fn report_external(
        &mut self,
        document: &Document,
        found: &refractor_text::file_sync::Synced,
    ) {
        use refractor_text::file_sync::Synced;
        let name = &document.name;
        let (level, message) = match found {
            Synced::Same => return,
            Synced::Reloaded => {
                self.record_file_activity(FileActivityKind::Sync);
                if document.is_cargo_manifest() {
                    self.mark_manifest_dirty();
                }
                self.closing = None;
                self.refresh();
                return;
            }
            Synced::Conflict => (
                Level::Warning,
                format!(
                    "{name} changed on disk, and so did you: save to overwrite it, or close the tab to discard your changes"
                ),
            ),
            Synced::Deleted => (
                Level::Warning,
                format!("{name} was deleted from disk: save to write it again"),
            ),
            Synced::Failed(why) => (
                Level::Error,
                format!("{name} changed on disk but could not be read: {why}"),
            ),
        };
        self.notify(level, message);
        self.closing = None;
        self.refresh();
    }

    /// The path of `path` from the folder, for the breadcrumb, or the whole path when it is outside it.
    pub fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_path_buf()
    }
}

/// Registers the `rust-analyzer` flycheck hook on `store` and triggers an integrated `cargo check`
/// whose output streams into the read-only Cargo output panel.
pub fn run_cargo_check(store: &ProviderHandle<Workspace>, auto_navigate_first_error: bool) {
    let hook_store = *store;
    let hook: Rc<dyn Fn(&FlycheckEvent)> = Rc::new(move |event| {
        let event = event.clone();
        let notify = notifier(&hook_store);
        hook_store.update(move |space| {
            space.handle_flycheck_event(&event, notify);
        });
    });
    store.update(|space| {
        space.lsp.set_flycheck_hook(hook);
        space.start_cargo_check(auto_navigate_first_error);
    });
}

/// What a document calls when it becomes changed or unchanged: it touches the workspace, which is how
/// what shows the change (a tab, a row of the tree) is drawn again. It is not called on each keystroke.
pub fn notifier(handle: &ProviderHandle<Workspace>) -> Rc<dyn Fn()> {
    let handle = *handle;
    let looking_again = Rc::new(std::cell::Cell::new(false));
    let waiting_for_fill = Rc::new(std::cell::Cell::new(false));
    Rc::new(move || {
        let (mut settling, mut fill_pending) = (false, false);
        handle.update(|space| {
            space.touch();
            settling = space.lsp_notice_is_settling();
            fill_pending = space.lsp_fill_pending();
        });
        if settling && !looking_again.replace(true) {
            look_again_later(
                &handle,
                LspNotice::SETTLE + Duration::from_millis(100),
                Rc::clone(&looking_again),
                |space| {
                    space
                        .lsp_notice_settles_in()
                        .map(|wait| wait + Duration::from_millis(100))
                },
            );
        }
        if fill_pending && !waiting_for_fill.replace(true) {
            look_again_later(
                &handle,
                refractor_lsp::FILL_AFTER + Duration::from_millis(50),
                Rc::clone(&waiting_for_fill),
                |space| {
                    space
                        .lsp_fill_pending()
                        .then_some(refractor_lsp::FILL_AFTER + Duration::from_millis(50))
                },
            );
        }
    })
}

/// A server at rest says nothing, and a job that has not gone on long enough to be shown as a fill says nothing more of that, so what
/// ends the notification of its start and what turns its bar into a fill is time: the workspace is touched once it has passed
/// (for the first, see [`LspNotice::SETTLE`]).
///
/// What was waited for may have been broken and begun again meanwhile (a check that starts while the server was at rest), so the look
/// that finds it not over asks `next` how long to wait for the next one, and goes on until `next` says there is nothing to wait for.
/// `waiting` is set until then, which is what keeps a second wait from being begun beside this one; nothing else touches the workspace
/// once the server has nothing more to say, so a wait that ended with the notification still going on would leave it so.
fn look_again_later(
    handle: &ProviderHandle<Workspace>,
    mut after: Duration,
    waiting: Rc<std::cell::Cell<bool>>,
    next: impl Fn(&Workspace) -> Option<Duration> + 'static,
) {
    let Some(venus) = Venus::current() else {
        waiting.set(false);
        return;
    };
    let handle = *handle;
    let sleeper = venus.clone();
    venus.spawn(async move {
        loop {
            let _ = sleeper.sleep(after).await;
            let mut again = None;
            handle.update(|space| {
                space.touch();
                again = next(space);
            });
            match again {
                Some(wait) => after = wait,
                None => break,
            }
        }
        waiting.set(false);
    });
}

/// Tells the user that something is going on, as a toast with a spinner, until [`finish_loading`] tells how it ended. Done outside
/// an update of the workspace, for what is done in the background.
pub fn begin_loading(
    store: &ProviderHandle<Workspace>,
    message: impl Into<String>,
) -> NotificationId {
    let message = message.into();
    let mut id = None;
    store.update(|space| id = Some(space.begin_loading(message.clone())));
    id.expect("the update was made")
}

/// Says more of what [`begin_loading`] told of.
pub fn update_loading(
    store: &ProviderHandle<Workspace>,
    id: NotificationId,
    message: impl Into<String>,
) {
    let message = message.into();
    store.update(|space| space.notifications.update(id, message.clone()));
}

/// Tells how what [`begin_loading`] told of ended: the notification is changed where it is.
pub fn finish_loading(
    store: &ProviderHandle<Workspace>,
    id: NotificationId,
    level: Level,
    message: impl Into<String>,
) {
    let message = message.into();
    store.update(|space| space.finish_loading(id, level, message.clone()));
}

/// Clears `file_activity` after [`FILE_ACTIVITY_DURATION`] if no newer activity superseded `seq`.
pub fn schedule_clear_file_activity(store: &ProviderHandle<Workspace>, seq: u64) {
    let Some(venus) = Venus::current() else {
        return;
    };
    let store = *store;
    let sleeper = venus.clone();
    venus.spawn(async move {
        let _ = sleeper.sleep(FILE_ACTIVITY_DURATION).await;
        store.update(|space| space.clear_file_activity(seq));
    });
}

/// Saves `document`: the file is written, the language server is told that it was, which makes it check the project, and git is
/// asked again. The save is made here and not inside an update of the workspace, because a document that becomes unchanged tells the
/// workspace so, which is an update. Used for a save by hand and for a save by itself, which are the same.
pub fn save_document(store: &ProviderHandle<Workspace>, document: &Rc<Document>) {
    // Nothing is written of a file that is read-only, so nothing is said to have been.
    if document.is_read_only() && !document.is_dirty() {
        return;
    }
    let result = document.save();
    let ok = result.is_ok();
    if ok {
        if document.is_cargo_manifest() {
            store.read().retain_declared_features();
        }
        store.read().lsp().saved(&document.path);
    }
    let mut seq = None;
    store.update(|space| {
        space.report_save(&document.name, result);
        if ok {
            if document.is_cargo_manifest() {
                space.mark_manifest_dirty();
            }
            seq = space
                .file_activity()
                .map(|activity| activity.seq);
        }
    });
    if let Some(seq) = seq {
        schedule_clear_file_activity(store, seq);
    }
    // What git says of the file changes with the save.
    refresh_status(store);
}

/// Saves any dirty open `Cargo.toml` manifests, clears the pending manifest-reload indicator,
/// and asks the language server to reload the Cargo workspace so new dependencies take effect.
pub fn reload_manifest_workspace(store: &ProviderHandle<Workspace>) {
    let (dirty_manifests, lsp) = {
        let space = store.read();
        let manifests: Vec<Rc<Document>> = space
            .documents
            .iter()
            .filter(|doc| doc.is_cargo_manifest() && doc.is_dirty())
            .cloned()
            .collect();
        (manifests, space.lsp())
    };
    let mut saved_any = false;
    for manifest in &dirty_manifests {
        let result = manifest.save();
        if result.is_ok() {
            saved_any = true;
        } else {
            store.update(|space| space.report_save(&manifest.name, result));
            return;
        }
    }
    store.update(|space| {
        space.clear_manifest_dirty();
        space.touch();
    });
    store.read().retain_declared_features();
    lsp.reload_workspace();
    if saved_any {
        refresh_status(store);
    }
}

/// Asks git for the status of the folder, and gives the answer to the workspace when it comes. Git is
/// a program, so it runs off the UI thread: the tree and the tabs show the answer when it arrives, and
/// are drawn without it until then. Does nothing outside the UI thread.
pub fn refresh_status(handle: &ProviderHandle<Workspace>) {
    let Some(venus) = Venus::current() else {
        return;
    };
    let handle = *handle;
    let (root, prompt) = {
        let space = handle.read();
        (space.root.clone(), space.git_prompt())
    };
    let blocking = venus.clone();
    venus.spawn(async move {
        let asked = root.clone();
        let (status, changed, unpushed, merge, stashes) = blocking
            .spawn_blocking(move || {
                (
                    git::status_of(&asked),
                    git::changed_files(&asked).ok(),
                    git::unpushed_info(&asked).ok(),
                    git::merge_in_progress(&asked),
                    git::stashes(&asked).unwrap_or_default(),
                )
            })
            .await;
        if let Some(status) = status {
            handle.update(|space| space.set_status(&root, status));
        }
        if let Some(changed) = changed {
            prompt.set_snapshot(changed, unpushed, merge, stashes);
        }
    });
}

/// Refreshes the Git sidebar panel's changed files and unpushed commits from `git2`.
pub fn refresh_git_panel(handle: &ProviderHandle<Workspace>) {
    let (root, prompt) = {
        let space = handle.read();
        (space.root.clone(), space.git_prompt())
    };
    let Some(venus) = Venus::current() else {
        match git::changed_files(&root) {
            Ok(files) => {
                let unpushed = git::unpushed_info(&root).ok();
                prompt.set_snapshot(
                    files,
                    unpushed,
                    git::merge_in_progress(&root),
                    git::stashes(&root).unwrap_or_default(),
                );
                prompt.set_error(None);
            }
            Err(err) => prompt.set_error(Some(err)),
        }
        return;
    };
    let blocking = venus.clone();
    venus.spawn(async move {
        let (files_res, unpushed, merge, stashes) = blocking
            .spawn_blocking(move || {
                (
                    git::changed_files(&root),
                    git::unpushed_info(&root).ok(),
                    git::merge_in_progress(&root),
                    git::stashes(&root).unwrap_or_default(),
                )
            })
            .await;
        match files_res {
            Ok(files) => {
                prompt.set_snapshot(files, unpushed, merge, stashes);
                prompt.set_error(None);
            }
            Err(err) => prompt.set_error(Some(err)),
        }
    });
}

/// Toggles the left sidebar between the Git panel (`CmdOrCtrl+2`) and the File Tree.
pub fn toggle_git_panel(handle: &ProviderHandle<Workspace>) {
    let is_git = handle.read().side_panel_tab == SidePanelTab::Git;
    if is_git {
        handle.update(|space| {
            space.side_panel_tab = SidePanelTab::Files;
            if let Some(doc) = space.active_document() {
                doc.focus.request_focus();
            }
        });
        aimer::events::window::request_animation_frame();
    } else {
        open_git_commit(handle);
    }
}

/// Saves any open dirty documents, switches the sidebar to the Git panel, and refreshes its state.
pub fn open_git_commit(handle: &ProviderHandle<Workspace>) {
    let dirty_docs: Vec<Rc<Document>> = handle
        .read()
        .documents
        .iter()
        .filter(|doc| doc.is_dirty())
        .cloned()
        .collect();
    for doc in &dirty_docs {
        save_document(handle, doc);
    }
    let prompt = handle.read().git_prompt();
    handle.update(|space| {
        space.side_panel_tab = SidePanelTab::Git;
    });
    refresh_git_panel(handle);
    prompt.focus_message();
    aimer::events::window::request_animation_frame();
}

/// Switches the sidebar to the Git panel and refreshes unpushed commits so the user can review and push.
pub fn open_git_push(handle: &ProviderHandle<Workspace>) {
    handle.update(|space| {
        space.side_panel_tab = SidePanelTab::Git;
    });
    refresh_git_panel(handle);
    aimer::events::window::request_animation_frame();
}

/// The folder to start on: the first of what the command line names (a folder, or a file, which
/// gives the folder it is in), the `REFRACTOR_ROOT` variable, the folder the app was started in
/// (unless it is the root of the disk, which is where an app launched from the desktop starts), and the
/// home folder that is a folder. No folder of the machine that built the app is named here: a release
/// build runs elsewhere.
pub fn choose_root(
    argument: Option<PathBuf>,
    variable: Option<PathBuf>,
    current: Option<PathBuf>,
    home: Option<PathBuf>,
) -> PathBuf {
    let from_argument = argument.map(|path| {
        if path.is_file() {
            path.parent()
                .map_or(path.clone(), Path::to_path_buf)
        } else {
            path
        }
    });
    let current = current.filter(|path| path.parent().is_some());
    [from_argument, variable, current, home]
        .into_iter()
        .flatten()
        .find(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Returns a workspace directory only when explicitly requested by CLI argument or `REFRACTOR_ROOT`.
pub fn explicit_root(argument: Option<PathBuf>, variable: Option<PathBuf>) -> Option<PathBuf> {
    let from_argument = argument.map(|path| {
        if path.is_file() {
            path.parent()
                .map_or(path.clone(), Path::to_path_buf)
        } else {
            path
        }
    });
    [from_argument, variable]
        .into_iter()
        .flatten()
        .find(|path| path.is_dir())
        .map(|path| std::fs::canonicalize(&path).unwrap_or(path))
}

/// Opens `root` in the current window: records it in recent workspaces, sets `root`, restores its
/// saved session (or `src/main.rs`), starts session persistence, and refreshes git status.
pub fn open_workspace(store: &ProviderHandle<Workspace>, root: PathBuf) {
    if !root.is_dir() {
        return;
    }
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    RecentWorkspaces::record_and_save(&root);
    store.update(|space| {
        space.documents.clear();
        space.active = None;
        space.pinned.clear();
        space.svg_previews.clear();
        space.settings_open = false;
        space.set_root(root);
    });
    if !crate::session::Session::restore_from_disk(store) {
        let notify = notifier(store);
        store.update(|space| {
            let main = space.root.join("src").join("main.rs");
            if space.documents.is_empty() && main.is_file() {
                let _ = space.open(&main, notify);
            }
        });
    }
    crate::session::Session::keep(*store);
    refresh_status(store);
    aimer::events::window::request_animation_frame();
}

pub mod diff;
mod format;
mod ignored;
mod import;
mod linked_place;
mod preview;
mod read_only;
mod rename;
mod search_scope;
mod sudoku_tab;
mod tabs;
mod tree_actions;
mod web_pages;
pub use self::format::{FormatStyle, format_active_document};
pub use self::rename::Renamed;
pub use self::tree_actions::run_tree_action;

#[cfg(test)]
mod tests {
    use refractor_lsp::Position;
    use std::cell::Cell;

    use super::*;
    use refractor_base::scratch::Scratch;

    fn notify() -> Rc<dyn Fn()> {
        Rc::new(|| {})
    }

    fn workspace(scratch: &Scratch) -> Workspace {
        Workspace::new(scratch.0.clone())
    }

    #[test]
    fn a_rust_file_asks_the_server_for_its_completions_and_other_files_have_no_source() {
        let scratch = Scratch::new("completions");
        let rust = scratch.file("a.rs", "fn a() {}\n");
        let text = scratch.file("a.txt", "notes\n");
        let mut space = workspace(&scratch);
        space.open(&rust, notify()).unwrap();
        space.open(&text, notify()).unwrap();
        let by_name = |name: &str| {
            space
                .documents
                .iter()
                .find(|document| document.name == name)
                .unwrap()
                .completions()
                .is_some()
        };
        assert!(by_name("a.rs"));
        assert!(!by_name("a.txt"));
    }

    /// A place in `path` at `line` and `character`, `width` characters wide.
    fn place(path: &Path, line: u32, character: u32, width: u32) -> Place {
        Place {
            path: path.to_path_buf(),
            at: Position { line, character },
            end: Position {
                line,
                character: character + width,
            },
        }
    }

    #[test]
    fn going_to_a_place_opens_the_file_and_puts_the_caret_at_the_byte_the_position_is() {
        let scratch = Scratch::new("go-to-place");
        let a = scratch.file("a.rs", "fn a() {}\n");
        // The first line has an accent in it, which is two bytes and one character, and the server counts characters here.
        let b = scratch.file("b.rs", "// caf\u{e9}\nfn target() {}\n");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        space
            .go_to_place(&place(&b, 1, 3, 6), notify())
            .unwrap();
        let active = space
            .active_document()
            .expect("the file was opened and is the one shown");
        assert_eq!(active.path, b);
        // Line 1 begins after "// café\n", which is 9 bytes (the accent is two), and the name is 3 characters in.
        assert_eq!(active.controller.value().selection().range(), 9 + 3..9 + 3);
        // The text area is asked to show the name, which is `target`: from where the caret is to the end of it.
        assert_eq!(
            active.controller.take_locate(),
            Some(9 + 3..9 + 9),
            "the whole name, and not only where it starts"
        );
        assert_eq!(space.documents.len(), 2);
    }

    #[test]
    fn going_to_a_line_opens_the_file_and_shows_the_bytes_at_the_column() {
        let scratch = Scratch::new("go-to-line");
        let a = scratch.file("a.txt", "one\r\n// caf\u{e9} needle\nthree");
        let mut space = workspace(&scratch);
        // The second line (counted from 1), seven bytes in: `needle` is after the accent, which is two bytes.
        space
            .go_to_line(&a, 2, "// caf\u{e9} ".len(), 6, notify())
            .unwrap();
        let active = space
            .active_document()
            .expect("the file was opened and is the one shown");
        let line = active.controller.snapshot().line_range(1);
        let start = line.start + "// caf\u{e9} ".len();
        assert_eq!(active.controller.value().selection().range(), start..start);
        assert_eq!(active.controller.take_locate(), Some(start..start + 6));
    }

    #[test]
    fn going_to_bytes_opens_the_file_shows_them_and_clamps_to_the_text() {
        let scratch = Scratch::new("go-to-bytes");
        let a = scratch.file("a.txt", "one\ncaf\u{e9}\n");
        let b = scratch.file("b.txt", "b");
        let mut space = workspace(&scratch);
        space.go_to_bytes(&a, 4..9, notify()).unwrap();
        let active = space.active_document().expect("shown");
        assert_eq!(active.path, a);
        assert_eq!(active.controller.value().selection().range(), 4..4);
        assert_eq!(active.controller.take_locate(), Some(4..9));
        space
            .go_to_bytes(&b, 99..120, notify())
            .unwrap();
        assert_eq!(
            space
                .active_document()
                .unwrap()
                .controller
                .value()
                .selection()
                .range(),
            1..1
        );
        space.go_to_bytes(&a, 0..0, notify()).unwrap();
        assert_eq!(space.documents.len(), 2, "an open file is not opened again");
        assert!(
            space
                .go_to_bytes(&scratch.0.join("gone.txt"), 0..0, notify())
                .is_err()
        );
    }

    #[test]
    fn going_to_a_line_that_is_not_there_goes_to_the_end_of_the_text_and_not_past_it() {
        let scratch = Scratch::new("go-to-line-past");
        let a = scratch.file("a.txt", "one\ntwo");
        let mut space = workspace(&scratch);
        space
            .go_to_line(&a, 99, 99, 5, notify())
            .unwrap();
        let active = space.active_document().unwrap();
        let len = active.controller.value().len();
        assert_eq!(active.controller.value().selection().range(), len..len);
        // A line of zero, which is not a line number, is the first.
        space.go_to_line(&a, 0, 0, 1, notify()).unwrap();
        assert_eq!(
            space
                .active_document()
                .unwrap()
                .controller
                .value()
                .selection()
                .range(),
            0..0
        );
    }

    #[test]
    fn going_to_a_line_of_a_file_that_is_not_there_is_an_error_and_changes_nothing() {
        let scratch = Scratch::new("go-to-line-missing");
        let mut space = workspace(&scratch);
        assert!(
            space
                .go_to_line(&scratch.0.join("gone.txt"), 1, 0, 1, notify())
                .is_err()
        );
        assert!(space.documents.is_empty());
    }

    #[test]
    fn going_to_a_place_in_a_file_that_is_open_shows_it_and_does_not_open_it_again() {
        let scratch = Scratch::new("go-to-open");
        let a = scratch.file("a.rs", "one\ntwo\nthree\n");
        let b = scratch.file("b.rs", "b");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        space
            .go_to_place(&place(&a, 2, 2, 2), notify())
            .unwrap();
        assert_eq!(space.documents.len(), 2, "it was open");
        let active = space.active_document().unwrap();
        assert_eq!(
            (
                active.path.clone(),
                active.controller.value().selection().range()
            ),
            (a, 10..10)
        );
        // A position past the end of the text is the end of it, and one in a file that cannot be read is not gone to.
        space
            .go_to_place(&place(&b, 50, 50, 4), notify())
            .unwrap();
        assert_eq!(
            space
                .active_document()
                .unwrap()
                .controller
                .value()
                .selection()
                .range(),
            1..1
        );
        assert!(
            space
                .go_to_place(&place(&scratch.0.join("missing.rs"), 0, 0, 1), notify())
                .is_err()
        );
        assert_eq!(
            space.active_document().unwrap().path,
            b,
            "what is shown is as it was"
        );
    }

    #[test]
    fn the_panel_of_problems_is_shut_until_it_is_asked_for_and_is_opened_and_shut_by_asking() {
        let scratch = Scratch::new("problems");
        let a = scratch.file("a.rs", "fn a() {}\n");
        let mut space = workspace(&scratch);
        assert!(
            !space.problems_open,
            "a workspace begins with the panel shut"
        );
        space.open(&a, notify()).unwrap();
        assert!(!space.problems_open, "opening a file does not open it");
        space.toggle_problems();
        assert!(space.problems_open);
        space.toggle_problems();
        assert!(!space.problems_open);
        space.toggle_problems();
        space.close_problems();
        assert!(!space.problems_open);
        space.close_problems();
        assert!(!space.problems_open, "shut is shut");
        // Closing the last tab leaves the panel as it was: it has nothing to show, and shows that.
        space.toggle_problems();
        let id = space.documents[0].id;
        space.close(id);
        assert!(space.problems_open);
        assert!(space.problems().is_empty(), "no document, no problems");
    }

    #[test]
    fn problems_tabs_switch_when_open_on_other_tab_and_toggle_closed_when_pressed_again() {
        let scratch = Scratch::new("problems-tabs");
        let mut space = workspace(&scratch);
        assert!(!space.problems_open);
        assert_eq!(space.problems_tab, ProblemsTab::File);

        // Cmd+Shift+P opens directly to Project tab.
        space.toggle_problems_tab(ProblemsTab::Project);
        assert!(space.problems_open);
        assert_eq!(space.problems_tab, ProblemsTab::Project);

        // Cmd+P switches to File tab without closing.
        space.toggle_problems_tab(ProblemsTab::File);
        assert!(space.problems_open);
        assert_eq!(space.problems_tab, ProblemsTab::File);

        // Cmd+P again closes the panel.
        space.toggle_problems_tab(ProblemsTab::File);
        assert!(!space.problems_open);

        // select_problems_tab opens and picks the tab.
        space.select_problems_tab(ProblemsTab::Project);
        assert!(space.problems_open);
        assert_eq!(space.problems_tab, ProblemsTab::Project);

        // Cmd+Shift+P again closes the panel.
        space.toggle_problems_tab(ProblemsTab::Project);
        assert!(!space.problems_open);
    }

    #[cfg(not(windows))]
    #[test]
    fn terminal_panel_toggles_independently_of_problems_and_manages_multiple_sessions() {
        let scratch = Scratch::new("terminal-panel");
        let mut space = workspace(&scratch);
        assert!(!space.terminal_open);
        assert!(!space.problems_open);
        assert!(space.terminals().is_empty());

        // First toggle opens the terminal panel and spawns one shell session.
        space.toggle_terminal();
        assert!(space.terminal_open);
        assert!(!space.problems_open);
        assert_eq!(space.terminals().len(), 1);
        let first_id = space
            .active_terminal_id()
            .expect("first terminal active");

        // Second toggle hides the terminal panel while keeping the session alive.
        space.toggle_terminal();
        assert!(!space.terminal_open);
        assert_eq!(space.terminals().len(), 1);

        // Re-toggling reuses the existing session without spawning a duplicate.
        space.toggle_terminal();
        assert!(space.terminal_open);
        assert_eq!(space.terminals().len(), 1);
        assert_eq!(space.active_terminal_id(), Some(first_id));

        // Creating a second terminal session activates it.
        space.new_terminal();
        assert_eq!(space.terminals().len(), 2);
        let second_id = space
            .active_terminal_id()
            .expect("second terminal active");
        assert_ne!(first_id, second_id);

        // Problems panel toggles independently without closing the terminal panel.
        space.toggle_problems();
        assert!(space.problems_open);
        assert!(space.terminal_open);
        space.close_problems();
        assert!(!space.problems_open);
        assert!(space.terminal_open);

        // Closing sessions switches to the remaining one, and closing the last closes the panel.
        space.close_terminal(second_id);
        assert!(space.terminal_open);
        assert_eq!(space.active_terminal_id(), Some(first_id));
        space.close_terminal(first_id);
        assert!(!space.terminal_open);
        assert!(space.terminals().is_empty());
    }

    #[cfg(not(windows))]
    #[test]
    fn closing_terminal_with_running_foreground_process_stages_confirmation_until_confirmed_or_cancelled()
     {
        use aimer::time::{Duration, Instant};

        let scratch = Scratch::new("terminal-confirm-close");
        let mut space = workspace(&scratch);
        space.toggle_terminal();
        let id = space
            .active_terminal_id()
            .expect("terminal active");
        let session = space.terminals()[0].session.clone();

        // Start a foreground child process (`sleep 30`) so the shell's foreground pgrp differs.
        session
            .write_bytes(b"sleep 30\n")
            .expect("write sleep command");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !session.has_running_foreground_process() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            session.has_running_foreground_process(),
            "sleep should be detected as a running foreground process"
        );

        // Requesting close stages confirmation instead of closing immediately.
        space.request_close_terminal(id);
        let pending = space
            .pending_terminal_close()
            .expect("confirmation should be staged");
        assert_eq!(pending.tab_id, id);
        assert_eq!(space.terminals().len(), 1);
        assert!(space.terminal_open);

        // Cancelling clears confirmation and keeps the session open.
        space.cancel_close_terminal();
        assert!(space.pending_terminal_close().is_none());
        assert_eq!(space.terminals().len(), 1);

        // Requesting again and confirming closes the tab and hides the panel.
        space.request_close_terminal(id);
        assert!(space.pending_terminal_close().is_some());
        space.confirm_close_terminal();
        assert!(space.pending_terminal_close().is_none());
        assert!(space.terminals().is_empty());
        assert!(!space.terminal_open);
    }

    #[cfg(not(windows))]
    #[test]
    fn run_command_in_terminal_records_mru_history_and_spawns_terminal_tab() {
        let scratch = Scratch::new("run-anything-exec");
        let mut space = workspace(&scratch);
        assert!(space.recent_commands().is_empty());

        space.run_command_in_terminal("   ");
        assert!(space.recent_commands().is_empty());
        assert!(!space.terminal_open);

        space.run_command_in_terminal("echo first");
        assert!(space.terminal_open);
        assert_eq!(space.terminals().len(), 1);
        assert_eq!(space.terminals()[0].title, "echo first");
        assert_eq!(space.recent_commands(), &["echo first"]);

        space.run_command_in_terminal("echo second");
        assert_eq!(space.terminals().len(), 2);
        assert_eq!(space.recent_commands(), &["echo second", "echo first"]);

        space.run_command_in_terminal("echo first");
        assert_eq!(space.recent_commands(), &["echo first", "echo second"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_git_line_of_run_anything_is_run_by_the_git_program_in_a_terminal_like_any_other() {
        let scratch = Scratch::new("run-anything-git");
        let mut space = workspace(&scratch);
        for line in ["git commit -m fix", "git push", "git merge --continue"] {
            space.run_command_in_terminal(line);
            assert_eq!(
                space.terminals().last().expect("spawned").title,
                line,
                "a terminal runs the line"
            );
            assert_eq!(space.recent_commands()[0], line);
        }
        assert_eq!(space.terminals().len(), 3, "one terminal for each");
        assert_ne!(
            space.side_panel_tab,
            SidePanelTab::Git,
            "the Git panel is not opened in its place"
        );
    }

    #[test]
    fn the_text_of_a_file_that_is_open_is_the_editors_with_its_changes_and_a_file_that_is_not_open_has_none()
     {
        let scratch = Scratch::new("buffer-of");
        let file = scratch.file("a.rs", "one\ntwo\n");
        let closed = scratch.file("b.rs", "x\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&file, notify()).unwrap();
        let document = space.active_document().expect("open").clone();
        document
            .controller
            .replace_range(0..0, "zero\n");
        let text = space.buffer_of(&file).expect("open");
        assert_eq!(
            text.slice(0..text.len()).to_string(),
            "zero\none\ntwo\n",
            "what is not saved is in it"
        );
        assert!(
            space.buffer_of(&closed).is_none(),
            "a file that is not open is the disk's"
        );
    }

    #[test]
    fn opening_a_file_shows_it_and_opening_it_again_shows_the_same_tab() {
        let scratch = Scratch::new("open");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        assert_eq!(space.documents.len(), 2);
        assert_eq!(space.active_document().unwrap().name, "b.rs");
        space.open(&a, notify()).unwrap();
        assert_eq!(space.documents.len(), 2, "a is not opened twice");
        assert_eq!(space.active_document().unwrap().name, "a.rs");
        assert_ne!(space.documents[0].id, space.documents[1].id);
    }

    #[test]
    fn the_notification_center_opens_and_closes_and_what_was_in_it_when_it_opened_is_read() {
        let scratch = Scratch::new("center");
        let mut space = workspace(&scratch);
        space.notify_error("one");
        space.notify_info("two");
        assert_eq!(space.notifications.unread_count(), 2);
        assert!(!space.notifications_open);

        space.toggle_notifications();
        assert!(space.notifications_open);
        assert_eq!(space.notifications.unread_count(), 0, "it was looked at");

        space.notify_success("three");
        assert_eq!(
            space.notifications.unread_count(),
            1,
            "something new that came meanwhile"
        );
        space.toggle_notifications();
        assert!(!space.notifications_open);
        assert_eq!(
            space.notifications.unread_count(),
            0,
            "it was in front of the user until it was closed"
        );

        space.toggle_notifications();
        space.close_notifications();
        space.close_notifications();
        assert!(!space.notifications_open, "closing it twice is closing it");
    }

    #[test]
    fn closing_the_folder_closes_the_center_and_keeps_what_it_held() {
        let scratch = Scratch::new("center-close");
        let mut space = workspace(&scratch);
        space.notify_error("kept");
        space.toggle_notifications();
        space.close_workspace();
        assert!(!space.notifications_open);
        assert_eq!(
            space.notifications.items().len(),
            1,
            "what was told is not lost with the folder"
        );
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_reported_and_changes_nothing() {
        let scratch = Scratch::new("openfail");
        let mut space = workspace(&scratch);
        let open = scratch.file("a.rs", "a");
        space.open(&open, notify()).unwrap();
        assert!(
            space
                .open(&scratch.0.join("missing.rs"), notify())
                .is_err()
        );
        assert_eq!(space.documents.len(), 1);
        assert_eq!(space.active_document().unwrap().name, "a.rs");
        let said = space
            .notifications
            .latest()
            .expect("the failure is told");
        assert!(said.message.contains("missing.rs"), "{said:?}");
        assert_eq!(said.level, Level::Error);
        space.open(&open, notify()).unwrap();
        assert_eq!(
            space.notifications.items().len(),
            1,
            "opening a file that opens says nothing more"
        );
    }

    #[test]
    fn closing_the_shown_tab_shows_the_one_beside_it_and_closing_the_last_shows_nothing() {
        let scratch = Scratch::new("close");
        let mut space = workspace(&scratch);
        for name in ["a.rs", "b.rs", "c.rs"] {
            let path = scratch.file(name, name);
            space.open(&path, notify()).unwrap();
        }
        let ids: Vec<u64> = space
            .documents
            .iter()
            .map(|document| document.id)
            .collect();
        space.activate(ids[1]);
        space.close(ids[1]);
        assert_eq!(space.active, Some(ids[2]), "the one that took its place");
        space.close(ids[2]);
        assert_eq!(
            space.active,
            Some(ids[0]),
            "the last tab closed: the one before"
        );
        space.close(ids[0]);
        assert_eq!(space.active, None);
        assert!(space.active_document().is_none());
        space.close(999);
    }

    #[test]
    fn a_folder_in_the_tree_opens_and_closes() {
        let scratch = Scratch::new("toggle");
        scratch.file("src/main.rs", "");
        let mut space = workspace(&scratch);
        assert_eq!(space.rows().len(), 1);
        space.toggle(&scratch.0.join("src"));
        assert_eq!(space.rows().len(), 2);
        space.toggle(&scratch.0.join("src"));
        assert_eq!(space.rows().len(), 1);
    }

    #[test]
    fn the_workspace_knows_which_open_files_have_unsaved_changes() {
        let scratch = Scratch::new("changed");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        let mut space = workspace(&scratch);
        space
            .open(&a, Rc::new(move || counted.set(counted.get() + 1)))
            .unwrap();
        space.open(&b, notify()).unwrap();
        assert!(
            !space
                .documents
                .iter()
                .any(|document| document.is_dirty())
        );

        space.documents[0]
            .controller
            .set_text("changed");
        assert!(space.is_changed(&a) && !space.is_changed(&b));
        assert!(
            space
                .documents
                .iter()
                .any(|document| document.is_dirty())
        );
        assert_eq!(changes.get(), 1, "the owner was told once");

        space.documents[0].save().unwrap();
        assert!(
            !space
                .documents
                .iter()
                .any(|document| document.is_dirty())
        );
    }

    #[test]
    fn the_folder_has_a_name_a_branch_and_paths_from_it() {
        let scratch = Scratch::new("names");
        scratch.file(".git/HEAD", "ref: refs/heads/main\n");
        let space = workspace(&scratch);
        assert!(space.name().starts_with("refractor-names"));
        assert_eq!(space.branch.as_deref(), Some("main"));
        assert_eq!(
            space.relative(&scratch.0.join("src/lib.rs")),
            PathBuf::from("src/lib.rs")
        );
        assert_eq!(
            space.relative(Path::new("/elsewhere/x.rs")),
            PathBuf::from("/elsewhere/x.rs")
        );
    }

    #[test]
    fn a_tab_with_unsaved_changes_closes_on_the_second_request_and_one_without_closes_at_once() {
        let scratch = Scratch::new("closing");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        let (first, second) = (space.documents[0].id, space.documents[1].id);

        space.request_close(second);
        assert_eq!(space.documents.len(), 1, "no changes: closed at once");

        space.documents[0]
            .controller
            .set_text("changed");
        space.request_close(first);
        assert_eq!(space.documents.len(), 1, "changed: not closed");
        let said = space
            .notifications
            .latest()
            .expect("the unsaved changes are told");
        assert!(said.message.contains("unsaved"), "{said:?}");
        assert_eq!(said.level, Level::Warning);
        space.request_close(first);
        assert!(
            space.documents.is_empty(),
            "asked again: closed, and the changes are gone"
        );
        assert!(space.closing.is_none());
        assert_eq!(
            space.notifications.items().len(),
            1,
            "closing says nothing more"
        );
    }

    #[test]
    fn what_was_found_of_a_file_that_something_else_changed_is_a_message_unless_it_is_what_nothing_needs_said_of()
     {
        use refractor_text::file_sync::Synced;
        let scratch = Scratch::new("external");
        let path = scratch.file("a.rs", "a");
        let mut space = workspace(&scratch);
        space.open(&path, notify()).unwrap();
        let document = Rc::clone(&space.documents[0]);
        space.report_external(&document, &Synced::Same);
        assert!(
            space.notifications.is_empty(),
            "nothing found, nothing said"
        );
        space.report_external(&document, &Synced::Reloaded);
        assert!(
            space.notifications.is_empty(),
            "a clean reload notifies via the LSP badge instead of a notification"
        );
        assert_eq!(
            space.file_activity().map(|a| a.kind),
            Some(FileActivityKind::Sync)
        );
        space.report_external(&document, &Synced::Conflict);
        let said = space
            .notifications
            .latest()
            .expect("a conflict is said");
        assert_eq!(said.level, Level::Warning);
        let said = said.message.clone();
        assert!(
            said.starts_with("a.rs changed on disk, and so did you"),
            "{said}"
        );
        assert!(
            said.contains("save to overwrite") && said.contains("close"),
            "what can be done is said: {said}"
        );
        space.report_external(&document, &Synced::Deleted);
        let said = space
            .notifications
            .latest()
            .expect("a deletion is said");
        assert_eq!(
            said.message,
            "a.rs was deleted from disk: save to write it again"
        );
        assert_eq!(said.level, Level::Warning);
        space.report_external(
            &document,
            &Synced::Failed("stream did not contain valid UTF-8".to_owned()),
        );
        let said = space
            .notifications
            .latest()
            .expect("a failure is said");
        assert_eq!(
            said.message,
            "a.rs changed on disk but could not be read: stream did not contain valid UTF-8"
        );
        assert_eq!(said.level, Level::Error);
        assert_eq!(space.closing, None);
    }

    #[test]
    fn how_a_save_went_is_a_message_only_when_it_went_wrong() {
        let scratch = Scratch::new("saving");
        let path = scratch.file("a.rs", "a");
        let mut space = workspace(&scratch);
        space.open(&path, notify()).unwrap();
        space.documents[0]
            .controller
            .set_text("saved text");
        let (name, result) = (space.documents[0].name.clone(), space.documents[0].save());
        space.report_save(&name, result);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "saved text");
        assert!(
            space.notifications.is_empty(),
            "a save that went well says nothing"
        );
        let first_seq = space
            .file_activity()
            .expect("a successful save records a save badge activity");
        assert_eq!(first_seq.kind, FileActivityKind::Save);

        space.documents[0].controller.set_text("more");
        std::fs::remove_dir_all(&scratch.0).unwrap();
        let result = space.documents[0].save();
        space.report_save(&name, result);
        let said = space
            .notifications
            .latest()
            .expect("the failure is told");
        assert!(said.message.starts_with("Could not save a.rs"), "{said:?}");
        assert_eq!(said.level, Level::Error);
        assert_eq!(
            space.file_activity(),
            Some(first_seq),
            "a failed save does not trigger a new save activity"
        );
        space.report_save(&name, Ok(()));
        assert_eq!(
            space.notifications.items().len(),
            1,
            "a save that went well says nothing more, and what the last one said is kept"
        );
        let second = space
            .file_activity()
            .expect("second save activity");
        assert_eq!(second.kind, FileActivityKind::Save);
        assert!(second.seq > first_seq.seq);

        // Clearing an older sequence does not clear a newer activity.
        space.clear_file_activity(first_seq.seq);
        assert_eq!(space.file_activity(), Some(second));
        space.clear_file_activity(second.seq);
        assert_eq!(space.file_activity(), None);
        assert!(
            FILE_ACTIVITY_DURATION >= Duration::from_secs(1),
            "save and sync animation must last at least 1 second"
        );
    }

    #[test]
    fn a_document_tells_its_owner_it_is_unchanged_after_a_save_outside_any_update_of_the_workspace()
    {
        // The owner is told from inside `save`, and updates the workspace in answer: the save must
        // not be made from inside an update of the workspace, or that is an update inside one.
        let scratch = Scratch::new("nested");
        let path = scratch.file("a.rs", "a");
        let told = Rc::new(Cell::new(0));
        let counted = Rc::clone(&told);
        let mut space = workspace(&scratch);
        space
            .open(&path, Rc::new(move || counted.set(counted.get() + 1)))
            .unwrap();
        space.documents[0].controller.set_text("b");
        let document = Rc::clone(&space.documents[0]);
        document.save().unwrap();
        assert_eq!(told.get(), 2, "changed, then unchanged");
    }

    #[test]
    fn the_rows_are_kept_until_something_changes_them() {
        let scratch = Scratch::new("rows");
        scratch.file("a.rs", "");
        let mut space = workspace(&scratch);
        let first = space.rows();
        assert!(
            Rc::ptr_eq(&first, &space.rows()),
            "asking again is not reading again"
        );
        scratch.file("b.rs", "");
        assert_eq!(
            space.rows().len(),
            1,
            "a file made on disk is not seen until the tree is refreshed"
        );
        space.refresh();
        assert_eq!(space.rows().len(), 2);
    }

    #[test]
    fn the_folder_to_start_on_is_the_first_that_is_one() {
        let scratch = Scratch::new("choose");
        let folder = scratch.0.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let file = scratch.file("project/main.rs", "");
        let other = scratch.0.clone();
        let missing = PathBuf::from("/no/such/folder");
        // A folder named on the command line, or the folder a named file is in, wins.
        assert_eq!(
            choose_root(Some(folder.clone()), Some(missing.clone()), None, None),
            folder
        );
        assert_eq!(choose_root(Some(file), None, None, None), folder);
        // Then the variable; then where the app was started, unless that is the root of the disk.
        assert_eq!(
            choose_root(None, Some(folder.clone()), Some(other), None),
            folder
        );
        assert_eq!(choose_root(None, None, Some(folder.clone()), None), folder);
        assert_eq!(
            choose_root(None, None, Some(PathBuf::from("/")), Some(folder.clone())),
            folder,
            "an app started from the desktop starts at /, and goes to home"
        );
        // What is not a folder is passed over, and with nothing left it is the folder it is in.
        assert_eq!(
            choose_root(
                Some(missing.clone()),
                Some(missing.clone()),
                Some(missing),
                Some(folder.clone())
            ),
            folder
        );
        assert_eq!(choose_root(None, None, None, None), PathBuf::from("."));
    }

    #[test]
    fn the_settings_tab_is_opened_once_shown_at_the_end_and_closed_without_asking() {
        let scratch = Scratch::new("settings-tab");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = workspace(&scratch);
        assert!(!space.settings_open, "a workspace begins without the tab");
        space.open_settings();
        assert!(
            space.settings_open && space.settings_active(),
            "it is shown at once"
        );
        assert!(
            space.active_document().is_none(),
            "and no document is the one being edited"
        );
        space.open(&a, notify()).unwrap();
        assert!(!space.settings_active(), "opening a file shows the file");
        space.open_settings();
        space.open_settings();
        assert!(
            space.settings_active(),
            "asking again shows the tab that is open"
        );
        space.open(&b, notify()).unwrap();
        space.activate(Workspace::SETTINGS_TAB);
        assert!(space.settings_active(), "a click on the tab shows it");
        // Closing the tab shown goes to the tab before it, which is the last file.
        space.request_close(Workspace::SETTINGS_TAB);
        assert!(!space.settings_open);
        assert_eq!(
            space
                .active_document()
                .map(|document| document.path.clone()),
            Some(b)
        );
        assert_eq!(space.documents.len(), 2, "the files stay open");
    }

    #[test]
    fn closing_a_tab_that_is_not_shown_keeps_the_settings_tab_shown_and_the_tab_cannot_be_shown_when_closed()
     {
        let scratch = Scratch::new("settings-tab-closed");
        let a = scratch.file("a.rs", "a");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        let id = space.documents[0].id;
        space.activate(Workspace::SETTINGS_TAB);
        assert_eq!(space.active, Some(id), "there is no tab to show");
        space.open_settings();
        space.close(id);
        assert!(
            space.settings_active(),
            "closing a file that is not shown changes nothing about what is"
        );
        space.close(Workspace::SETTINGS_TAB);
        assert_eq!(space.active, None, "with nothing open nothing is shown");
        space.close(Workspace::SETTINGS_TAB);
        assert_eq!(space.active, None, "closing the tab again does nothing");
    }

    #[test]
    fn a_file_closed_while_the_settings_tab_is_open_shows_the_file_beside_it() {
        let scratch = Scratch::new("settings-tab-beside");
        let a = scratch.file("a.rs", "a");
        let b = scratch.file("b.rs", "b");
        let mut space = workspace(&scratch);
        space.open(&a, notify()).unwrap();
        space.open(&b, notify()).unwrap();
        space.open_settings();
        let (first, second) = (space.documents[0].id, space.documents[1].id);
        space.activate(second);
        space.close(second);
        assert_eq!(space.active, Some(first), "the file before the one closed");
        space.activate(Workspace::SETTINGS_TAB);
        space.close(first);
        assert!(
            space.settings_active(),
            "the tab being shown is still shown"
        );
    }

    #[test]
    fn explicit_root_canonicalizes_equivalent_directory_paths() {
        let scratch = Scratch::new("explicit-norm");
        let canonical = std::fs::canonicalize(&scratch.0).expect("canonicalizes");
        assert_eq!(
            explicit_root(Some(scratch.0.join(".")), None),
            Some(canonical)
        );
    }

    #[test]
    fn restore_expanded_accepts_non_canonical_folder_paths() {
        let scratch = Scratch::new("restore-norm");
        scratch.file("src/main.rs", "fn main() {}\n");
        let canonical_root = std::fs::canonicalize(&scratch.0).expect("canonicalizes");
        let mut space = Workspace::new(canonical_root.clone());
        space.restore_expanded([scratch.0.join(".").join("src")]);
        assert_eq!(space.expanded_folders(), vec![canonical_root.join("src")]);
    }

    #[test]
    fn a_ticked_feature_that_a_manifest_no_longer_declares_is_not_asked_for_again() {
        let scratch = Scratch::new("features-dropped");
        scratch.file(
            "Cargo.toml",
            "[package]\nname = \"a\"\n[features]\nx = []\ny = []\n",
        );
        let lib = scratch.file("src/lib.rs", "");
        let mut space = workspace(&scratch);
        let index = space.feature_index();
        assert!(
            index
                .of_file(&space.root, &lib)
                .expect("a package")
                .declares("y")
        );
        space
            .lsp()
            .set_features(["a/x".to_owned(), "a/y".to_owned()].into());
        scratch.file(
            "Cargo.toml",
            "[package]\nname = \"a\"\n[features]\nx = []\n",
        );
        space.mark_manifest_dirty();
        assert!(
            !index
                .of_file(&space.root, &lib)
                .expect("a package")
                .declares("y"),
            "read again"
        );
        space.retain_declared_features();
        assert_eq!(space.lsp().features(), ["a/x".to_owned()].into());
        // Another folder has none of this one's.
        let other = Scratch::new("features-other");
        space.set_root(other.0.clone());
        assert!(space.lsp().features().is_empty());
    }
}
