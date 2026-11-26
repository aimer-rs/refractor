//! Embedded terminal sessions powered by `saltty`, owned by the workspace so shells stay
//! alive when the bottom panel is hidden or switched to another tab.

use std::path::Path;
use std::sync::Arc;

use aimer::Color;
use saltty::pty::{PtyConfig, TerminalSession};
use saltty::widget::TerminalTheme;

use crate::ui::theme::CodeTheme;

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
    next_id: u64,
}

impl TerminalStore {
    /// Initial grid dimensions before the terminal viewport measures its pixel size.
    const DEFAULT_ROWS: usize = 16;
    const DEFAULT_COLS: usize = 100;

    /// Creates an empty store with no running sessions.
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            next_id: 1,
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
        let id = self.next_id;
        self.next_id += 1;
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
        self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|prev| self.tabs.get(prev)))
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

/// Converts an Aimer `Color` to the `[r, g, b, a]` array expected by `saltty::widget::TerminalTheme`.
#[inline]
fn rgba(color: Color) -> [u8; 4] {
    let (r, g, b, a) = color.to_rgba();
    [r, g, b, a]
}

/// Maps Refractor's active `CodeTheme` (dark or light) to a matching `TerminalTheme`.
pub fn terminal_theme(theme: &CodeTheme) -> TerminalTheme {
    let bg = rgba(theme.editor);
    let is_dark = bg[0] < 128;
    let ansi = if is_dark {
        [
            [40, 36, 48, 255],    // 0  black
            [242, 92, 114, 255],  // 1  red
            [112, 208, 152, 255], // 2  green
            [240, 196, 98, 255],  // 3  yellow
            [110, 170, 255, 255], // 4  blue
            [255, 118, 178, 255], // 5  magenta (Refractor pink)
            [84, 205, 236, 255],  // 6  cyan
            [224, 222, 234, 255], // 7  white
            [108, 104, 126, 255], // 8  bright black
            [255, 124, 144, 255], // 9  bright red
            [140, 232, 176, 255], // 10 bright green
            [255, 218, 124, 255], // 11 bright yellow
            [144, 194, 255, 255], // 12 bright blue
            [255, 156, 200, 255], // 13 bright magenta
            [126, 226, 248, 255], // 14 bright cyan
            [255, 255, 255, 255], // 15 bright white
        ]
    } else {
        [
            [48, 44, 60, 255],    // 0  black
            [204, 48, 68, 255],   // 1  red
            [28, 134, 78, 255],   // 2  green
            [170, 112, 0, 255],   // 3  yellow
            [35, 108, 204, 255],  // 4  blue
            [214, 40, 110, 255],  // 5  magenta (Refractor pink)
            [0, 126, 160, 255],   // 6  cyan
            [118, 114, 134, 255], // 7  white
            [138, 134, 154, 255], // 8  bright black
            [224, 70, 88, 255],   // 9  bright red
            [42, 160, 96, 255],   // 10 bright green
            [196, 136, 12, 255],  // 11 bright yellow
            [56, 132, 228, 255],  // 12 bright blue
            [236, 72, 140, 255],  // 13 bright magenta
            [16, 152, 188, 255],  // 14 bright cyan
            [36, 34, 48, 255],    // 15 bright white
        ]
    };
    TerminalTheme {
        background: bg,
        foreground: rgba(theme.code),
        cursor: rgba(theme.marker),
        selection: rgba(theme.selection),
        title_muted: rgba(theme.muted),
        ansi,
    }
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
    fn maps_dark_and_light_code_themes_to_terminal_themes() {
        let dark = CodeTheme::dark();
        let dark_term = terminal_theme(&dark);
        assert_eq!(dark_term.background, rgba(dark.editor));
        assert_eq!(dark_term.foreground, rgba(dark.code));
        assert_eq!(dark_term.cursor, rgba(dark.marker));
        assert_eq!(dark_term.selection, rgba(dark.selection));

        let light = CodeTheme::light();
        let light_term = terminal_theme(&light);
        assert_eq!(light_term.background, rgba(light.editor));
        assert_eq!(light_term.foreground, rgba(light.code));
        assert_eq!(light_term.cursor, rgba(light.marker));
        assert_ne!(dark_term.ansi[0], light_term.ansi[0]);
    }

    #[test]
    fn default_shell_title_extracts_basename_or_falls_back() {
        assert_eq!(default_shell_title(Some("/bin/zsh")), "zsh");
        assert_eq!(default_shell_title(Some("/usr/local/bin/fish")), "fish");
        assert_eq!(default_shell_title(Some("")), "Terminal");
    }
}
