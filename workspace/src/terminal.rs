//! Embedded terminal sessions powered by `saltty`, owned by the workspace so shells stay
//! alive when the bottom panel is hidden or switched to another tab.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use saltty::pty::{PtyConfig, TerminalSession};

/// One live terminal session shown as a tab in the bottom terminal pane.
#[derive(Clone)]
pub struct TerminalTab {
    pub id: u64,
    pub title: String,
    pub session: Arc<TerminalSession>,
}

/// Manages multiple embedded terminal sessions for a workspace.
///
/// Cloning is cheap: sessions are reference-counted behind `Arc`.
#[derive(Clone, Default)]
pub struct TerminalStore {
    tabs: Vec<TerminalTab>,
    active: Option<u64>,
}

impl TerminalStore {
    /// Initial grid dimensions before the terminal viewport measures its pixel size.
    const DEFAULT_ROWS: usize = 16;
    const DEFAULT_COLS: usize = 100;

    /// Creates an empty store with no running sessions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Tells every shell to end: for a workspace that is closed.
    pub fn hang_up_all(&self) {
        for tab in &self.tabs {
            tab.session.hang_up();
        }
    }

    /// Spawns a new interactive shell session rooted at `cwd`, activates it, and returns its id.
    pub fn spawn(&mut self, cwd: &Path) -> Result<u64, String> {
        let mut cfg = PtyConfig::new(Self::DEFAULT_ROWS, Self::DEFAULT_COLS);
        cfg.cwd = Some(cwd.to_path_buf());
        self.spawn_with_config(cfg)
    }

    /// Spawns a terminal session from `config`, activates it, and returns its id.
    pub fn spawn_with_config(&mut self, config: PtyConfig) -> Result<u64, String> {
        let title = default_shell_title(config.program.as_deref());
        let session = TerminalSession::spawn(
            config,
            Some(Arc::new(aimer::events::window::request_animation_frame)),
        )
        .map_err(|err| err.to_string())?;
        // Unique across the stores of every workspace: the terminal view keeps its state by this.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.tabs.push(TerminalTab {
            id,
            title,
            session: Arc::new(session),
        });
        self.active = Some(id);
        Ok(id)
    }

    /// All open terminal tabs, in creation order.
    pub fn tabs(&self) -> &[TerminalTab] {
        &self.tabs
    }

    /// The currently selected terminal tab, if any.
    pub fn active(&self) -> Option<&TerminalTab> {
        let id = self.active?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// The id of the currently selected terminal tab, if any.
    pub fn active_id(&self) -> Option<u64> {
        self.active
    }

    /// Whether no terminal sessions are open.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Selects the terminal tab with `id`, returning `true` if the selection changed.
    pub fn select(&mut self, id: u64) -> bool {
        if self.active == Some(id) || !self.tabs.iter().any(|tab| tab.id == id) {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Moves to the previous (`delta < 0`) or next (`delta > 0`) terminal tab, wrapping around ends.
    /// Returns `true` if the active terminal changed.
    pub fn step(&mut self, delta: isize) -> bool {
        if self.tabs.len() < 2 {
            return false;
        }
        let current = self
            .active
            .and_then(|id| self.tabs.iter().position(|tab| tab.id == id))
            .unwrap_or(0);
        let len = self.tabs.len() as isize;
        let next = ((current as isize + delta).rem_euclid(len)) as usize;
        self.active = Some(self.tabs[next].id);
        true
    }

    /// Closes the terminal tab with `id`. If it was active, selects an adjacent tab.
    /// Returns `true` if a tab was removed.
    pub fn close(&mut self, id: u64) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        self.tabs.remove(index).session.hang_up();
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|prev| self.tabs.get(prev))
                })
                .map(|tab| tab.id);
        }
        true
    }

    /// Updates the display title of tab `id` (from OSC 0/2). Ignores blank or unchanged titles.
    /// Returns `true` if the title actually changed.
    pub fn set_title(&mut self, id: u64, title: String) -> bool {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        if tab.title == trimmed {
            return false;
        }
        tab.title = trimmed.to_owned();
        true
    }
}

