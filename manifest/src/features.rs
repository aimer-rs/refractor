//! The Cargo features of the package a file is in, for choosing which of them the code is checked
//! with.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use toml::{Table, Value};

/// Whether a feature is on, as far as its manifest and what was ticked say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeatureState {
    Off,
    /// The user ticked it.
    Ticked,
    /// The default features turn it on, so it cannot be turned off by itself.
    ByDefault,
    /// The ticked feature of this name turns it on.
    By(String),
}

/// The features one package declares, and which others each of them turns on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageFeatures {
    package: String,
    table: BTreeMap<String, Vec<String>>,
}

impl PackageFeatures {
    /// The feature that is on unless the user of the package says otherwise.
    const DEFAULT: &'static str = "default";

    /// Reads the text of a manifest. `None` if it is not one of a package.
    pub fn parse(manifest: &str) -> Option<Self> {
        Self::of_table(&manifest.parse().ok()?)
    }

    fn of_table(manifest: &Table) -> Option<Self> {
        let package = manifest
            .get("package")?
            .get("name")?
            .as_str()?
            .to_owned();
        let mut table: BTreeMap<String, Vec<String>> = manifest
            .get("features")
            .and_then(Value::as_table)
            .into_iter()
            .flatten()
            .map(|(name, on)| {
                let on = on.as_array().into_iter().flatten();
                (
                    name.clone(),
                    on.filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                )
            })
            .collect();
        // An optional dependency is a feature of its name, unless a feature names it with `dep:`.
        let hidden: BTreeSet<String> = table
            .values()
            .flatten()
            .filter_map(|on| on.strip_prefix("dep:"))
            .map(str::to_owned)
            .collect();
        let targets = manifest.get("target").and_then(Value::as_table);
        let tables = std::iter::once(manifest).chain(
            targets
                .into_iter()
                .flatten()
                .filter_map(|(_, target)| target.as_table()),
        );
        for dependencies in tables.flat_map(|table| {
            ["dependencies", "build-dependencies"]
                .into_iter()
                .filter_map(|key| table.get(key)?.as_table())
        }) {
            for (name, dependency) in dependencies {
                if dependency
                    .get("optional")
                    .and_then(Value::as_bool)
                    == Some(true)
                    && !hidden.contains(name)
                {
                    table.entry(name.clone()).or_default();
                }
            }
        }
        Some(Self { package, table })
    }

    /// Whether the package has a feature `name`. Cargo refuses a check that asks for one it has not.
    pub fn declares(&self, name: &str) -> bool {
        self.table.contains_key(name)
    }

    /// How `cargo` is told of the feature `name` of this package, such as `refractor-lsp/test-util`.
    pub fn spec(&self, name: &str) -> String {
        format!("{}/{name}", self.package)
    }

    /// The names of the features of this package that `ticked` has, each as [`Self::spec`] writes them.
    pub fn ticked<'a>(&self, ticked: &'a BTreeSet<String>) -> Vec<&'a str> {
        ticked
            .iter()
            .filter_map(|spec| spec.split_once('/'))
            .filter(|(package, _)| *package == self.package)
            .map(|(_, name)| name)
            .collect()
    }

    /// Whether `name` is on, when the features of `ticked`, each as [`Self::spec`] writes them, are
    /// asked for. What another package asks of this one is not known here.
    pub fn state(&self, name: &str, ticked: &BTreeSet<String>) -> FeatureState {
        if self.turns_on(Self::DEFAULT, name) {
            return FeatureState::ByDefault;
        }
        if ticked.contains(&self.spec(name)) {
            return FeatureState::Ticked;
        }
        let prefix = format!("{}/", self.package);
        ticked
            .iter()
            .filter_map(|spec| spec.strip_prefix(&prefix))
            .find(|other| self.turns_on(other, name))
            .map_or(FeatureState::Off, |other| {
                FeatureState::By(other.to_owned())
            })
    }

    /// Whether asking for `from` asks for `name`, directly or through others, or `from` is `name`.
    fn turns_on(&self, from: &str, name: &str) -> bool {
        let mut seen = BTreeSet::new();
        let mut left = vec![from];
        while let Some(feature) = left.pop() {
            let Some(on) = self.table.get(feature) else {
                continue;
            };
            if feature == name {
                return true;
            }
            if seen.insert(feature) {
                left.extend(on.iter().map(String::as_str));
            }
        }
        false
    }
}

