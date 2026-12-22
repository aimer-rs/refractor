//! The language server as the interface uses it: told of the files that are open and asked what is
//! known of them. It does the little that the interface has to do for the server: run it off the
//! update that opened a file, listen for what it says, and tell it of the edits a moment after the last
//! one and not on each.
//!
//! It works on the thread of the interface, through the framework's runtime, and does nothing where
//! there is none.

use aimer::time::Duration;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use aimer::Venus;
use aimer::input::{ControllerListener, TextEditingController};
use aimer::venus::{Lifecycle, LifecycleSubscription, on_lifecycle};
use refractor_base::settings::Settings;

use super::config::ServerConfig;
use super::core::{Core, Link, Starter, Summary};
use super::items::{Answer, Hover, ResolvedItem};
use super::locate;
use super::position::{self, Position};
use super::problems::{FileProblems, Problem, sort_file_problems};
use super::process::{Event, Mailbox, Server};
use super::protocol::{Place, WatchEventKind};
use super::session::{FlycheckEvent, Status};

/// How long after an edit the server is told of it, if there is not another by then.
const FLUSH_AFTER: Duration = Duration::from_millis(40);

/// The longest the app waits for the server to shut down when it quits.
const QUIT_WAIT: Duration = Duration::from_millis(300);

/// Encodes `(server_idx, local_id)` into a single request token.
/// For slot 0, the token equals `local_id` directly.
fn encode_token(server_idx: usize, local_id: i64) -> i64 {
    ((server_idx as i64) << 32) | (local_id & 0xFFFF_FFFF)
}

/// Decodes a request token into `(server_idx, local_id)`.
fn decode_token(token: i64) -> (usize, i64) {
    let server_idx = ((token as u64) >> 32) as usize;
    let local_id = (token as u64 & 0xFFFF_FFFF) as i64;
    (server_idx, local_id)
}

/// One configured language server and its in-flight request callbacks.
struct ServerSlot {
    core: Core,
    /// Whether a flush of edits for this server is waiting for its moment.
    flush_waiting: bool,
    /// The request for completion that is waiting for its answer (one at a time).
    waiting: Option<(i64, Box<dyn FnOnce(Option<Answer>)>)>,
    /// The request for a definition that is waiting for its answer (one at a time).
    defining: Option<(i64, Box<dyn FnOnce(Option<Vec<Place>>)>)>,
    /// The request for hover info that is waiting for its answer (one at a time).
    hovering: Option<(i64, Box<dyn FnOnce(Option<Hover>)>)>,
    /// The request for completion resolve that is waiting for its answer (one at a time).
    resolving: Option<(i64, Box<dyn FnOnce(Option<ResolvedItem>)>)>,
    /// Generic requests made by method name, keyed by this server's local JSON-RPC request id.
    asking: HashMap<i64, Box<dyn FnOnce(Option<serde_json::Value>)>>,
}

impl ServerSlot {
    fn new(core: Core) -> Self {
        Self {
            core,
            flush_waiting: false,
            waiting: None,
            defining: None,
            hovering: None,
            resolving: None,
            asking: HashMap::new(),
        }
    }
}

/// Builds `(ServerConfig, Starter)` pairs from built-in defaults merged with `settings`.
/// User-configured servers and `rust-analyzer` are always included; other built-in defaults are
/// included only when their executable is installed on the machine.
fn build_configured_servers(
    settings: &Settings,
    rust_override: Option<&str>,
) -> Vec<(ServerConfig, Starter)> {
    let path_env = std::env::var_os("PATH");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut servers = Vec::new();
    for mut config in ServerConfig::from_settings(settings) {
        let is_user_configured = settings
            .lsp_servers()
            .iter()
            .any(|user| user.name.eq_ignore_ascii_case(&config.id));
        if config.rust_analyzer {
            if let Some(program) = rust_override {
                config.program = program.to_owned();
            }
        } else if !is_user_configured
            && locate::find(&config.program, path_env.clone(), home.as_deref()).is_none()
        {
            continue;
        }
        let program = config.program.clone();
        let args = config.args.clone();
        let starter: Starter = Box::new(move |root| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let resolved = locate::resolve(&program, std::env::var_os("PATH"), home.as_deref());
            Server::spawn(&resolved.to_string_lossy(), &args, root)
                .map(|server| Box::new(server) as Box<dyn Link>)
        });
        servers.push((config, starter));
    }
    servers
}

/// The language servers of a workspace. Cloning it shares it.
#[derive(Clone)]
pub struct Lsp {
    shared: Rc<Shared>,
}

struct Shared {
    root: RefCell<PathBuf>,
    servers: RefCell<Vec<ServerSlot>>,
    /// Maps each open file path to the index in `servers` that owns it.
    open_server: RefCell<HashMap<PathBuf, usize>>,
    /// Maps negative fan-out request tokens (e.g. multi-server `workspace/symbol`) to their child tokens.
    fanouts: RefCell<HashMap<i64, Vec<i64>>>,
    next_fanout: Cell<i64>,
    /// Keeps each open file's changes coming, for as long as it is open.
    listeners: RefCell<HashMap<PathBuf, ControllerListener>>,
    /// What to call when what shows a server changed, which is not from inside an update of the workspace.
    notify: RefCell<Option<Rc<dyn Fn()>>>,
    /// What is called when what a server says may have changed, which say whether what they are for is still there.
    change_hooks: RefCell<Vec<Rc<dyn Fn() -> bool>>>,
    /// What is called when a server says that its tokens are not as they were, which say whether what they are for is still there.
    semantic_refresh: RefCell<Vec<Rc<dyn Fn() -> bool>>>,
    /// Optional callback invoked when `rust-analyzer` emits flycheck (`cargo check`) progress or completion.
    flycheck_hook: RefCell<Option<Rc<dyn Fn(&FlycheckEvent)>>>,
    /// Whether no server is to be run at all.
    off: bool,
    /// Keeps the servers told when the app quits, for as long as there is a server.
    quitting: RefCell<Option<LifecycleSubscription>>,
}

impl Lsp {
    /// The language servers of the folder `root`, using default built-in server configurations.
    pub fn new(root: PathBuf) -> Self {
        Self::with_settings(root, &Settings::default())
    }

    /// The language servers of the folder `root`, combining built-in defaults with user overrides
    /// from `settings`. `REFRACTOR_LSP=off` disables all servers; any other non-empty value
    /// overrides the `rust-analyzer` executable.
    pub fn with_settings(root: PathBuf, settings: &Settings) -> Self {
        let named = std::env::var("REFRACTOR_LSP").ok();
        let off = named.as_deref() == Some("off");
        let rust_override = named.filter(|program| !program.is_empty() && program != "off");
        let servers = build_configured_servers(settings, rust_override.as_deref());
        Self::with_servers(root, servers, off)
    }

    /// Replaces the active server configurations with those from `settings`, shutting down old
    /// servers and clearing pending requests. Callers should re-open any open documents afterward.
    pub fn reconfigure(&self, settings: &Settings) {
        let named = std::env::var("REFRACTOR_LSP").ok();
        let rust_override = named.filter(|program| !program.is_empty() && program != "off");
        let root = self.shared.root.borrow().clone();
        let new_slots: Vec<ServerSlot> =
            build_configured_servers(settings, rust_override.as_deref())
                .into_iter()
                .map(|(config, starter)| {
                    ServerSlot::new(Core::new_with_config(root.clone(), config, starter))
                })
                .collect();

        let mut waiting = Vec::new();
        let mut defining = Vec::new();
        let mut hovering = Vec::new();
        let mut resolving = Vec::new();
        let mut asking = Vec::new();
        {
            let mut old_servers = self.shared.servers.borrow_mut();
            for slot in old_servers.iter_mut() {
                slot.core.finish(Duration::ZERO);
                if let Some((_, done)) = slot.waiting.take() {
                    waiting.push(done);
                }
                if let Some((_, done)) = slot.defining.take() {
                    defining.push(done);
                }
                if let Some((_, done)) = slot.hovering.take() {
                    hovering.push(done);
                }
                if let Some((_, done)) = slot.resolving.take() {
                    resolving.push(done);
                }
                asking.extend(slot.asking.drain().map(|(_, done)| done));
            }
            *old_servers = new_slots;
        }
        self.shared.open_server.borrow_mut().clear();
        self.shared.listeners.borrow_mut().clear();
        self.shared.fanouts.borrow_mut().clear();
        for done in waiting {
            done(None);
        }
        for done in defining {
            done(None);
        }
        for done in hovering {
            done(None);
        }
        for done in resolving {
            done(None);
        }
        for done in asking {
            done(None);
        }
        // Do not invoke `shown_changed()` synchronously here: `reconfigure` is called from
        // `Workspace::reconfigure_lsp` while `ProviderHandle<Workspace>` is mutably borrowed,
        // and the workspace already calls `self.touch()` once reconfiguration completes.
        self.shared.fire_change_hooks();
        self.shared.fire_semantic_refresh();
    }

    /// A single language server (with the `rust-analyzer` profile) run by `starter`.
    pub fn with_starter(root: PathBuf, starter: Starter, off: bool) -> Self {
        Self::with_servers(root, vec![(ServerConfig::rust_analyzer(), starter)], off)
    }

