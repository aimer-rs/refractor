//! The package that a file is in, and where its build script writes, read from the disk as Cargo leaves it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The package that a file is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// The folder of its `Cargo.toml`, which `CARGO_MANIFEST_DIR` is.
    pub folder: PathBuf,
    pub name: String,
}

impl Package {
    /// The package of `file`: of the nearest `Cargo.toml` above it that has one.
    pub fn of(file: &Path) -> Option<Self> {
        file.ancestors().skip(1).find_map(|folder| {
            let manifest = std::fs::read_to_string(folder.join("Cargo.toml")).ok()?;
            Some(Self {
                name: name_in(&manifest)?.to_owned(),
                folder: folder.to_path_buf(),
            })
        })
    }

    /// What `OUT_DIR` was when the build script of the package ran last, in the target folder `target`, or in the one
    /// above the package where none is given. None where it has not run.
    pub fn out_dir(&self, target: Option<&Path>) -> Option<PathBuf> {
        let target = match target {
            Some(target) => target.to_path_buf(),
            // That of the workspace, which is above its packages.
            None => self
                .folder
                .ancestors()
                .map(|folder| folder.join("target"))
                .find(|target| target.is_dir())?,
        };
        // A profile has its own `build`, and so has a profile of a target that is cross compiled for.
        folders_in(&target)
            .flat_map(|folder| {
                let mut builds: Vec<PathBuf> = folders_in(&folder)
                    .map(|profile| profile.join("build"))
                    .collect();
                builds.push(folder.join("build"));
                builds
            })
            .filter_map(|build| self.last_run(&build))
            .max_by_key(|(at, _)| *at)
            .map(|(_, out)| out)
    }

    /// The last run of the build script among those in the folder `build`: when it was, and what it wrote to.
    fn last_run(&self, build: &Path) -> Option<(SystemTime, PathBuf)> {
        let run = |unit: PathBuf, said: &str| {
            let at = std::fs::metadata(unit.join(said))
                .ok()?
                .modified()
                .ok()?;
            Some((at, unit.join("out")))
        };
        // `build/<name>/<hash>/run/stdout`, as Cargo lays it out now.
        let now = folders_in(&build.join(&self.name)).filter_map(|unit| run(unit, "run/stdout"));
        // `build/<name>-<hash>/output`, as it did.
        let before = folders_in(build)
            .filter(|unit| {
                unit.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.rsplit_once('-'))
                    .is_some_and(|(name, _)| name == self.name)
            })
            .filter_map(|unit| run(unit, "output"));
        now.chain(before).max_by_key(|(at, _)| *at)
    }
}

/// The folders in `folder`, none where it cannot be read.
fn folders_in(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
}

/// The name of the package of the manifest `text`. It is read by its lines, which a manifest that is being typed in
/// still has.
fn name_in(text: &str) -> Option<&str> {
    let mut in_package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line.starts_with("[package]");
        } else if in_package
            && let Some(value) = line.strip_prefix("name")
            && let Some(value) = value.trim_start().strip_prefix('=')
        {
            let value = value.trim_start();
            let quote = value
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\''))?;
            return value[1..].split(quote).next();
        }
    }
    None
}

#[cfg(test)]
#[path = "../tests/completion/package.rs"]
mod tests;