/// The features of the packages of a folder, read once for each file until [`Self::clear`], so that
/// drawing a line does not read a manifest.
#[derive(Default)]
pub struct FeatureIndex {
    files: RefCell<HashMap<PathBuf, Option<Rc<PackageFeatures>>>>,
    /// The folder `files` was read for.
    root: RefCell<PathBuf>,
    /// Where the manifest of each package that was read is, to read it again for [`Self::retain_declared`].
    manifests: RefCell<HashMap<String, PathBuf>>,
}

impl FeatureIndex {
    /// The name of the manifest.
    const MANIFEST: &'static str = "Cargo.toml";

    /// The features of the package that `file` is in, if a `cargo check` of the folder `root` can be
    /// asked for them.
    pub fn of_file(&self, root: &Path, file: &Path) -> Option<Rc<PackageFeatures>> {
        if *self.root.borrow() != root {
            self.clear();
            *self.root.borrow_mut() = root.to_path_buf();
        }
        if let Some(known) = self.files.borrow().get(file) {
            return known.clone();
        }
        let found = self.read(root, file);
        self.files
            .borrow_mut()
            .insert(file.to_path_buf(), found.clone());
        found
    }

    fn read(&self, root: &Path, file: &Path) -> Option<Rc<PackageFeatures>> {
        let top: Table = std::fs::read_to_string(root.join(Self::MANIFEST))
            .ok()?
            .parse()
            .ok()?;
        let folder = file
            .ancestors()
            .skip(1)
            .take_while(|folder| folder.starts_with(root))
            .find(|folder| folder.join(Self::MANIFEST).is_file())?;
        let manifest = folder.join(Self::MANIFEST);
        let table: Table = std::fs::read_to_string(&manifest)
            .ok()?
            .parse()
            .ok()?;
        // A package with a workspace of its own, or left out of this one, is not part of its check.
        let excluded = top
            .get("workspace")
            .and_then(|workspace| workspace.get("exclude"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|left_out| folder.starts_with(root.join(left_out)));
        if excluded || (folder != root && table.contains_key("workspace")) {
            return None;
        }
        let package = PackageFeatures::of_table(&table)?;
        self.manifests
            .borrow_mut()
            .insert(package.package.clone(), manifest);
        Some(Rc::new(package))
    }

    /// The folder of `package`, if it was read by [`Self::of_file`].
    pub fn folder_of(&self, package: &PackageFeatures) -> Option<PathBuf> {
        self.manifests
            .borrow()
            .get(&package.package)
            .and_then(|manifest| manifest.parent())
            .map(Path::to_path_buf)
    }

    /// Forgets what was read, for when a manifest has changed.
    pub fn clear(&self) {
        self.files.borrow_mut().clear();
    }

    /// Drops from `ticked` what the manifests, as they are on disk now, no longer declare.
    pub fn retain_declared(&self, ticked: &mut BTreeSet<String>) {
        let manifests = self.manifests.borrow();
        ticked.retain(|spec| {
            spec.split_once('/')
                .is_some_and(|(package, name)| {
                    manifests
                        .get(package)
                        .and_then(|manifest| std::fs::read_to_string(manifest).ok())
                        .and_then(|text| PackageFeatures::parse(&text))
                        .is_some_and(|features| {
                            features.package == package && features.declares(name)
                        })
                })
        });
    }
}

#[cfg(test)]
#[path = "tests/features.rs"]
mod tests;