    /// Language servers configured by `servers`, each with its own [`ServerConfig`] and [`Starter`].
    pub fn with_servers(root: PathBuf, servers: Vec<(ServerConfig, Starter)>, off: bool) -> Self {
        let slots = servers
            .into_iter()
            .map(|(config, starter)| {
                ServerSlot::new(Core::new_with_config(root.clone(), config, starter))
            })
            .collect();
        Self {
            shared: Rc::new(Shared {
                root: RefCell::new(root),
                servers: RefCell::new(slots),
                open_server: RefCell::new(HashMap::new()),
                fanouts: RefCell::new(HashMap::new()),
                next_fanout: Cell::new(-1),
                listeners: RefCell::new(HashMap::new()),
                notify: RefCell::new(None),
                change_hooks: RefCell::new(Vec::new()),
                semantic_refresh: RefCell::new(Vec::new()),
                flycheck_hook: RefCell::new(None),
                off,
                quitting: RefCell::new(None),
            }),
        }
    }

    /// Whether a configured language server handles the file at `path`.
    pub fn supports(&self, path: &Path) -> bool {
        !self.shared.off && self.shared.server_index(path).is_some()
    }

    /// Tells the matching server that the file `path` is open, with the text of `controller`.
    /// `notify` is called when what shows the server changes: it is not called from inside this.
    ///
    /// The server is run, and told of the file, a moment later, and not here: this is called inside an
    /// update of the workspace.
    pub fn open(&self, path: &Path, controller: &TextEditingController, notify: Rc<dyn Fn()>) {
        let Some(venus) = Venus::current() else {
            return;
        };
        if self.shared.off {
            return;
        }
        let Some(idx) = self.shared.server_index(path) else {
            return;
        };
        self.shared
            .notify
            .borrow_mut()
            .get_or_insert(notify);
        self.shared
            .open_server
            .borrow_mut()
            .insert(path.to_path_buf(), idx);
        self.shared.servers.borrow_mut()[idx]
            .core
            .track(path.to_path_buf(), controller.clone());
        Shared::watch_quit(&self.shared);

        // Only a change of the text is one: a move of the caret changes what the controller holds too.
        let last = RefCell::new(controller.value());
        let (weak, owned, watched) = (
            Rc::downgrade(&self.shared),
            path.to_path_buf(),
            controller.clone(),
        );
        let listener = controller.listen(move |_| {
            let now = watched.value();
            if now.same_text(&last.borrow()) {
                return;
            }
            *last.borrow_mut() = now;
            if let Some(shared) = weak.upgrade() {
                Shared::changed(&shared, idx, &owned);
            }
        });
        self.shared
            .listeners
            .borrow_mut()
            .insert(path.to_path_buf(), listener);

        let shared = Rc::clone(&self.shared);
        venus.spawn(async move { Shared::sync(&shared, idx) });
    }

    /// Runs the servers that are for the project itself, without a file open: `rust-analyzer` for a Cargo project, so that it is
    /// reading the project already when the first file is opened. It is run a moment later, and not here, like in [`Self::open`].
    /// Does nothing where there is no app running, or no server is to be run.
    pub fn start(&self) {
        if self.shared.off {
            return;
        }
        let Some(venus) = Venus::current() else {
            return;
        };
        for idx in 0..self.shared.servers.borrow().len() {
            let shared = Rc::clone(&self.shared);
            venus.spawn(async move { Shared::sync(&shared, idx) });
        }
    }

    /// Moves the project to the folder `root`, which is what every server is run on. Servers that
    /// were running on the old folder are let go, and new ones are run on the new folder for their
    /// open files. Where the folder is the same, nothing is done.
    pub fn set_root(&self, root: PathBuf) {
        *self.shared.root.borrow_mut() = root.clone();
        self.let_go(|core| core.set_root(root.clone()));
    }

    /// Stops every server and forgets the open files, so that none is run again: for a workspace that is closed.
    /// What waited on a server is given nothing.
    pub fn shutdown(&self) {
        self.shared.listeners.borrow_mut().clear();
        self.shared.open_server.borrow_mut().clear();
        self.shared.root.borrow_mut().clear();
        self.let_go(|core| {
            core.shut_down();
            true
        });
    }

    /// Lets every server go and runs new ones on the same folder, for the open files: for a server that is stuck or that
    /// has read something it will not read again. What waited on an old server is given nothing.
    pub fn restart(&self) {
        self.let_go(|core| {
            core.restart();
            true
        });
    }

    /// Lets go of the servers that `go` says were let go, gives nothing to what waited on them, and runs new ones for their
    /// open files.
    fn let_go(&self, mut go: impl FnMut(&mut Core) -> bool) {
        let mut waiting = Vec::new();
        let mut defining = Vec::new();
        let mut hovering = Vec::new();
        let mut resolving = Vec::new();
        let mut asking = Vec::new();
        let mut changed_slots = Vec::new();
        {
            let mut servers = self.shared.servers.borrow_mut();
            for (idx, slot) in servers.iter_mut().enumerate() {
                if !go(&mut slot.core) {
                    continue;
                }
                changed_slots.push(idx);
                if let Some((_, done)) = slot.waiting.take() {
                    waiting.push(done);
                }
                if let Some((_, done)) = slot.defining.take() {
                    defining.push(done);
                }
                if let Some((_, done)) = slot.hovering.take() {
                    hovering.push(done);
                }
                if let Some((_, done)) = slot.resolving.take() {
                    resolving.push(done);
                }
                asking.extend(slot.asking.drain().map(|(_, done)| done));
            }
        }
        if changed_slots.is_empty() {
            return;
        }
        // Called after releasing the borrow so callbacks may issue new requests.
        for done in waiting {
            done(None);
        }
        for done in defining {
            done(None);
        }
        for done in hovering {
            done(None);
        }
        for done in resolving {
            done(None);
        }
        for done in asking {
            done(None);
        }
        if let Some(venus) = Venus::current() {
            for idx in changed_slots {
                let shared = Rc::clone(&self.shared);
                venus.spawn(async move { Shared::sync(&shared, idx) });
            }
        }
    }

    /// Tells all running servers that files were created, modified, or deleted on disk
    /// (`workspace/didChangeWatchedFiles`).
    pub fn notify_watched_files(&self, events: Vec<(PathBuf, WatchEventKind)>) {
        if self.shared.off || events.is_empty() {
            return;
        }
        match Venus::current() {
            Some(venus) => {
                let shared = Rc::clone(&self.shared);
                venus.spawn(async move {
                    for slot in shared.servers.borrow_mut().iter_mut() {
                        slot.core.watched_files_changed(&events);
                    }
                });
            }
            None => {
                for slot in self.shared.servers.borrow_mut().iter_mut() {
                    slot.core.watched_files_changed(&events);
                }
            }
        }
    }

    /// Tells the matching server that the open file `path` was saved: pending edits are flushed
    /// first, then `didSave` is sent. Nothing is told of a file that is not open.
    pub fn saved(&self, path: &Path) {
        if !self
            .shared
            .listeners
            .borrow()
            .contains_key(path)
        {
            return;
        }
        if let Some(idx) = self
            .shared
            .open_server
            .borrow()
            .get(path)
            .copied()
        {
            self.shared.servers.borrow_mut()[idx]
                .core
                .saved(path);
        }
    }

    /// Tells the matching server that the file `path` is closed.
    pub fn close(&self, path: &Path) {
        if self
            .shared
            .listeners
            .borrow_mut()
            .remove(path)
            .is_none()
        {
            return;
        }
        if let Some(idx) = self
            .shared
            .open_server
            .borrow_mut()
            .remove(path)
        {
            self.shared.servers.borrow_mut()[idx]
                .core
                .untrack(path);
        }
    }

    /// Asks the server what could be put at the caret of the file `path`, and calls `done` with the items when it
    /// has said, or with none when it could not be asked or could not say.
    pub fn complete(&self, path: &Path, done: impl FnOnce(Option<Answer>) + 'static) {
        let Some(idx) = self.shared.server_index(path) else {
            done(None);
            return;
        };
        let id = {
            let mut servers = self.shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            if let Some((old, _)) = slot.waiting.take() {
                slot.core.cancel(old);
            }
            let id = slot.core.complete(path);
            if let Some(id) = id {
                slot.waiting = Some((id, Box::new(done)));
                return;
            }
            id
        };
        if id.is_none() {
            done(None);
        }
    }

    /// Asks the server where the name at the byte `at` of the file `path` is defined, and calls `done` with the places when it
    /// has said, or with none when it could not be asked or could not say.
    pub fn definition(
        &self,
        path: &Path,
        at: usize,
        done: impl FnOnce(Option<Vec<Place>>) + 'static,
    ) {
        let Some(idx) = self.shared.server_index(path) else {
            done(None);
            return;
        };
        let id = {
            let mut servers = self.shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            if let Some((old, _)) = slot.defining.take() {
                slot.core.cancel(old);
            }
            let id = slot.core.definition(path, at);
            if let Some(id) = id {
                slot.defining = Some((id, Box::new(done)));
                return;
            }
            id
        };
        if id.is_none() {
            done(None);
        }
    }

    /// Asks the server what the name at the byte `at` of the file `path` is, and what is written of it, and calls `done` with the
    /// words when it has said, or with none when it could not be asked, had nothing to say, or could not say.
    pub fn hover(&self, path: &Path, at: usize, done: impl FnOnce(Option<Hover>) + 'static) {
        let Some(idx) = self.shared.server_index(path) else {
            done(None);
            return;
        };
        let id = {
            let mut servers = self.shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            if let Some((old, _)) = slot.hovering.take() {
                slot.core.cancel(old);
            }
            let id = slot.core.hover(path, at);
            if let Some(id) = id {
                slot.hovering = Some((id, Box::new(done)));
                return;
            }
            id
        };
        if id.is_none() {
            done(None);
        }
    }

