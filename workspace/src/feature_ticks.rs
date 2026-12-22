//! The Cargo features ticked for each crate, kept beside the settings in a file of its own for each crate, so that a
//! crate has them whether it is opened by itself or in its workspace.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aimer::ProviderHandle;
use refractor_base::settings::Settings;
use refractor_cargo::features::{FeatureIndex, PackageFeatures};
use serde::{Deserialize, Serialize};

use crate::session::{file_name_for, write_whole};
use crate::workspace::Workspace;

/// What is ticked of one crate.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrateFeatures {
    /// The folder of the crate.
    pub folder: String,
    /// The names of its features, without the name of the crate.
    pub features: Vec<String>,
}

impl CrateFeatures {
    /// The folder, beside the settings, that these files are kept in.
    pub const FOLDER: &'static str = "features";

    /// Writes what `ticked` has of the crate `package`, which `index` has read, into the folder of the settings
    /// `config`. A crate with nothing ticked has no file.
    pub fn save_in(
        config: &Path,
        index: &FeatureIndex,
        package: &PackageFeatures,
        ticked: &BTreeSet<String>,
    ) -> std::io::Result<()> {
        let Some(folder) = index.folder_of(package) else {
            return Ok(());
        };
        let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
        let file = config
            .join(Self::FOLDER)
            .join(file_name_for(&folder));
        let features = package.ticked(ticked);
        if features.is_empty() {
            return match std::fs::remove_file(file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let kept = Self {
            folder: folder.to_string_lossy().into_owned(),
            features: features
                .into_iter()
                .map(str::to_owned)
                .collect(),
        };
        write_whole(&file, &toml::to_string_pretty(&kept).expect("text is TOML"))
    }

    /// What is saved in `config` for the crates under `root`, as `cargo` is told of it, without what their manifests no
    /// longer declare.
    pub fn ticked_in(config: &Path, root: &Path, index: &FeatureIndex) -> BTreeSet<String> {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut ticked = BTreeSet::new();
        let files = std::fs::read_dir(config.join(Self::FOLDER))
            .into_iter()
            .flatten()
            .flatten();
        for file in files {
            let Some(kept) = std::fs::read_to_string(file.path())
                .ok()
                .and_then(|text| toml::from_str::<Self>(&text).ok())
            else {
                continue;
            };
            let manifest = PathBuf::from(&kept.folder).join("Cargo.toml");
            // A folder that is no longer a crate is not to be taken for the one above it.
            if !manifest.starts_with(&root) || !manifest.is_file() {
                continue;
            }
            if let Some(package) = index.of_file(&root, &manifest) {
                let declared = kept
                    .features
                    .iter()
                    .filter(|name| package.declares(name));
                ticked.extend(declared.map(|name| package.spec(name)));
            }
        }
        ticked
    }

    /// Saves what `ticked` has of `package` for this user. Does nothing where there is no place for the settings.
    pub fn save(
        index: &FeatureIndex,
        package: &PackageFeatures,
        ticked: &BTreeSet<String>,
    ) -> std::io::Result<()> {
        match Settings::file()
            .as_deref()
            .and_then(Path::parent)
        {
            Some(config) => Self::save_in(config, index, package, ticked),
            None => Ok(()),
        }
    }

    /// Has the language server of `store` check the crates of its folder with what was saved for them. Not to be called
    /// inside an update of the workspace, which the language server touches when what it is asked changes.
    pub fn restore_from_disk(store: &ProviderHandle<Workspace>) {
        let Some(settings) = Settings::file() else {
            return;
        };
        let Some(config) = settings.parent() else {
            return;
        };
        let (root, index, lsp) = {
            let space = store.read();
            (space.root.clone(), space.feature_index(), space.lsp())
        };
        let ticked = Self::ticked_in(config, &root, &index);
        if !ticked.is_empty() {
            lsp.set_features(ticked);
        }
    }
}

#[cfg(test)]
#[path = "tests/feature_ticks.rs"]
mod tests;
