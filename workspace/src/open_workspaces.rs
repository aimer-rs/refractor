//! The workspaces that are open in the window: a map from a folder to the store of its workspace.
//!
//! Each folder has a store of its own, and a store is never given to another folder. What runs for a workspace (a
//! command in a terminal, a language server's answer, a file watcher) holds the handle of that store, so it can only
//! change the workspace it was asked from, whichever one is shown when it is done. The interface is given the store of
//! the one that is shown.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::{ProviderHandle, ProviderStore};
use refractor_base::settings::Settings;

use crate::session::Session;
use crate::workspace::{Workspace, open_workspace};

/// What [`OpenWorkspaces::terminate_shown`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminated {
    /// Something would be lost: it was said so, and nothing was done. Asking again does it.
    Asked,
    /// It was ended, and another workspace is shown.
    Switched,
    /// It was the only one: its processes were ended, and the editor is to be closed.
    Quit,
    /// No workspace is shown.
    Nothing,
}

/// One open folder.
#[derive(Clone)]
struct Open {
    /// Told apart from every other store this window has had; `0` is the welcome screen's.
    id: u64,
    store: ProviderStore<Workspace>,
}

/// What would be lost by terminating a workspace, as it was when that was said.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    root: PathBuf,
    /// The documents with changes that are not saved.
    unsaved: Vec<u64>,
    /// How many terminals have a command running.
    running: usize,
}

/// The open workspaces, and which of them is shown.
#[derive(Clone)]
pub struct OpenWorkspaces {
    open: BTreeMap<PathBuf, Open>,
    /// The folders of `open`, the one shown last first.
    recent: Vec<PathBuf>,
    /// Whether the first of `recent` is shown; if not, the welcome screen is.
    showing: bool,
    /// The workspace of the welcome screen, which has no folder.
    welcome: Open,
    /// The workspaces that were terminated, emptied. They are kept so that what still holds a handle of one finds
    /// nothing to do, and not a store that is gone.
    retired: Vec<ProviderStore<Workspace>>,
    /// Set when [`Self::terminate_shown`] has said what would be lost, until the workspace is left.
    asked: Option<Asked>,
    next_id: u64,
}

impl OpenWorkspaces {
    /// The workspaces of a window that starts with `initial`: shown if it has a folder, and the workspace of the welcome
    /// screen if it has none.
    pub fn new(initial: Workspace) -> Self {
        let mut open = Self {
            open: BTreeMap::new(),
            recent: Vec::new(),
            showing: false,
            welcome: Open {
                id: 0,
                store: ProviderStore::new(Workspace::empty()),
            },
            retired: Vec::new(),
            asked: None,
            next_id: 1,
        };
        if initial.has_workspace {
            let root = initial.root.clone();
            open.insert(root, ProviderStore::new(initial));
        } else {
            open.welcome.store = ProviderStore::new(initial);
        }
        open
    }

    /// The folder of the workspace that is shown, or `None` on the welcome screen.
    pub fn shown_root(&self) -> Option<&Path> {
        self.showing
            .then(|| self.recent.first().map(PathBuf::as_path))
            .flatten()
    }

    fn shown_entry(&self) -> &Open {
        self.shown_root()
            .and_then(|root| self.open.get(root))
            .unwrap_or(&self.welcome)
    }

    /// A number that is another for each store that can be shown.
    pub fn shown_id(&self) -> u64 {
        self.shown_entry().id
    }

    /// The store of what is shown: a workspace, or the welcome screen's.
    pub fn shown_store(&self) -> ProviderStore<Workspace> {
        self.shown_entry().store.clone()
    }

    /// The handle of what is shown.
    pub fn shown(&self) -> ProviderHandle<Workspace> {
        self.shown_entry().store.handle()
    }

    /// The folders that are open and not shown, the one shown last first.
    pub fn others(&self) -> Vec<PathBuf> {
        self.recent
            .iter()
            .skip(usize::from(self.showing))
            .cloned()
            .collect()
    }

    /// How many workspaces are open and not shown.
    pub fn other_count(&self) -> usize {
        self.recent.len() - usize::from(self.showing)
    }

    /// Whether the folder `root` is open. The path is as it is kept, which is without links.
    pub fn is_open(&self, root: &Path) -> bool {
        self.open.contains_key(root)
    }

    /// Shows the workspace of `root`, which is open.
    fn show(&mut self, root: &Path) {
        let Some(at) = self.recent.iter().position(|open| open == root) else {
            return;
        };
        let root = self.recent.remove(at);
        self.recent.insert(0, root);
        self.showing = true;
        self.asked = None;
    }

    fn insert(&mut self, root: PathBuf, store: ProviderStore<Workspace>) {
        let id = self.next_id;
        self.next_id += 1;
        self.open.insert(root.clone(), Open { id, store });
        self.recent.insert(0, root.clone());
        self.show(&root);
    }

    /// Takes the workspace of `root` out of the open ones. The one that was shown last is shown if it was the one.
    fn retire(&mut self, root: &Path) {
        let shown = self.shown_root() == Some(root);
        if let Some(open) = self.open.remove(root) {
            self.retired.push(open.store);
        }
        self.recent.retain(|open| open != root);
        if shown {
            self.showing = !self.recent.is_empty();
        }
        self.asked = None;
    }