/// Extracts a concise initial tab label from an explicit program path or `$SHELL`.
fn default_shell_title(program: Option<&str>) -> String {
    let owned_env;
    let raw = match program {
        Some(prog) => prog,
        None => {
            owned_env = std::env::var("SHELL").unwrap_or_default();
            &owned_env
        }
    };
    Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Terminal")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    fn quick_shell_config() -> PtyConfig {
        let mut cfg = PtyConfig::new(6, 40);
        cfg.program = Some("/bin/sh".to_owned());
        cfg.args = vec!["-c".to_owned(), "true".to_owned()];
        cfg
    }

    #[cfg(not(windows))]
    #[test]
    fn closing_a_tab_ends_its_shell_and_what_runs_in_it() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let scratch = refractor_base::scratch::Scratch::new("terminal-kill");
        let file = scratch.0.join("pid");
        let mut cfg = PtyConfig::new(6, 40);
        cfg.program = Some("/bin/sh".to_owned());
        cfg.args = vec![
            "-c".to_owned(),
            format!("echo $$ > {}; exec sleep 30", file.display()),
        ];
        let mut store = TerminalStore::new();
        let id = store
            .spawn_with_config(cfg)
            .expect("spawn a shell");
        let alive = |pid: &str| {
            Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let pid = loop {
            let written = std::fs::read_to_string(&file).unwrap_or_default();
            if written.ends_with('\n') {
                break written.trim().to_owned();
            }
            assert!(Instant::now() < deadline, "the shell did not start");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(alive(&pid));

        assert!(store.close(id));

        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(&pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let left = alive(&pid);
        if left {
            // Not left behind by a failing run.
            let _ = Command::new("kill").arg(&pid).status();
        }
        assert!(!left, "the shell of a closed tab is still running");
    }

    #[cfg(not(windows))]
    #[test]
    fn spawns_selects_renames_and_closes_multiple_sessions() {
        let mut store = TerminalStore::new();
        assert!(store.is_empty());
        assert!(store.active().is_none());

        let first = store
            .spawn_with_config(quick_shell_config())
            .expect("spawn first terminal");
        let second = store
            .spawn_with_config(quick_shell_config())
            .expect("spawn second terminal");
        let third = store
            .spawn_with_config(quick_shell_config())
            .expect("spawn third terminal");

        assert_eq!(store.tabs().len(), 3);
        assert_eq!(store.active_id(), Some(third));
        assert_eq!(store.tabs()[0].title, "sh");

        // Selecting an existing tab switches active; selecting unknown or already-active is a no-op.
        assert!(store.select(first));
        assert_eq!(store.active_id(), Some(first));
        assert!(!store.select(first));
        assert!(!store.select(999));

        // Stepping wraps forward and backward across terminal tabs.
        assert!(store.step(1));
        assert_eq!(store.active_id(), Some(second));
        assert!(store.step(1));
        assert_eq!(store.active_id(), Some(third));
        assert!(store.step(1));
        assert_eq!(store.active_id(), Some(first));
        assert!(store.step(-1));
        assert_eq!(store.active_id(), Some(third));
        assert!(store.select(first));

        // Title updates trim whitespace and reject empty or duplicate titles.
        assert!(store.set_title(first, "  cargo test  ".to_owned()));
        assert_eq!(store.active().expect("active").title, "cargo test");
        assert!(!store.set_title(first, "cargo test".to_owned()));
        assert!(!store.set_title(first, "   ".to_owned()));
        assert!(!store.set_title(999, "other".to_owned()));

        // Closing the active first tab activates the next tab (second).
        assert!(store.close(first));
        assert_eq!(store.active_id(), Some(second));
        assert_eq!(store.tabs().len(), 2);

        // Closing the non-active third tab keeps second active.
        assert!(store.close(third));
        assert_eq!(store.active_id(), Some(second));

        // Closing the last tab leaves the store empty.
        assert!(store.close(second));
        assert!(store.is_empty());
        assert_eq!(store.active_id(), None);
        assert!(!store.close(second));
    }

    #[test]
    fn default_shell_title_extracts_basename_or_falls_back() {
        assert_eq!(default_shell_title(Some("/bin/zsh")), "zsh");
        assert_eq!(default_shell_title(Some("/usr/local/bin/fish")), "fish");
        assert_eq!(default_shell_title(Some("")), "Terminal");
    }
}