    /// Says that the answer to any pending hover request is not wanted: the pointer has gone from the name.
    pub fn cancel_hover(&self) {
        let mut servers = self.shared.servers.borrow_mut();
        for slot in servers.iter_mut() {
            if let Some((id, _)) = slot.hovering.take() {
                slot.core.cancel(id);
            }
        }
    }

    /// The byte of `text` that the position `at` is, counted using the encoding of the server for `path`.
    pub fn byte_of_for(
        &self,
        path: &Path,
        text: &aimer::input::input::TextSnapshot,
        at: Position,
    ) -> usize {
        if let Some(idx) = self.shared.server_index(path) {
            return self.shared.servers.borrow()[idx]
                .core
                .byte_of(text, at);
        }
        position::byte_of(text, at, position::Encoding::Utf16)
    }

    /// The byte of `text` that the position `line`, `character` of the server is, counted as the server counts.
    pub fn byte_of(&self, text: &aimer::input::input::TextSnapshot, at: Position) -> usize {
        let servers = self.shared.servers.borrow();
        if let Some(slot) = servers
            .iter()
            .find(|slot| slot.core.is_ready())
            .or_else(|| servers.first())
        {
            return slot.core.byte_of(text, at);
        }
        position::byte_of(text, at, position::Encoding::Utf16)
    }

    /// Asks the server for the rest of an item of the file `path`, as `item` says to ask for it, and calls `done` with
    /// the edits that putting the item in asks for, or with none when it could not be asked or could not say.
    pub fn resolve(
        &self,
        path: &Path,
        item: &serde_json::Value,
        done: impl FnOnce(Option<ResolvedItem>) + 'static,
    ) {
        let Some(idx) = self.shared.server_index(path) else {
            done(None);
            return;
        };
        let id = {
            let mut servers = self.shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            if let Some((old, _)) = slot.resolving.take() {
                slot.core.cancel(old);
            }
            let id = slot.core.resolve(path, item);
            if let Some(id) = id {
                slot.resolving = Some((id, Box::new(done)));
                return;
            }
            id
        };
        if id.is_none() {
            done(None);
        }
    }

    /// Makes the request `method` with `params` to the server handling `path`, and calls `done`
    /// with what the server said, or with `None` where it said an error or could not be asked.
    pub fn ask_for(
        &self,
        path: &Path,
        method: &str,
        params: serde_json::Value,
        done: impl FnOnce(Option<serde_json::Value>) + 'static,
    ) -> Option<i64> {
        let Some(idx) = self.shared.server_index(path) else {
            done(None);
            return None;
        };
        self.ask_slot(idx, method, params, done)
    }

    /// Makes the request `method` with `params` to the first ready server (or the first configured
    /// server), and calls `done` with what the server said, or with `None` where it said an error
    /// or could not be asked.
    pub fn ask(
        &self,
        method: &str,
        params: serde_json::Value,
        done: impl FnOnce(Option<serde_json::Value>) + 'static,
    ) -> Option<i64> {
        let idx = {
            let servers = self.shared.servers.borrow();
            servers
                .iter()
                .position(|slot| slot.core.is_ready())
                .or_else(|| (!servers.is_empty()).then_some(0))
        };
        let Some(idx) = idx else {
            done(None);
            return None;
        };
        self.ask_slot(idx, method, params, done)
    }

    pub(crate) fn ready_slots(&self) -> Vec<usize> {
        self.shared
            .servers
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.core.is_ready().then_some(idx))
            .collect()
    }

    pub(crate) fn ask_in_slot(
        &self,
        idx: usize,
        method: &str,
        params: serde_json::Value,
        done: impl FnOnce(Option<serde_json::Value>) + 'static,
    ) -> Option<i64> {
        self.ask_slot(idx, method, params, done)
    }

    pub(crate) fn register_fanout(&self, ids: Vec<i64>) -> i64 {
        let token = self.shared.next_fanout.get();
        self.shared.next_fanout.set(token - 1);
        self.shared
            .fanouts
            .borrow_mut()
            .insert(token, ids);
        token
    }

    pub(super) fn reported_diagnostics(&self, path: &Path) -> Vec<super::protocol::Reported> {
        let Some(idx) = self.shared.server_index(path) else {
            return Vec::new();
        };
        self.shared.servers.borrow()[idx]
            .core
            .reported_diagnostics(path)
    }

    fn ask_slot(
        &self,
        idx: usize,
        method: &str,
        params: serde_json::Value,
        done: impl FnOnce(Option<serde_json::Value>) + 'static,
    ) -> Option<i64> {
        let local_id = {
            let mut servers = self.shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            let id = slot.core.ask(method, params);
            if let Some(id) = id {
                slot.asking.insert(id, Box::new(done));
                return Some(encode_token(idx, id));
            }
            id
        };
        if local_id.is_none() {
            done(None);
        }
        None
    }

    /// Where the byte `byte` of `text` is, counted as the server for `path` counts.
    pub(crate) fn position_of_for(
        &self,
        path: &Path,
        text: &aimer::input::input::TextSnapshot,
        byte: usize,
    ) -> Position {
        if let Some(idx) = self.shared.server_index(path) {
            return self.shared.servers.borrow()[idx]
                .core
                .position_of(text, byte);
        }
        position::position_of(text, byte, position::Encoding::Utf16)
    }

    /// What the server for `path` calls the kinds and the modifiers of its tokens, if it has them.
    pub(crate) fn legend_for(&self, path: &Path) -> Option<std::rc::Rc<super::protocol::Legend>> {
        let idx = self.shared.server_index(path)?;
        self.shared.servers.borrow()[idx].core.legend()
    }

    pub(super) fn core_diagnostics(
        &self,
        path: &Path,
    ) -> Option<(
        Vec<super::session::Diagnostic>,
        aimer::input::input::TextSnapshot,
    )> {
        let idx = self.shared.server_index(path)?;
        self.shared.servers.borrow()[idx]
            .core
            .current_diagnostics(path)
    }

    pub(super) fn add_change_hook(&self, hook: Rc<dyn Fn() -> bool>) {
        self.shared.change_hooks.borrow_mut().push(hook);
    }

    pub(super) fn add_semantic_refresh(&self, hook: Rc<dyn Fn() -> bool>) {
        self.shared
            .semantic_refresh
            .borrow_mut()
            .push(hook);
    }

    /// Whether the server for `path` is ready and has hints to give.
    pub(crate) fn can_hint_for(&self, path: &Path) -> bool {
        self.shared
            .server_index(path)
            .is_some_and(|idx| {
                self.shared.servers.borrow()[idx]
                    .core
                    .can_hint()
            })
    }

    /// Whether the server for `path` is ready and provides signature help.
    pub(crate) fn can_signature_help_for(&self, path: &Path) -> bool {
        self.shared
            .server_index(path)
            .is_some_and(|idx| {
                self.shared.servers.borrow()[idx]
                    .core
                    .can_signature_help()
            })
    }

    /// The position encoding negotiated with the server for `path`.
    pub(crate) fn encoding_for(&self, path: &Path) -> position::Encoding {
        self.shared
            .server_index(path)
            .map_or(position::Encoding::Utf16, |idx| {
                self.shared.servers.borrow()[idx]
                    .core
                    .encoding()
            })
    }

    /// Says that the answer to the request `id` made by [`ask`](Self::ask) or [`ask_for`](Self::ask_for)
    /// is not wanted: `done` is not called, and the server is told, which lets it stop working it out.
    pub fn cancel(&self, id: i64) {
        if id < 0 {
            if let Some(children) = self.shared.fanouts.borrow_mut().remove(&id) {
                for child in children {
                    self.cancel(child);
                }
            }
            return;
        }
        let (idx, local_id) = decode_token(id);
        let mut servers = self.shared.servers.borrow_mut();
        if let Some(slot) = servers.get_mut(idx)
            && slot.asking.remove(&local_id).is_some()
        {
            slot.core.cancel(local_id);
        }
    }

    /// The text of the file `path` as the app has it, if it is open.
    pub fn snapshot(&self, path: &Path) -> Option<aimer::input::input::TextSnapshot> {
        let idx = self.shared.server_index(path)?;
        self.shared.servers.borrow()[idx]
            .core
            .snapshot(path)
    }

    /// The problems the server has found in the file `path`, worst first.
    pub fn problems(&self, path: &Path) -> Vec<Problem> {
        let Some(idx) = self.shared.server_index(path) else {
            return Vec::new();
        };
        self.shared.servers.borrow()[idx]
            .core
            .problems(path)
    }

    /// `(errors, warnings, weak)` for the open file `path` without allocating.
    pub fn problem_counts(&self, path: &Path) -> (usize, usize, usize) {
        let Some(idx) = self.shared.server_index(path) else {
            return (0, 0, 0);
        };
        self.shared.servers.borrow()[idx]
            .core
            .problem_counts(path)
    }

    /// All problems found across the workspace by every configured language server, grouped by file,
    /// worst first.
    pub fn project_problems(&self) -> Vec<FileProblems> {
        if self.shared.off {
            return Vec::new();
        }
        let servers = self.shared.servers.borrow();
        let mut by_path: HashMap<PathBuf, Vec<super::problems::ProjectProblem>> = HashMap::new();
        for slot in servers.iter() {
            for group in slot.core.project_problems() {
                by_path
                    .entry(group.path)
                    .or_default()
                    .extend(group.problems);
            }
        }
        let mut files: Vec<FileProblems> = by_path
            .into_iter()
            .map(|(path, mut problems)| {
                problems.sort_by(|a, b| {
                    (a.weight, a.line, a.column, &a.message)
                        .cmp(&(b.weight, b.line, b.column, &b.message))
                });
                FileProblems { path, problems }
            })
            .collect();
        sort_file_problems(&mut files);
        files
    }

    /// `(errors, warnings, weak)` across all workspace files across all language servers.
    pub fn project_problem_counts(&self) -> (usize, usize, usize) {
        if self.shared.off {
            return (0, 0, 0);
        }
        self.shared
            .servers
            .borrow()
            .iter()
            .fold((0, 0, 0), |(e, w, weak), slot| {
                let (se, sw, sweak) = slot.core.project_problem_counts();
                (e + se, w + sw, weak + sweak)
            })
    }

    /// Workspace-wide summary across running language servers, preferring any server that is still
    /// starting, working, or failed over an idle ready server.
    pub fn workspace_summary(&self) -> Option<Summary> {
        if self.shared.off {
            return None;
        }
        let servers = self.shared.servers.borrow();
        let mut chosen: Option<Summary> = None;
        for slot in servers.iter() {
            let Some(summary) = slot.core.workspace_summary() else {
                continue;
            };
            let priority = |s: &Summary| match (&s.status, &s.progress) {
                (Some(Status::Starting), _) => 3,
                (Some(Status::Ready), Some(_)) => 2,
                (Some(Status::Failed(_)), _) => 1,
                _ => 0,
            };
            let replace = match &chosen {
                None => true,
                Some(current) => priority(&summary) > priority(current),
            };
            if replace {
                chosen = Some(summary);
            }
        }
        chosen
    }

    /// What there is to say of the server and of the file `path`.
    pub fn summary(&self, path: &Path) -> Summary {
        let Some(idx) = self.shared.server_index(path) else {
            return Summary {
                server: String::new(),
                status: None,
                progress: None,
                progress_percentage: None,
                fill_pending: false,
                errors: 0,
                warnings: 0,
            };
        };
        self.shared.servers.borrow()[idx]
            .core
            .summary(path)
    }

    /// The cargo target triple overridden for this workspace, or `None` for the host default.
    pub fn target(&self) -> Option<String> {
        self.shared
            .servers
            .borrow()
            .iter()
            .find(|slot| slot.core.is_rust_analyzer())
            .and_then(|slot| slot.core.target())
    }

    /// Sets the cargo target triple for `rust-analyzer` so conditional `#[cfg(...)]` code
    /// is re-evaluated for that target across the workspace.
    pub fn set_target(&self, target: Option<String>) {
        let changed = {
            let mut servers = self.shared.servers.borrow_mut();
            let mut any = false;
            for slot in servers.iter_mut() {
                if slot.core.set_target(target.clone()) {
                    any = true;
                }
            }
            any
        };
        if changed {
            self.shared.shown_changed();
            self.shared.fire_change_hooks();
            self.shared.fire_semantic_refresh();
        }
    }

    /// The cargo features turned on beside the default ones, each as `package/feature`.
    pub fn features(&self) -> BTreeSet<String> {
        self.shared
            .servers
            .borrow()
            .iter()
            .find(|slot| slot.core.is_rust_analyzer())
            .map(|slot| slot.core.features().clone())
            .unwrap_or_default()
    }

    /// Sets the cargo features `rust-analyzer` checks the code with beside the default ones, each
    /// as `package/feature`. A name no package of the folder declares makes its check fail.
    pub fn set_features(&self, features: BTreeSet<String>) {
        let changed = {
            let mut servers = self.shared.servers.borrow_mut();
            let mut any = false;
            for slot in servers.iter_mut() {
                if slot.core.set_features(features.clone()) {
                    any = true;
                }
            }
            any
        };
        if changed {
            self.shared.shown_changed();
            self.shared.fire_change_hooks();
            self.shared.fire_semantic_refresh();
        }
    }

    /// Asks `rust-analyzer` to reload the Cargo workspace (for example after `Cargo.toml`
    /// changes) so new dependencies and targets are picked up.
    pub fn reload_workspace(&self) {
        let changed = {
            let mut servers = self.shared.servers.borrow_mut();
            let mut any = false;
            for slot in servers.iter_mut() {
                if slot.core.reload_workspace() {
                    any = true;
                }
            }
            any
        };
        if changed {
            self.shared.shown_changed();
            self.shared.fire_change_hooks();
            self.shared.fire_semantic_refresh();
        }
    }

    /// Triggers `rust-analyzer`'s workspace-wide `cargo check` (flycheck).
    /// Returns `true` when the notification was sent to a ready `rust-analyzer` server.
    pub fn run_flycheck(&self) -> bool {
        let mut servers = self.shared.servers.borrow_mut();
        let mut any = false;
        for slot in servers.iter_mut() {
            if slot.core.run_flycheck() {
                any = true;
            }
        }
        any
    }

    /// Registers the callback invoked when `rust-analyzer` emits flycheck progress or completion events.
    pub fn set_flycheck_hook(&self, hook: Rc<dyn Fn(&FlycheckEvent)>) {
        *self.shared.flycheck_hook.borrow_mut() = Some(hook);
    }
}

