//! OS-native event-driven workspace filesystem watcher powered by `notify` (FSEvents on macOS,
//! inotify on Linux, ReadDirectoryChangesW on Windows).
//!
//! Detects externally created, modified, renamed, or deleted files with near-zero idle CPU,
//! filters out `.git/`, `target/`, and `.gitignore`d paths, coalesces bursts over an 80ms debounce
//! window, and delivers clean [`WatchEventKind`] batches to the UI thread for `rust-analyzer` and
//! the file tree sidebar.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration as StdDuration, Instant as StdInstant};

use aimer::Venus;
use aimer::time::Duration;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use refractor_lsp::WatchEventKind;

/// How often the UI task drains debounced batches from the watcher channel (no disk I/O).
const DRAIN_INTERVAL: Duration = Duration::from_millis(100);

/// Quiet window used to coalesce bursts (e.g. `git checkout`, atomic saves) into one LSP batch.
const DEBOUNCE_WINDOW: StdDuration = StdDuration::from_millis(80);

/// Maximum wait before flushing a continuous stream of events so updates stay responsive.
const MAX_DEBOUNCE_WAIT: StdDuration = StdDuration::from_millis(250);

/// Returns `true` for paths that should never be reported to `rust-analyzer` or the tree
/// (`.git`, `target`, `node_modules`, `.DS_Store`, or anything matched by the workspace `.gitignore`).
pub fn should_ignore_path(root: &Path, path: &Path, gitignore: Option<&Gitignore>) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    for comp in rel.components() {
        if let Component::Normal(name) = comp {
            let s = name.to_string_lossy();
            if matches!(s.as_ref(), ".git" | "target" | "node_modules" | ".DS_Store") {
                return true;
            }
        }
    }
    if let Some(gi) = gitignore {
        let is_dir = path.is_dir();
        if gi
            .matched_path_or_any_parents(path, is_dir)
            .is_ignore()
        {
            return true;
        }
    }
    false
}

/// Coalesces a new `(path, kind)` event into `pending`, collapsing temp-file create+delete pairs
/// and atomic-save delete+create pairs.
pub fn coalesce_event(
    pending: &mut HashMap<PathBuf, WatchEventKind>,
    path: PathBuf,
    kind: WatchEventKind,
) {
    match (pending.get(&path).copied(), kind) {
        // Temp file created and immediately deleted before flush: nothing to report.
        (Some(WatchEventKind::Created), WatchEventKind::Deleted) => {
            pending.remove(&path);
        }
        // Newly created file modified right after creation: still a creation.
        (Some(WatchEventKind::Created), WatchEventKind::Changed) => {}
        // Atomic save (remove/rename away + recreate): treat as a modification.
        (Some(WatchEventKind::Deleted), WatchEventKind::Created) => {
            pending.insert(path, WatchEventKind::Changed);
        }
        _ => {
            pending.insert(path, kind);
        }
    }
}

fn build_gitignore(root: &Path) -> Option<Gitignore> {
    let mut builder = GitignoreBuilder::new(root);
    let root_ignore = root.join(".gitignore");
    if root_ignore.is_file() {
        let _ = builder.add(root_ignore);
    }
    builder.build().ok()
}

fn map_notify_event(
    root: &Path,
    gitignore: Option<&Gitignore>,
    event: Event,
) -> Vec<(PathBuf, WatchEventKind)> {
    let mut out = Vec::new();
    match event.kind {
        EventKind::Create(_) => {
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) {
                    out.push((p, WatchEventKind::Created));
                }
            }
        }
        EventKind::Remove(_) => {
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) {
                    out.push((p, WatchEventKind::Deleted));
                }
            }
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) {
                    out.push((p, WatchEventKind::Deleted));
                }
            }
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) {
                    out.push((p, WatchEventKind::Created));
                }
            }
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            if let Some(from) = event.paths.first()
                && !should_ignore_path(root, from, gitignore)
            {
                out.push((from.clone(), WatchEventKind::Deleted));
            }
            if let Some(to) = event.paths.get(1)
                && !should_ignore_path(root, to, gitignore)
            {
                out.push((to.clone(), WatchEventKind::Created));
            }
        }
        EventKind::Modify(ModifyKind::Name(_)) => {
            // macOS FSEvents often reports renames as `RenameMode::Any` with a single path.
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) {
                    let kind = if p.exists() {
                        WatchEventKind::Created
                    } else {
                        WatchEventKind::Deleted
                    };
                    out.push((p, kind));
                }
            }
        }
        EventKind::Modify(_) => {
            for p in event.paths {
                if !should_ignore_path(root, &p, gitignore) && !p.is_dir() {
                    out.push((p, WatchEventKind::Changed));
                }
            }
        }
        _ => {}
    }
    out
}