    /// Opens the folder `root` in the window and shows it, or shows it if it is open already. Returns the handle of its
    /// workspace, or `None` if `root` is not a folder. `settings` says how its language servers are run.
    pub fn open(
        registry: &ProviderHandle<Self>,
        settings: &Settings,
        root: PathBuf,
    ) -> Option<ProviderHandle<Workspace>> {
        if !root.is_dir() {
            return None;
        }
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        if Self::switch_to(registry, &root) {
            return Some(registry.read().shown());
        }
        let store = ProviderStore::new(Workspace::empty());
        let handle = store.handle();
        handle.update(|space| space.reconfigure_lsp(settings, Rc::new(|| {})));
        open_workspace(&handle, root.clone());
        Self::adopt(registry, root, store);
        Some(handle)
    }

    /// Takes `store`, the workspace of the folder `root` which is not open yet, and shows it. [`Self::open`] is how a
    /// folder is opened; this is for a workspace that was made already.
    pub fn adopt(
        registry: &ProviderHandle<Self>,
        root: PathBuf,
        store: ProviderStore<Workspace>,
    ) {
        Self::leave_shown(registry);
        registry.update(|open| open.insert(root, store));
    }

    /// Opens `root` in the place of what is shown, for the folder that the app was started with arriving after the
    /// window chose one. What was shown stays open if it has something that is not saved.
    pub fn replace_shown(registry: &ProviderHandle<Self>, settings: &Settings, root: PathBuf) {
        let before = registry.read().shown_root().map(Path::to_path_buf);
        if Self::open(registry, settings, root).is_none() {
            return;
        }
        let Some(before) = before else {
            return;
        };
        let handle = {
            let open = registry.read();
            if open.shown_root() == Some(before.as_path()) {
                return;
            }
            let Some(entry) = open.open.get(&before) else {
                return;
            };
            entry.store.handle()
        };
        let lost = Self::would_be_lost(&before, &handle);
        if lost.unsaved.is_empty() && lost.running == 0 {
            registry.update(|open| open.retire(&before));
            Self::end(handle);
        }
    }

    /// Shows the open workspace of `root`, and returns whether there is one.
    pub fn switch_to(registry: &ProviderHandle<Self>, root: &Path) -> bool {
        {
            let open = registry.read();
            if !open.is_open(root) {
                return false;
            }
            if open.shown_root() == Some(root) {
                return true;
            }
        }
        Self::leave_shown(registry);
        registry.update(|open| open.show(root));
        true
    }

    /// Takes the shown workspace off the screen for the welcome screen. It stays open, with what runs for it.
    pub fn close_shown(registry: &ProviderHandle<Self>) {
        if registry.read().shown_root().is_none() {
            return;
        }
        Self::leave_shown(registry);
        registry.update(|open| {
            open.showing = false;
            open.asked = None;
        });
    }

    /// Ends the shown workspace: its shells and language servers, and what it had open. When it has something that would
    /// be lost, that is said the first time and nothing is done.
    pub fn terminate_shown(registry: &ProviderHandle<Self>) -> Terminated {
        let (root, handle, only) = {
            let open = registry.read();
            let Some(root) = open.shown_root() else {
                return Terminated::Nothing;
            };
            (root.to_path_buf(), open.shown(), open.recent.len() == 1)
        };
        let lost = Self::would_be_lost(&root, &handle);
        if (!lost.unsaved.is_empty() || lost.running > 0)
            && registry.read().asked.as_ref() != Some(&lost)
        {
            let warning = Self::warning(&handle.read().name(), lost.unsaved.len(), lost.running);
            registry.update(|open| open.asked = Some(lost));
            handle.update(|space| space.notify_warning(warning));
            return Terminated::Asked;
        }
        Session::flush(&handle);
        if only {
            handle.read().stop_processes();
            return Terminated::Quit;
        }
        registry.update(|open| open.retire(&root));
        Self::end(handle);
        Terminated::Switched
    }

    fn would_be_lost(root: &Path, handle: &ProviderHandle<Workspace>) -> Asked {
        let space = handle.read();
        Asked {
            root: root.to_path_buf(),
            unsaved: space
                .documents
                .iter()
                .filter(|document| document.is_dirty())
                .map(|document| document.id)
                .collect(),
            running: space
                .terminals()
                .iter()
                .filter(|tab| tab.session.has_running_foreground_process())
                .count(),
        }
    }

    pub(crate) fn warning(name: &str, unsaved: usize, running: usize) -> String {
        let count = |count: usize, one: &str, many: &str| match count {
            0 => None,
            1 => Some(format!("1 {one}")),
            _ => Some(format!("{count} {many}")),
        };
        let lost: Vec<String> = [
            count(unsaved, "unsaved file", "unsaved files"),
            count(running, "running command", "running commands"),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Short, for a toast shows two lines: the project's name, what would be lost, and what to do.
        format!("{name} has {}. Terminate again to discard.", lost.join(", "))
    }

    /// Stops what runs for a workspace that was retired, and empties it.
    fn end(handle: ProviderHandle<Workspace>) {
        // Not inside the update: what waited on a language server is told, and it may update the workspace.
        handle.read().stop_processes();
        let mut ended = None;
        handle.update(|space| ended = Some(std::mem::replace(space, Workspace::empty())));
        // And what it held is let go here, for the same reason.
        drop(ended);
    }

    /// What is done to the shown workspace before another is shown.
    fn leave_shown(registry: &ProviderHandle<Self>) {
        let handle = {
            let open = registry.read();
            if open.shown_root().is_none() {
                return;
            }
            open.shown()
        };
        let (auto_save, documents) = {
            let space = handle.read();
            (space.auto_save(), space.documents.clone())
        };
        // The file that was shown is not being edited any more, which the settings may say it is saved for.
        auto_save.switched(None, documents);
        Session::flush(&handle);
    }
}
