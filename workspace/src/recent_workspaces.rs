//! Persists the list of recently opened workspaces (most recently used first) in
//! `<config_dir>/recent_workspaces.toml`, right beside `settings.toml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use refractor_base::settings::Settings;
use refractor_search::Pattern;

/// Maximum number of recent workspaces remembered across launches.
pub const MAX_RECENT_WORKSPACES: usize = 30;

/// One entry rendered in the `Workspaces` welcome screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentWorkspace {
    pub name: String,
    pub path: PathBuf,
    pub display_path: String,
}

/// Persisted list of recently opened workspace directories, most recent first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentWorkspaces {
    pub paths: Vec<String>,
}

impl RecentWorkspaces {
    /// File name stored in Refractor's configuration directory.
    pub const FILE: &'static str = "recent_workspaces.toml";

    /// Location of the recent-workspaces file beside `settings.toml`, if a config dir is available.
    pub fn file() -> Option<PathBuf> {
        Settings::file()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .map(|dir| dir.join(Self::FILE))
    }

    /// Loads the persisted list from disk, returning an empty list if missing or unreadable.
    pub fn load() -> Self {
        Self::file()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    /// Loads the persisted list from `path`, falling back to empty on error.
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Saves the list to the default config location (best-effort).
    pub fn save(&self) {
        if let Some(path) = Self::file() {
            let _ = self.save_to(&path);
        }
    }

    /// Writes the list atomically to `path`.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(self).expect("paths serialize to TOML");
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let written = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    /// Records `root` at the front of the MRU list, deduplicating and capping length.
    pub fn record(&mut self, root: &Path) {
        let normalized = normalize_path(root);
        let raw = normalized.to_string_lossy().into_owned();
        if raw.is_empty() {
            return;
        }
        self.paths.retain(|existing| existing != &raw);
        self.paths.insert(0, raw);
        self.paths.truncate(MAX_RECENT_WORKSPACES);
    }

    /// Convenience helper: loads from disk, records `root`, and saves back to disk.
    pub fn record_and_save(root: &Path) {
        let mut recent = Self::load();
        recent.record(root);
        recent.save();
    }

    /// Removes `root` from the list, returning `true` if an entry was removed.
    pub fn remove(&mut self, root: &Path) -> bool {
        let normalized = normalize_path(root);
        let target = normalized.to_string_lossy();
        let raw = root.to_string_lossy();
        let before = self.paths.len();
        self.paths.retain(|existing| {
            existing.as_str() != target.as_ref() && existing.as_str() != raw.as_ref()
        });
        self.paths.len() != before
    }

    /// Returns all remembered workspaces formatted for display, optionally filtered by `query`.
    pub fn entries(&self, query: &str) -> Vec<RecentWorkspace> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        self.entries_with_home(query, home.as_deref())
    }

    /// Same as [`Self::entries`] with an explicit `home` directory for deterministic testing.
    pub fn entries_with_home(&self, query: &str, home: Option<&Path>) -> Vec<RecentWorkspace> {
        let trimmed = query.trim();
        let pattern = (!trimmed.is_empty()).then(|| Pattern::new(trimmed));
        let mut out = Vec::new();
        for raw in &self.paths {
            let path = PathBuf::from(raw);
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or(raw)
                .to_owned();
            let display_path = abbreviate_home(&path, home);
            if let Some(pat) = &pattern
                && pat.matches(&name).is_none()
                && pat.matches(&display_path).is_none()
            {
                continue;
            }
            out.push(RecentWorkspace {
                name,
                path,
                display_path,
            });
        }
        out
    }
}

/// Replaces a leading `home` prefix with `~` for concise display.
pub fn abbreviate_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rel) = path.strip_prefix(home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

fn normalize_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn records_deduplicates_removes_and_persists_recent_workspaces() {
        let scratch = Scratch::new("recent-workspaces");
        let file = scratch.0.join("recent_workspaces.toml");
        let a = scratch.0.join("alpha");
        let b = scratch.0.join("beta");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();

        let mut list = RecentWorkspaces::default();
        list.record(&a);
        list.record(&b);
        list.record(&a);
        assert_eq!(list.paths.len(), 2);
        assert!(list.paths[0].ends_with("alpha"));
        assert!(list.paths[1].ends_with("beta"));

        list.save_to(&file).unwrap();
        let loaded = RecentWorkspaces::load_from(&file);
        assert_eq!(loaded, list);

        let filtered = loaded.entries_with_home("bet", None);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "beta");

        let mut mutable = loaded;
        assert!(mutable.remove(&a));
        assert_eq!(mutable.paths.len(), 1);
        assert!(!mutable.remove(&a));
    }

    #[test]
    fn abbreviates_home_prefix_cleanly() {
        let home = Path::new("/Users/cottons");
        assert_eq!(
            abbreviate_home(Path::new("/Users/cottons/Documents/ureq"), Some(home)),
            "~/Documents/ureq"
        );
        assert_eq!(abbreviate_home(home, Some(home)), "~");
        assert_eq!(
            abbreviate_home(Path::new("/Applications/Balatro.app"), Some(home)),
            "/Applications/Balatro.app"
        );
    }
}