impl Shared {
    fn server_index(&self, path: &Path) -> Option<usize> {
        if let Some(idx) = self.open_server.borrow().get(path).copied() {
            return Some(idx);
        }
        self.servers
            .borrow()
            .iter()
            .position(|slot| slot.core.matches_path(path))
    }

    /// Has the servers told when the app quits, for as long as there is a server. Once: it is the same subscription each time.
    fn watch_quit(this: &Rc<Self>) {
        this.quitting
            .borrow_mut()
            .get_or_insert_with(|| {
                let weak = Rc::downgrade(this);
                on_lifecycle(move |event| {
                    if event == Lifecycle::Exit
                        && let Some(shared) = weak.upgrade()
                    {
                        // Not while it is being used: a quit that finds the servers busy lets the processes end.
                        if let Ok(mut servers) = shared.servers.try_borrow_mut() {
                            for slot in servers.iter_mut() {
                                slot.core.finish(QUIT_WAIT);
                            }
                        }
                    }
                })
            });
    }

    /// Runs the server at `idx` if it is to be, tells it of the files it does not know, and listens to it.
    fn sync(this: &Rc<Self>, idx: usize) {
        let synced = this.servers.borrow_mut()[idx].core.sync();
        if synced.started.is_some() {
            // A server run for the project has no file to have asked for this: it still is to end with the app.
            Self::watch_quit(this);
        }
        if let (Some(mailbox), Some(venus)) = (synced.started, Venus::current()) {
            let shared = Rc::clone(this);
            venus.spawn(async move { Shared::listen(&shared, idx, mailbox).await });
        }
        if synced.changed {
            this.shown_changed();
        }
    }

    /// The text of `path` changed: it is told to the server at `idx` when there has been no other
    /// change for a moment.
    fn changed(this: &Rc<Self>, idx: usize, path: &Path) {
        let should_schedule = {
            let mut servers = this.servers.borrow_mut();
            let slot = &mut servers[idx];
            let first = slot.core.mark_dirty(path);
            if !first || slot.flush_waiting {
                false
            } else {
                slot.flush_waiting = true;
                true
            }
        };
        if !should_schedule {
            return;
        }
        let Some(venus) = Venus::current() else {
            this.servers.borrow_mut()[idx].flush_waiting = false;
            return;
        };
        let shared = Rc::clone(this);
        let waited = venus.sleep(FLUSH_AFTER);
        venus.spawn(async move {
            // A runtime that has no timers answers at once, and the flush is not put off.
            let _ = waited.await;
            let mut servers = shared.servers.borrow_mut();
            let slot = &mut servers[idx];
            slot.flush_waiting = false;
            slot.core.flush();
        });
    }

