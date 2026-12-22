//! Taking a link of the app (see [`refractor_base::place`]) to the window: which workspace shows the file it names, and opening
//! that workspace when no open one holds the file.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::ProviderHandle;
use refractor_base::place::Place;
use refractor_base::settings::Settings;

use crate::open_workspaces::OpenWorkspaces;
use crate::workspace::{Workspace, notifier};

/// The folder to open as a workspace for `file`, when no open one holds it: the nearest folder above it that is a repository, so that a
/// file that was installed (`node_modules/lib/index.js`) is in the project that installed it, and else the nearest with a manifest of a
/// project, and else the folder of the file.
pub fn project_root_of(file: &Path) -> PathBuf {
    let folder = file.parent().unwrap_or(file);
    let nearest = |markers: &[&str]| {
        folder.ancestors().find(|ancestor| {
            markers
                .iter()
                .any(|marker| ancestor.join(marker).exists())
        })
    };
    nearest(&[".git"])
        .or_else(|| nearest(&["package.json", "Cargo.toml"]))
        .unwrap_or(folder)
        .to_path_buf()
}

impl OpenWorkspaces {
    /// Shows `place` in the window: in the open workspace that holds the file, which is then the one shown, and in a workspace opened for
    /// its project (see [`project_root_of`]) when none does. `settings` says how a language server of a workspace that is opened is run.
    ///
    /// # Errors
    ///
    /// A sentence for the person that says why the place was not shown: the file is not there or cannot be opened.
    pub fn open_place(
        registry: &ProviderHandle<Self>,
        settings: &Settings,
        place: &Place,
    ) -> Result<(), String> {
        // Workspaces are kept by the path without links, so that is the path to look for and to open.
        let path = std::fs::canonicalize(&place.path)
            .map_err(|error| format!("Cannot open {}: {error}", place.path.display()))?;
        let held = registry.read().root_holding(&path);
        let handle = match held {
            Some(root) => {
                Self::switch_to(registry, &root);
                registry.read().shown()
            }
            None => Self::open(registry, settings, project_root_of(&path))
                .ok_or_else(|| format!("Cannot open the folder of {}", path.display()))?,
        };
        let notify = notifier(&handle);
        let place = Place {
            path: path.clone(),
            ..place.clone()
        };
        let mut result = Ok(());
        handle.update(|space: &mut Workspace| {
            result = space
                .open_place(&place, Rc::clone(&notify))
                .map_err(|error| format!("Cannot open {}: {error}", path.display()));
        });
        result
    }
}

#[cfg(test)]
#[path = "tests/place_link.rs"]
mod tests;
