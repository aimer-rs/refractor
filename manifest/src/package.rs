//! The name of the crate a folder holds, which the file tree writes after the name of the folder when the two differ.

use std::path::Path;

/// The `name` of the `[package]` of the manifest in `text`. `None` for text that is not TOML, a manifest with no `[package]`
/// (the root of a workspace, for one), and a name that is not text or is empty.
pub fn package_name(text: &str) -> Option<String> {
    let manifest = toml::from_str::<toml::Table>(text).ok()?;
    let name = manifest.get("package")?.get("name")?.as_str()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// The name of the crate in `folder`, read from its `Cargo.toml`. `None` where there is no manifest, it cannot be read, or it names
/// no package.
pub fn package_name_in(folder: &Path) -> Option<String> {
    package_name(&std::fs::read_to_string(folder.join("Cargo.toml")).ok()?)
}

#[cfg(test)]
#[path = "tests/package.rs"]
mod tests;