    /// Takes what the server at `idx` says as it says it, until it is gone.
    async fn listen(this: &Rc<Self>, idx: usize, mailbox: Arc<Mailbox<Event>>) {
        loop {
            std::future::poll_fn(|cx| mailbox.poll_ready(cx)).await;
            // A server that was let go for another folder: what it said is of no use, and nothing would ever take it from
            // its mailbox, so this would be woken for it again and again.
            if !this.servers.borrow()[idx]
                .core
                .listens_to(&mailbox)
            {
                return;
            }
            let (changed, answers, resolved, places, hovers, replies, refreshes, flycheck_events) = {
                let mut servers = this.servers.borrow_mut();
                let core = &mut servers[idx].core;
                (
                    core.receive(),
                    core.take_answers(),
                    core.take_resolved(),
                    core.take_places(),
                    core.take_hovers(),
                    core.take_replies(),
                    core.take_semantic_refreshes(),
                    core.take_flycheck_events(),
                )
            };
            for _ in 0..refreshes {
                // Not while anything is borrowed: what is called may ask for the tokens, and add what is called.
                this.fire_semantic_refresh();
            }
            for (id, reply) in replies {
                // Not while anything is borrowed: what is called may ask again.
                let done = this.servers.borrow_mut()[idx]
                    .asking
                    .remove(&id);
                if let Some(done) = done {
                    done(reply);
                }
            }
            for (id, said) in hovers {
                let done = {
                    let mut servers = this.servers.borrow_mut();
                    let hovering = &mut servers[idx].hovering;
                    if hovering
                        .as_ref()
                        .is_some_and(|(wanted, _)| *wanted == id)
                    {
                        hovering.take()
                    } else {
                        None
                    }
                };
                if let Some((_, done)) = done {
                    done(said);
                }
            }
            for (id, found) in places {
                let done = {
                    let mut servers = this.servers.borrow_mut();
                    let defining = &mut servers[idx].defining;
                    if defining
                        .as_ref()
                        .is_some_and(|(wanted, _)| *wanted == id)
                    {
                        defining.take()
                    } else {
                        None
                    }
                };
                if let Some((_, done)) = done {
                    done(found);
                }
            }
            for (id, edits) in resolved {
                let done = {
                    let mut servers = this.servers.borrow_mut();
                    let resolving = &mut servers[idx].resolving;
                    if resolving
                        .as_ref()
                        .is_some_and(|(wanted, _)| *wanted == id)
                    {
                        resolving.take()
                    } else {
                        None
                    }
                };
                if let Some((_, done)) = done {
                    done(edits);
                }
            }
            for (id, answer) in answers {
                // Not while anything is borrowed: what is called may ask again.
                let done = {
                    let mut servers = this.servers.borrow_mut();
                    let waiting = &mut servers[idx].waiting;
                    if waiting
                        .as_ref()
                        .is_some_and(|(wanted, _)| *wanted == id)
                    {
                        waiting.take()
                    } else {
                        None
                    }
                };
                if let Some((_, done)) = done {
                    done(answer);
                }
            }
            if changed {
                this.shown_changed();
                // Not while anything is borrowed: what is called may ask for what changed.
                this.fire_change_hooks();
            }
            if !flycheck_events.is_empty()
                && let Some(hook) = this.flycheck_hook.borrow().clone()
            {
                for event in &flycheck_events {
                    hook(event);
                }
            }
            let over = this.servers.borrow()[idx]
                .core
                .summary(Path::new(""))
                .status
                .is_some_and(|status| matches!(status, Status::Failed(_) | Status::Stopped));
            if over {
                return;
            }
        }
    }

    fn fire_change_hooks(&self) {
        let hooks: Vec<_> = self.change_hooks.borrow().clone();
        if !hooks.is_empty() {
            let alive: Vec<bool> = hooks.iter().map(|hook| hook()).collect();
            let mut kept = alive.iter();
            self.change_hooks
                .borrow_mut()
                .retain(|_| kept.next().copied().unwrap_or(true));
        }
    }

    fn fire_semantic_refresh(&self) {
        let hooks: Vec<_> = self.semantic_refresh.borrow().clone();
        if !hooks.is_empty() {
            let alive: Vec<bool> = hooks.iter().map(|hook| hook()).collect();
            let mut kept = alive.iter();
            self.semantic_refresh
                .borrow_mut()
                .retain(|_| kept.next().copied().unwrap_or(true));
        }
    }

    fn shown_changed(&self) {
        let notify = self.notify.borrow().clone();
        if let Some(notify) = notify {
            notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol;
    use crate::transport::Incoming;
    use serde_json::{Value, json};
    use std::cell::Cell;

    const FILE: &str = "/project/src/main.rs";

    use crate::fake::{Fake, installed, lsp_with, settle};

    #[test]
    fn reconfigure_does_not_call_notify_synchronously() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("fn main() {}\n"),
            Rc::new(move || counted.set(counted.get() + 1)),
        );
        settle(&venus);
        changes.set(0);

        lsp.reconfigure(&Settings::default());
        assert_eq!(
            changes.get(),
            0,
            "reconfigure runs inside a workspace update and must not invoke notify synchronously"
        );
    }