enum Control {
    SetRoot(Option<PathBuf>),
    Stop,
}

/// OS-native recursive workspace file watcher.
pub struct WorkspaceWatch {
    started: Cell<bool>,
}

impl WorkspaceWatch {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            started: Cell::new(false),
        })
    }

    /// Starts watching the folder returned by `root_fn` using the platform's native watcher
    /// (`FSEvents` / `inotify` / `ReadDirectoryChangesW`) and delivers coalesced event batches to
    /// `report` on the UI thread. Does nothing outside the Aimer runtime or on subsequent calls.
    pub fn start(
        self: &Rc<Self>,
        root_fn: Rc<dyn Fn() -> Option<PathBuf>>,
        report: Rc<dyn Fn(Vec<(PathBuf, WatchEventKind)>)>,
    ) {
        let Some(venus) = Venus::current() else {
            return;
        };
        if self.started.replace(true) {
            return;
        }

        let (ctrl_tx, ctrl_rx) = mpsc::channel::<Control>();
        let (batch_tx, batch_rx) = mpsc::channel::<Vec<(PathBuf, WatchEventKind)>>();

        let _ = std::thread::Builder::new()
            .name("refractor-notify-watch".to_owned())
            .spawn(move || {
                run_watcher_thread(ctrl_rx, batch_tx);
            });

        let this = Rc::downgrade(self);
        let sleeper = venus.clone();
        let mut last_root: Option<PathBuf> = None;

        // Immediately register the initial workspace root if one is already open.
        if let Some(initial) = root_fn() {
            last_root = Some(initial.clone());
            let _ = ctrl_tx.send(Control::SetRoot(Some(initial)));
        }

        venus.spawn(async move {
            loop {
                let _ = sleeper.sleep(DRAIN_INTERVAL).await;
                if this.upgrade().is_none() {
                    let _ = ctrl_tx.send(Control::Stop);
                    break;
                }
                let current_root = root_fn();
                if current_root != last_root {
                    last_root = current_root.clone();
                    if ctrl_tx
                        .send(Control::SetRoot(current_root))
                        .is_err()
                    {
                        break;
                    }
                }
                while let Ok(events) = batch_rx.try_recv() {
                    if !events.is_empty() {
                        report(events);
                    }
                }
            }
        });
    }
}