    #[test]
    fn it_does_nothing_where_there_is_no_runtime() {
        let _ = Venus::uninstall();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("x"),
            Rc::new(|| {}),
        );
        assert_eq!(lsp.summary(Path::new(FILE)).status, None);
        assert!(fake.methods().is_empty());
    }

    #[test]
    fn opening_a_file_runs_the_server_a_moment_later_and_not_inside_the_open() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("fn main() {}\n"),
            Rc::new(move || counted.set(counted.get() + 1)),
        );
        assert_eq!(
            lsp.summary(Path::new(FILE)).status,
            None,
            "nothing is run inside the open"
        );
        assert_eq!(
            changes.get(),
            0,
            "and nothing is told to the interface inside it"
        );

        settle(&venus);
        assert_eq!(lsp.summary(Path::new(FILE)).status, Some(Status::Starting));
        assert_eq!(
            fake.methods()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["initialize"]
        );
        assert_eq!(
            changes.get(),
            1,
            "the interface is told that the server is starting"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn what_the_server_says_is_taken_when_it_says_it_and_the_interface_is_told() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("let x = 1;\n"),
            Rc::new(move || counted.set(counted.get() + 1)),
        );
        settle(&venus);
        let _ = fake.methods();
        let id = 1;
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        assert_eq!(lsp.summary(Path::new(FILE)).status, Some(Status::Ready));
        assert_eq!(
            fake.methods()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["initialized", "textDocument/didOpen"]
        );

        fake.mailbox.push(Event::Message(Incoming::Notification {
            method: protocol::PUBLISH_DIAGNOSTICS.into(),
            params: json!({"uri": "file:///project/src/main.rs", "version": 1, "diagnostics": [{"range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 5}}, "severity": 1, "message": "bad"}]}),
        }));
        settle(&venus);
        assert_eq!(lsp.summary(Path::new(FILE)).errors, 1);
        assert!(
            changes.get() >= 3,
            "told when it started, was ready and had diagnostics: {}",
            changes.get()
        );
        let _ = Venus::uninstall();
    }

    /// A server that has said it is ready and completes, with `text` open in the file.
    fn completing(venus: &Rc<Venus>, fake: &Fake, text: &str) -> (Lsp, TextEditingController) {
        let lsp = lsp_with(fake);
        let controller = TextEditingController::with_text(text);
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(venus);
        let _ = fake.methods();
        fake.mailbox.push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "completionProvider": {}}})),
        }));
        settle(venus);
        let _ = fake.methods();
        (lsp, controller)
    }

    /// A server for each folder it is asked to run on, from `fakes` in turn, and the folders it was asked for.
    fn lsp_on_each_root(fakes: Vec<Fake>, first: &str) -> (Lsp, Rc<RefCell<Vec<PathBuf>>>) {
        let roots: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
        let (noted, fakes) = (
            Rc::clone(&roots),
            RefCell::new(std::collections::VecDeque::from(fakes)),
        );
        let starter: Starter = Box::new(move |root| {
            noted.borrow_mut().push(root.to_path_buf());
            let fake = fakes
                .borrow_mut()
                .pop_front()
                .expect("a fake for each start");
            Ok(Box::new(fake) as Box<dyn Link>)
        });
        (
            Lsp::with_starter(PathBuf::from(first), starter, false),
            roots,
        )
    }

    #[test]
    fn a_new_root_runs_the_server_on_it_and_what_waited_on_the_old_one_is_given_nothing() {
        let venus = installed();
        let (old, new) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![old.clone(), new.clone()], "/home");
        let controller = TextEditingController::with_text("let x = Ve");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        old.mailbox.push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "completionProvider": {}}})),
        }));
        settle(&venus);
        let _ = old.methods();
        controller.select_bytes(10, 10);
        let got: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
        let into = Rc::clone(&got);
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut()
                .push(answer.map(|a| a.items.len()))
        });
        assert_eq!(*roots.borrow(), [PathBuf::from("/home")]);

        lsp.set_root(PathBuf::from("/project"));
        settle(&venus);

        assert_eq!(
            *roots.borrow(),
            [PathBuf::from("/home"), PathBuf::from("/project")],
            "run again on the folder that was chosen"
        );
        assert_eq!(
            *got.borrow(),
            vec![None],
            "the old server's answer is not coming"
        );
        let told = new.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["initialize"]
        );
        assert_eq!(told[0].1["rootUri"], json!("file:///project"));

        // A word from the old server is not heard: its mailbox is not the one in use.
        old.mailbox
            .push(Event::Message(Incoming::Notification {
                method: "$/progress".into(),
                params: json!({}),
            }));
        settle(&venus);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_shutdown_lets_the_server_go_and_runs_no_other_for_the_files_that_were_open() {
        let venus = installed();
        let (old, new) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![old.clone(), new.clone()], "/project");
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("fn main() {}"),
            Rc::new(|| {}),
        );
        settle(&venus);
        let got: Rc<RefCell<Vec<bool>>> = Rc::default();
        let into = Rc::clone(&got);
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut().push(answer.is_some())
        });

        lsp.shutdown();
        settle(&venus);

        assert_eq!(roots.borrow().len(), 1, "no server is run again");
        assert_eq!(*got.borrow(), vec![false], "what waited is given nothing");
        assert!(new.methods().is_empty());
        assert_eq!(lsp.summary(Path::new(FILE)).status, None);
        let _ = Venus::uninstall();
    }

    #[test]
    fn the_same_root_is_not_a_reason_to_run_the_server_again() {
        let venus = installed();
        let (only, extra) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![only, extra], "/project");
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("x"),
            Rc::new(|| {}),
        );
        settle(&venus);
        lsp.set_root(PathBuf::from("/project"));
        settle(&venus);
        assert_eq!(roots.borrow().len(), 1);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_restart_runs_the_server_again_on_the_same_root_and_tells_it_of_the_open_files() {
        let venus = installed();
        let (old, new) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![old.clone(), new.clone()], "/project");
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("fn main() {}"),
            Rc::new(|| {}),
        );
        settle(&venus);
        let _ = old.methods();
        assert_eq!(roots.borrow().len(), 1);

        lsp.restart();
        settle(&venus);

        assert_eq!(
            *roots.borrow(),
            [PathBuf::from("/project"), PathBuf::from("/project")],
            "run again, on the same folder"
        );
        let told = new.methods();
        assert_eq!(told[0].0, "initialize");
        assert_eq!(told[0].1["rootUri"], json!("file:///project"));
        new.mailbox
            .push(Event::Message(Incoming::Response {
                id: 1,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        let told = new.methods();
        assert!(
            told.iter()
                .any(|(method, params)| method == "textDocument/didOpen"
                    && params["textDocument"]["text"] == json!("fn main() {}")),
            "the new server is told of the file that is open: {told:?}"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_restart_gives_nothing_to_what_waited_on_the_old_server_and_keeps_the_target() {
        let venus = installed();
        let (old, new) = (Fake::new(), Fake::new());
        let (lsp, _) = lsp_on_each_root(vec![old.clone(), new], "/project");
        let controller = TextEditingController::with_text("let x = Ve");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        old.mailbox.push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "completionProvider": {}}})),
        }));
        settle(&venus);
        lsp.set_target(Some("aarch64-apple-ios".into()));
        controller.select_bytes(10, 10);
        let got: Rc<RefCell<Vec<Option<usize>>>> = Rc::default();
        let into = Rc::clone(&got);
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut()
                .push(answer.map(|a| a.items.len()))
        });

        lsp.restart();
        settle(&venus);

        assert_eq!(
            *got.borrow(),
            vec![None],
            "the old server's answer is not coming"
        );
        assert_eq!(
            lsp.target().as_deref(),
            Some("aarch64-apple-ios"),
            "the target is the user's choice, not the server's"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_restart_with_no_file_open_runs_no_server() {
        let venus = installed();
        let (only, extra) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![only, extra], "/project");
        lsp.restart();
        settle(&venus);
        assert!(
            roots.borrow().is_empty(),
            "a server is run for a file, and there is none"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_cargo_project_runs_its_server_with_no_file_open_and_a_plain_folder_does_not() {
        use refractor_base::scratch::Scratch;
        let venus = installed();
        let project = Scratch::new("lsp-eager-project");
        std::fs::write(project.0.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("a manifest");
        let plain = Scratch::new("lsp-eager-plain");

        let (fake, spare) = (Fake::new(), Fake::new());
        let (lsp, roots) =
            lsp_on_each_root(vec![fake.clone(), spare], &project.0.to_string_lossy());
        lsp.start();
        settle(&venus);
        assert_eq!(
            *roots.borrow(),
            [project.0.clone()],
            "run on entering the folder, for no file"
        );
        assert_eq!(fake.methods()[0].0, "initialize");
        lsp.start();
        settle(&venus);
        assert_eq!(roots.borrow().len(), 1, "it is run once");

        let (fake, spare) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![fake, spare], &plain.0.to_string_lossy());
        lsp.start();
        settle(&venus);
        assert!(
            roots.borrow().is_empty(),
            "a folder that is no project has nothing to serve"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn entering_a_cargo_project_through_a_new_root_runs_the_server_and_an_empty_root_runs_none() {
        use refractor_base::scratch::Scratch;
        let venus = installed();
        let project = Scratch::new("lsp-eager-root");
        std::fs::write(project.0.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("a manifest");
        let (fake, spare) = (Fake::new(), Fake::new());
        let (lsp, roots) = lsp_on_each_root(vec![fake, spare], "");
        lsp.start();
        settle(&venus);
        assert!(
            roots.borrow().is_empty(),
            "no folder is open, and the working folder is not it"
        );
        lsp.set_root(project.0.clone());
        settle(&venus);
        assert_eq!(*roots.borrow(), [project.0.clone()]);
        let _ = Venus::uninstall();
    }

    fn items(labels: &[&str]) -> Value {
        json!({"isIncomplete": false, "items": labels.iter().map(|label| json!({"label": label})).collect::<Vec<_>>()})
    }

    #[test]
    fn the_answer_to_a_request_for_completion_is_given_to_what_asked_once() {
        let venus = installed();
        let fake = Fake::new();
        let (lsp, controller) = completing(&venus, &fake, "let x = Ve");
        controller.select_bytes(10, 10);
        let got: Rc<RefCell<Vec<Option<Vec<String>>>>> = Rc::default();
        let into = Rc::clone(&got);
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut().push(answer.map(|a| {
                a.items
                    .into_iter()
                    .map(|item| item.label)
                    .collect()
            }))
        });
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["textDocument/completion"]
        );
        assert_eq!(
            told[0].1["position"],
            json!({"line": 0, "character": 10}),
            "at the caret of the file"
        );
        assert!(
            got.borrow().is_empty(),
            "the answer is not there yet, and what asked is not called inside the ask"
        );
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 2,
                result: Ok(items(&["Vec", "VecDeque"])),
            }));
        settle(&venus);
        assert_eq!(
            *got.borrow(),
            vec![Some(vec!["Vec".to_owned(), "VecDeque".to_owned()])]
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_request_makes_the_one_before_it_unwanted_which_is_cancelled_and_not_answered() {
        let venus = installed();
        let fake = Fake::new();
        let (lsp, _) = completing(&venus, &fake, "ab");
        let got: Rc<RefCell<Vec<String>>> = Rc::default();
        let (first, second) = (Rc::clone(&got), Rc::clone(&got));
        lsp.complete(Path::new(FILE), move |_| {
            first.borrow_mut().push("first".into())
        });
        lsp.complete(Path::new(FILE), move |answer| {
            second
                .borrow_mut()
                .push(format!("second {}", answer.map_or(0, |a| a.items.len())))
        });
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            [
                "textDocument/completion",
                "$/cancelRequest",
                "textDocument/completion"
            ]
        );
        assert_eq!(told[1].1, json!({"id": 2}));
        // The server answers both, the one that was cancelled with what it had.
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 2,
                result: Ok(items(&["late"])),
            }));
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 3,
                result: Ok(items(&["a", "b"])),
            }));
        settle(&venus);
        assert_eq!(*got.borrow(), vec!["second 2".to_owned()]);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_saved_file_is_told_after_the_edits_that_were_made_before_it_and_one_that_is_not_open_is_not_told()
     {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let controller = TextEditingController::with_text("a\n");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 1,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        let _ = fake.methods();
        // The text was changed and not yet told, and the file is saved: the server is told of the text, and then of the save, so that
        // what it checks is what is on disk.
        controller.set_text("b\n");
        lsp.saved(Path::new(FILE));
        let told: Vec<String> = fake
            .methods()
            .into_iter()
            .map(|(method, _)| method)
            .collect();
        assert_eq!(told, ["textDocument/didChange", "textDocument/didSave"]);
        lsp.saved(Path::new("/project/not_open.rs"));
        assert!(fake.methods().is_empty());
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_hover_is_asked_for_and_given_once_a_newer_request_makes_the_older_unwanted_and_a_cancelled_one_is_not_given()
     {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let controller = TextEditingController::with_text("fn a() {}\nfn b() { a(); }\n");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        let _ = fake.methods();
        fake.mailbox.push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "hoverProvider": true}})),
        }));
        settle(&venus);
        let _ = fake.methods();
        let got: Rc<RefCell<Vec<String>>> = Rc::default();
        let (first, second) = (Rc::clone(&got), Rc::clone(&got));
        let at = controller.value().text().find("a();").unwrap() + 1;
        lsp.hover(Path::new(FILE), at, move |_| {
            first.borrow_mut().push("first".into())
        });
        lsp.hover(Path::new(FILE), at, move |said: Option<Hover>| {
            second.borrow_mut().push(format!(
                "second {:?}",
                said.map(|said| (said.markdown, said.range))
            ))
        });
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            [
                "textDocument/hover",
                "$/cancelRequest",
                "textDocument/hover"
            ]
        );
        assert_eq!(told[2].1["position"], json!({"line": 1, "character": 10}));
        let words = |text: &str| json!({"contents": {"kind": "markdown", "value": text}, "range": {"start": {"line": 1, "character": 9}, "end": {"line": 1, "character": 10}}});
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 2,
                result: Ok(words("old")),
            }));
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 3,
                result: Ok(words("`a`")),
            }));
        settle(&venus);
        assert_eq!(
            *got.borrow(),
            vec![format!(
                "second {:?}",
                Some(("`a`".to_owned(), Some(19..20)))
            )]
        );
        // Asked and then not wanted: nothing is called, and the server is told.
        let third = Rc::clone(&got);
        lsp.hover(Path::new(FILE), at, move |_| {
            third.borrow_mut().push("third".into())
        });
        lsp.cancel_hover();
        assert_eq!(
            fake.methods()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["textDocument/hover", "$/cancelRequest"]
        );
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 4,
                result: Ok(words("late")),
            }));
        settle(&venus);
        assert_eq!(got.borrow().len(), 1, "the cancelled one is not given");
        // Asked where it cannot be: at once, with none.
        let lone = lsp_with(&Fake::new());
        let said: Rc<RefCell<Vec<bool>>> = Rc::default();
        let into = Rc::clone(&said);
        lone.hover(Path::new(FILE), 0, move |hover| {
            into.borrow_mut().push(hover.is_none())
        });
        assert_eq!(*said.borrow(), vec![true]);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_definition_is_asked_for_and_given_once_and_a_newer_request_makes_the_older_unwanted() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let controller = TextEditingController::with_text("fn a() {}\nfn b() { a(); }\n");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        let _ = fake.methods();
        fake.mailbox.push(Event::Message(Incoming::Response {
            id: 1,
            result: Ok(json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8", "definitionProvider": true}})),
        }));
        settle(&venus);
        let _ = fake.methods();
        let got: Rc<RefCell<Vec<String>>> = Rc::default();
        let (first, second) = (Rc::clone(&got), Rc::clone(&got));
        let at = controller.value().text().find("a();").unwrap() + 1;
        lsp.definition(Path::new(FILE), at, move |_| {
            first.borrow_mut().push("first".into())
        });
        lsp.definition(Path::new(FILE), at, move |places| {
            second.borrow_mut().push(format!(
                "second {:?}",
                places.map(|places| places
                    .iter()
                    .map(|p| (p.at.line, p.at.character))
                    .collect::<Vec<_>>())
            ))
        });
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            [
                "textDocument/definition",
                "$/cancelRequest",
                "textDocument/definition"
            ]
        );
        assert_eq!(
            told[2].1["position"],
            json!({"line": 1, "character": 10}),
            "one into the name of the call, on its line"
        );
        let place = |line: u32| json!({"uri": "file:///project/src/main.rs", "range": {"start": {"line": line, "character": 3}, "end": {"line": line, "character": 4}}});
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 2,
                result: Ok(place(9)),
            }));
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 3,
                result: Ok(place(0)),
            }));
        settle(&venus);
        assert_eq!(*got.borrow(), vec!["second Some([(0, 3)])".to_owned()]);
        // Asked where it cannot be: at once, with none.
        let lone = lsp_with(&Fake::new());
        let said: Rc<RefCell<Vec<bool>>> = Rc::default();
        let into = Rc::clone(&said);
        lone.definition(Path::new(FILE), 0, move |places| {
            into.borrow_mut().push(places.is_none())
        });
        assert_eq!(*said.borrow(), vec![true]);
        // And a position of the server is a byte of a text.
        let text = aimer::input::input::TextSnapshot::from_text("\u{e9}x\n");
        assert_eq!(
            lsp.byte_of(
                &text,
                Position {
                    line: 0,
                    character: 2
                }
            ),
            2,
            "the accent is two bytes, and the server counts bytes"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn the_rest_of_an_item_is_asked_for_and_given_once_and_a_newer_request_makes_the_older_unwanted()
     {
        let venus = installed();
        let fake = Fake::new();
        let (lsp, _) = completing(&venus, &fake, "mod a;\nCirc");
        let got: Rc<RefCell<Vec<String>>> = Rc::default();
        let (first, second) = (Rc::clone(&got), Rc::clone(&got));
        let item = |label: &str| json!({"label": label, "data": {"imports": [1]}});
        lsp.resolve(Path::new(FILE), &item("Circle"), move |_| {
            first.borrow_mut().push("first".into())
        });
        lsp.resolve(Path::new(FILE), &item("Square"), move |edits| {
            second
                .borrow_mut()
                .push(format!("second {:?}", edits))
        });
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            [
                "completionItem/resolve",
                "$/cancelRequest",
                "completionItem/resolve"
            ]
        );
        assert_eq!(told[2].1["label"], "Square");
        let edit = |text: &str| json!({"label": "x", "additionalTextEdits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": text}]});
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 2,
                result: Ok(edit("late")),
            }));
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 3,
                result: Ok(edit("use a::Square;\n")),
            }));
        settle(&venus);
        assert_eq!(
            *got.borrow(),
            vec!["second Some(ResolvedItem { edits: [(0..0, \"use a::Square;\\n\")], documentation: None, detail: None })".to_owned()]
        );
        // Asked where it cannot be: at once, with none.
        let lone = lsp_with(&Fake::new());
        let said: Rc<RefCell<Vec<bool>>> = Rc::default();
        let into = Rc::clone(&said);
        lone.resolve(Path::new(FILE), &item("x"), move |edits| {
            into.borrow_mut().push(edits.is_none())
        });
        assert_eq!(*said.borrow(), vec![true]);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_request_that_cannot_be_made_is_answered_with_none_at_once() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let got: Rc<RefCell<Vec<bool>>> = Rc::default();
        let into = Rc::clone(&got);
        // Not even run yet: a file that is not open.
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut().push(answer.is_none())
        });
        assert_eq!(*got.borrow(), vec![true]);
        // The server is starting: it has not said it can.
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("x"),
            Rc::new(|| {}),
        );
        settle(&venus);
        let into = Rc::clone(&got);
        lsp.complete(Path::new(FILE), move |answer| {
            into.borrow_mut().push(answer.is_none())
        });
        assert_eq!(*got.borrow(), vec![true, true]);
        let _ = Venus::uninstall();
    }

    #[test]
    fn the_server_is_told_of_an_edit_before_it_is_asked_what_follows_it() {
        let venus = installed();
        let fake = Fake::new();
        let (lsp, controller) = completing(&venus, &fake, "let x = V");
        controller.replace_range(9..9, "ec");
        // The edit is a moment from being told: the request does not wait for the moment.
        lsp.complete(Path::new(FILE), |_| {});
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["textDocument/didChange", "textDocument/completion"]
        );
        assert_eq!(told[1].1["position"], json!({"line": 0, "character": 11}));
        settle(&venus);
        assert!(
            fake.methods().is_empty(),
            "and the edit is not told again at the moment"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn edits_are_told_to_the_server_once_after_the_last_of_them() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let controller = TextEditingController::with_text("one\ntwo\n");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 1,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        let _ = fake.methods();

        // Three edits and some moves of the caret, one after another.
        controller.set_text("ONE\ntwo\n");
        controller.select(1, 1);
        controller.set_text("ONE\nTWO\n");
        controller.select(2, 2);
        controller.set_text("ONE\nTWO\nTHREE\n");
        settle(&venus);
        let told = fake.methods();
        assert_eq!(
            told.iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["textDocument/didChange"],
            "one change for the three edits"
        );
        assert_eq!(told[0].1["textDocument"]["version"], 2);

        // A move of the caret is not a change of the text.
        controller.select(0, 0);
        controller.select(3, 3);
        settle(&venus);
        assert!(fake.methods().is_empty());
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_closed_file_is_closed_to_the_server_and_its_changes_are_no_longer_followed() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let controller = TextEditingController::with_text("a\n");
        lsp.open(Path::new(FILE), &controller, Rc::new(|| {}));
        settle(&venus);
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 1,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        let _ = fake.methods();
        lsp.close(Path::new(FILE));
        assert_eq!(
            fake.methods()
                .iter()
                .map(|(method, _)| method.as_str())
                .collect::<Vec<_>>(),
            ["textDocument/didClose"]
        );
        controller.set_text("b\n");
        settle(&venus);
        assert!(fake.methods().is_empty());
        lsp.close(Path::new(FILE));
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_server_that_cannot_be_run_is_told_to_the_interface_and_nothing_panics() {
        let venus = installed();
        let starter: Starter = Box::new(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such program",
            ))
        });
        let lsp = Lsp::with_starter(PathBuf::from("/project"), starter, false);
        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("x"),
            Rc::new(move || counted.set(counted.get() + 1)),
        );
        settle(&venus);
        assert!(matches!(
            lsp.summary(Path::new(FILE)).status,
            Some(Status::Failed(_))
        ));
        assert_eq!(changes.get(), 1);
        let _ = Venus::uninstall();
    }

    #[test]
    fn a_server_that_is_off_is_not_run() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = {
            let fake = fake.clone();
            let starter: Starter = Box::new(move |_| Ok(Box::new(fake.clone()) as Box<dyn Link>));
            Lsp::with_starter(PathBuf::from("/project"), starter, true)
        };
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("x"),
            Rc::new(|| {}),
        );
        settle(&venus);
        assert_eq!(lsp.summary(Path::new(FILE)).status, None);
        assert!(fake.methods().is_empty());
        let _ = Venus::uninstall();
    }

    #[test]
    fn changing_the_target_notifies_diagnostic_and_semantic_listeners() {
        let venus = installed();
        let fake = Fake::new();
        let lsp = lsp_with(&fake);
        let ui_notifies = Rc::new(Cell::new(0));
        let diag_notifies = Rc::new(Cell::new(0));
        let sem_notifies = Rc::new(Cell::new(0));
        let (u, d, s) = (
            Rc::clone(&ui_notifies),
            Rc::clone(&diag_notifies),
            Rc::clone(&sem_notifies),
        );
        lsp.open(
            Path::new(FILE),
            &TextEditingController::with_text("#[cfg(unix)]\nfn f() {}\n"),
            Rc::new(move || u.set(u.get() + 1)),
        );
        lsp.on_diagnostics(Rc::new(move || {
            d.set(d.get() + 1);
            true
        }));
        lsp.on_semantic_refresh(Rc::new(move || {
            s.set(s.get() + 1);
            true
        }));
        settle(&venus);
        fake.mailbox
            .push(Event::Message(Incoming::Response {
                id: 1,
                result: Ok(
                    json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
                ),
            }));
        settle(&venus);
        let (ui_before, diag_before, sem_before) =
            (ui_notifies.get(), diag_notifies.get(), sem_notifies.get());

        lsp.set_target(Some("x86_64-pc-windows-msvc".into()));
        assert_eq!(ui_notifies.get(), ui_before + 1);
        assert_eq!(
            diag_notifies.get(),
            diag_before + 1,
            "diagnostic listeners refresh when target changes"
        );
        assert_eq!(
            sem_notifies.get(),
            sem_before + 1,
            "semantic listeners refresh when target changes"
        );
        let _ = Venus::uninstall();
    }

    #[test]
    fn multiple_servers_route_by_extension_send_correct_language_id_and_keep_separate_encodings() {
        let venus = installed();
        let rust_fake = Fake::new();
        let py_fake = Fake::new();

        let rust_starter: Starter = {
            let fake = rust_fake.clone();
            Box::new(move |_| Ok(Box::new(fake.clone()) as Box<dyn Link>))
        };
        let py_starter: Starter = {
            let fake = py_fake.clone();
            Box::new(move |_| Ok(Box::new(fake.clone()) as Box<dyn Link>))
        };
        let py_config = ServerConfig::new(
            "pyright",
            "pyright-langserver",
            &["--stdio"],
            &["py"],
            "python",
        )
        .with_settings(
            "python",
            Some(json!({"analysis": {"typeCheckingMode": "basic"}})),
        );

        let lsp = Lsp::with_servers(
            PathBuf::from("/project"),
            vec![
                (ServerConfig::rust_analyzer(), rust_starter),
                (py_config, py_starter),
            ],
            false,
        );

        let rs_path = Path::new("/project/src/main.rs");
        let py_path = Path::new("/project/app.py");
        let txt_path = Path::new("/project/notes.txt");
        assert!(lsp.supports(rs_path));
        assert!(lsp.supports(py_path));
        assert!(!lsp.supports(txt_path));

        // Opening only the Python file starts only the Python server, without rust-analyzer options.
        let py_ctrl = TextEditingController::with_text("let \u{1f600} = 1\n");
        lsp.open(py_path, &py_ctrl, Rc::new(|| {}));
        settle(&venus);
        assert!(
            rust_fake.methods().is_empty(),
            "rust-analyzer not started yet"
        );
        let py_init = py_fake.methods();
        assert_eq!(py_init.len(), 1);
        assert_eq!(py_init[0].0, "initialize");
        assert!(
            py_init[0]
                .1
                .get("initializationOptions")
                .is_none_or(Value::is_null)
        );
        assert!(
            py_init[0].1["capabilities"]
                .get("experimental")
                .is_none_or(Value::is_null)
        );

        // Python server negotiates UTF-16 (default); Rust server negotiates UTF-8.
        py_fake.answer(1, json!({"capabilities": {"textDocumentSync": 2}}));
        settle(&venus);
        let py_opened = py_fake.methods();
        assert_eq!(py_opened[0].0, "initialized");
        assert_eq!(py_opened[1].0, "textDocument/didOpen");
        assert_eq!(py_opened[1].1["textDocument"]["languageId"], "python");

        // Now open a Rust file: rust-analyzer starts independently.
        let rs_ctrl = TextEditingController::with_text("let \u{1f600} = 1;\n");
        lsp.open(rs_path, &rs_ctrl, Rc::new(|| {}));
        settle(&venus);
        let rs_init = rust_fake.methods();
        assert_eq!(rs_init[0].0, "initialize");
        assert!(rs_init[0].1["capabilities"]["experimental"].is_object());
        rust_fake.answer(
            1,
            json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
        );
        settle(&venus);
        let rs_opened = rust_fake.methods();
        assert_eq!(rs_opened[1].1["textDocument"]["languageId"], "rust");

        // Position encodings stay independent per file/server:
        // "let 😀 = 1" -> 😀 is 4 bytes in UTF-8 (offset 4..8) and 2 units in UTF-16 (col 4..6).
        let text = rs_ctrl.snapshot();
        assert_eq!(
            lsp.byte_of_for(
                rs_path,
                &text,
                Position {
                    line: 0,
                    character: 8
                }
            ),
            8,
            "rust server uses UTF-8 bytes"
        );
        assert_eq!(
            lsp.byte_of_for(
                py_path,
                &text,
                Position {
                    line: 0,
                    character: 6
                }
            ),
            8,
            "python server uses UTF-16 code units"
        );

        // `workspace/configuration` for the Python server returns its configured section.
        py_fake.request(
            json!(99),
            "workspace/configuration",
            json!({"items": [{"section": "python"}, {"section": "rust-analyzer"}]}),
        );
        settle(&venus);
        let py_raw: Vec<Value> = py_fake
            .sent
            .borrow_mut()
            .drain(..)
            .map(|body| serde_json::from_slice(&body).expect("json"))
            .collect();
        assert_eq!(
            py_raw[0]["result"],
            json!([{"analysis": {"typeCheckingMode": "basic"}}, null])
        );

        // `reload_workspace` and `set_target` only affect rust-analyzer, never pyright.
        lsp.reload_workspace();
        assert!(
            py_fake.methods().is_empty(),
            "pyright ignores reload_workspace"
        );
        assert_eq!(
            rust_fake
                .methods()
                .iter()
                .map(|(m, _)| m.as_str())
                .collect::<Vec<_>>(),
            ["rust-analyzer/reloadWorkspace"]
        );

        let _ = Venus::uninstall();
    }

    #[test]
    fn multi_server_workspace_symbols_merges_results_and_did_save_includes_text_when_requested() {
        let venus = installed();
        let rust_fake = Fake::new();
        let py_fake = Fake::new();

        let rust_starter: Starter = {
            let fake = rust_fake.clone();
            Box::new(move |_| Ok(Box::new(fake.clone()) as Box<dyn Link>))
        };
        let py_starter: Starter = {
            let fake = py_fake.clone();
            Box::new(move |_| Ok(Box::new(fake.clone()) as Box<dyn Link>))
        };
        let py_config = ServerConfig::new(
            "pyright",
            "pyright-langserver",
            &["--stdio"],
            &["py"],
            "python",
        );

        let lsp = Lsp::with_servers(
            PathBuf::from("/project"),
            vec![
                (ServerConfig::rust_analyzer(), rust_starter),
                (py_config, py_starter),
            ],
            false,
        );

        let rs_path = Path::new("/project/src/main.rs");
        let py_path = Path::new("/project/app.py");
        let rs_ctrl = TextEditingController::with_text("fn foo() {}\n");
        let py_ctrl = TextEditingController::with_text("def bar(): pass\n");
        lsp.open(rs_path, &rs_ctrl, Rc::new(|| {}));
        lsp.open(py_path, &py_ctrl, Rc::new(|| {}));
        settle(&venus);
        let _ = rust_fake.methods();
        let _ = py_fake.methods();

        rust_fake.answer(
            1,
            json!({"capabilities": {"textDocumentSync": 2, "positionEncoding": "utf-8"}}),
        );
        py_fake.answer(
            1,
            json!({"capabilities": {"textDocumentSync": {"openClose": true, "change": 2, "save": {"includeText": true}}}}),
        );
        settle(&venus);
        let _ = rust_fake.methods();
        let _ = py_fake.methods();

        // `didSave` sends text only to the server that requested `save.includeText: true`.
        lsp.saved(rs_path);
        lsp.saved(py_path);
        let rs_save = rust_fake.methods();
        let py_save = py_fake.methods();
        assert_eq!(rs_save[0].0, "textDocument/didSave");
        assert!(rs_save[0].1.get("text").is_none());
        assert_eq!(py_save[0].0, "textDocument/didSave");
        assert_eq!(py_save[0].1["text"], "def bar(): pass\n");

        // `workspace_symbols` fans out to both ready servers and merges their answers.
        let got = Rc::new(RefCell::new(None));
        let into = Rc::clone(&got);
        let token = lsp
            .workspace_symbols("f", move |syms| *into.borrow_mut() = syms)
            .expect("fanout token");
        assert!(token < 0, "multi-server fanout returns a negative token");

        let rs_req = rust_fake.requests();
        let py_req = py_fake.requests();
        let rs_id = rs_req[0].2.expect("rust req id");
        let py_id = py_req[0].2.expect("py req id");

        rust_fake.answer(
            rs_id,
            json!([{"name": "foo", "kind": 12,
                "location": {"uri": "file:///project/src/main.rs",
                             "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 6}}}}]),
        );
        py_fake.answer(
            py_id,
            json!([{"name": "bar", "kind": 12,
                "location": {"uri": "file:///project/app.py",
                             "range": {"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 7}}}}]),
        );
        settle(&venus);

        let names: Vec<String> = got
            .borrow()
            .as_ref()
            .expect("merged symbols")
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(names, vec!["foo", "bar"]);

        let _ = Venus::uninstall();
    }
}