fn run_watcher_thread(
    ctrl_rx: mpsc::Receiver<Control>,
    batch_tx: mpsc::Sender<Vec<(PathBuf, WatchEventKind)>>,
) {
    let (raw_tx, raw_rx) = mpsc::channel::<notify::Result<Event>>();
    let mut watcher: Option<RecommendedWatcher> = None;
    let mut watched_root: Option<PathBuf> = None;
    let mut gitignore: Option<Gitignore> = None;
    let mut pending: HashMap<PathBuf, WatchEventKind> = HashMap::new();
    let mut first_pending: Option<StdInstant> = None;
    let mut last_pending: Option<StdInstant> = None;

    loop {
        // 1. Apply any pending root change / stop commands.
        let mut stopped = false;
        while let Ok(cmd) = ctrl_rx.try_recv() {
            match cmd {
                Control::Stop => {
                    stopped = true;
                    break;
                }
                Control::SetRoot(new_root) => {
                    watcher = None;
                    pending.clear();
                    first_pending = None;
                    last_pending = None;
                    watched_root = new_root;
                    gitignore = watched_root
                        .as_deref()
                        .and_then(build_gitignore);
                    if let Some(ref root) = watched_root
                        && root.is_dir()
                    {
                        let tx = raw_tx.clone();
                        if let Ok(mut w) = notify::recommended_watcher(move |res| {
                            let _ = tx.send(res);
                        }) && w.watch(root, RecursiveMode::Recursive).is_ok()
                        {
                            watcher = Some(w);
                        }
                    }
                }
            }
        }
        if stopped {
            break;
        }

        // 2. Wait for the next raw OS event (short timeout while debouncing, longer while idle).
        let wait = if pending.is_empty() {
            StdDuration::from_millis(120)
        } else {
            StdDuration::from_millis(25)
        };
        match raw_rx.recv_timeout(wait) {
            Ok(Ok(event)) => {
                if let Some(ref root) = watched_root {
                    let mapped = map_notify_event(root, gitignore.as_ref(), event);
                    if !mapped.is_empty() {
                        let now = StdInstant::now();
                        if first_pending.is_none() {
                            first_pending = Some(now);
                        }
                        last_pending = Some(now);
                        for (path, kind) in mapped {
                            coalesce_event(&mut pending, path, kind);
                        }
                    }
                }
            }
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        // Drain any additional queued raw events without blocking.
        while let Ok(Ok(event)) = raw_rx.try_recv() {
            if let Some(ref root) = watched_root {
                let mapped = map_notify_event(root, gitignore.as_ref(), event);
                if !mapped.is_empty() {
                    let now = StdInstant::now();
                    if first_pending.is_none() {
                        first_pending = Some(now);
                    }
                    last_pending = Some(now);
                    for (path, kind) in mapped {
                        coalesce_event(&mut pending, path, kind);
                    }
                }
            }
        }

        // 3. Flush once the debounce quiet window or max wait elapses.
        if !pending.is_empty() {
            let now = StdInstant::now();
            let quiet_elapsed =
                last_pending.is_some_and(|last| now.duration_since(last) >= DEBOUNCE_WINDOW);
            let max_elapsed =
                first_pending.is_some_and(|first| now.duration_since(first) >= MAX_DEBOUNCE_WAIT);
            if quiet_elapsed || max_elapsed {
                let batch: Vec<(PathBuf, WatchEventKind)> = pending.drain().collect();
                first_pending = None;
                last_pending = None;
                if batch_tx.send(batch).is_err() {
                    break;
                }
            }
        }
        // Keep `watcher` alive across iterations.
        let _ = &watcher;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn coalesce_event_handles_temp_files_and_atomic_saves() {
        let mut pending = HashMap::new();
        let tmp = PathBuf::from("/p/src/tmp.rs");
        coalesce_event(&mut pending, tmp.clone(), WatchEventKind::Created);
        coalesce_event(&mut pending, tmp.clone(), WatchEventKind::Changed);
        assert_eq!(pending.get(&tmp), Some(&WatchEventKind::Created));
        coalesce_event(&mut pending, tmp.clone(), WatchEventKind::Deleted);
        assert!(!pending.contains_key(&tmp));

        let saved = PathBuf::from("/p/src/lib.rs");
        coalesce_event(&mut pending, saved.clone(), WatchEventKind::Deleted);
        coalesce_event(&mut pending, saved.clone(), WatchEventKind::Created);
        assert_eq!(pending.get(&saved), Some(&WatchEventKind::Changed));
    }

    #[test]
    fn should_ignore_path_filters_git_target_and_gitignore() {
        let scratch = Scratch::new("notify_ignore");
        scratch.file(".gitignore", "generated/\n*.log\n");
        let gi = build_gitignore(&scratch.0);

        assert!(should_ignore_path(
            &scratch.0,
            &scratch.0.join(".git/HEAD"),
            gi.as_ref()
        ));
        assert!(should_ignore_path(
            &scratch.0,
            &scratch.0.join("target/debug/out.rs"),
            gi.as_ref()
        ));
        assert!(should_ignore_path(
            &scratch.0,
            &scratch.0.join("generated/foo.rs"),
            gi.as_ref()
        ));
        assert!(should_ignore_path(
            &scratch.0,
            &scratch.0.join("debug.log"),
            gi.as_ref()
        ));
        assert!(!should_ignore_path(
            &scratch.0,
            &scratch.0.join("src/new_mod.rs"),
            gi.as_ref()
        ));
    }

    #[test]
    fn native_watcher_reports_external_file_creation() {
        let scratch = Scratch::new("notify_live_create");
        let root = std::fs::canonicalize(&scratch.0).expect("canonicalize scratch");
        let (ctrl_tx, ctrl_rx) = mpsc::channel();
        let (batch_tx, batch_rx) = mpsc::channel();
        let handle = std::thread::spawn(move || run_watcher_thread(ctrl_rx, batch_tx));

        ctrl_tx
            .send(Control::SetRoot(Some(root.clone())))
            .expect("set root");
        // Give FSEvents/inotify a moment to arm the stream before creating the file.
        std::thread::sleep(StdDuration::from_millis(150));

        let created = root.join("external_new.rs");
        std::fs::write(&created, "pub fn hi() {}\n").expect("write external file");

        let mut saw_file = false;
        let deadline = StdInstant::now() + StdDuration::from_secs(3);
        while StdInstant::now() < deadline {
            if let Ok(batch) = batch_rx.recv_timeout(StdDuration::from_millis(200))
                && batch.iter().any(|(p, _)| p == &created)
            {
                saw_file = true;
                break;
            }
        }

        let _ = ctrl_tx.send(Control::Stop);
        let _ = handle.join();
        assert!(saw_file, "expected native OS watcher to report {created:?}");
    }
}
