//! Which files of the workspace may be edited.

use std::path::{Component, Path, PathBuf};

use super::Workspace;

impl Workspace {
    /// The folder of the project that holds what is built, whose files are made again over any edit.
    const BUILD_FOLDER: &'static str = "target";

    /// Whether `path` is not a file of the project: it is outside the folder that is open, or in its `target` folder.
    /// With no folder open, nothing is.
    ///
    /// A file reached through a link is of the project if either the path as written or the file it leads to is in it.
    /// It asks the file system, so it is for when a file is opened and not for each frame.
    pub fn is_library_file(&self, path: &Path) -> bool {
        if !self.has_workspace {
            return false;
        }
        let built = |inside: &Path| inside.starts_with(Self::BUILD_FOLDER);
        if let Ok(inside) = without_dots(path).strip_prefix(&self.root) {
            return built(inside);
        }
        match (path.canonicalize(), self.root.canonicalize()) {
            (Ok(file), Ok(root)) => file.strip_prefix(root).map_or(true, built),
            _ => true,
        }
    }

    /// Lets the file in the tab `id` be edited, for as long as the tab is open.
    pub fn unlock(&mut self, id: u64) {
        if let Some(document) = self
            .documents
            .iter()
            .find(|document| document.id == id)
        {
            document.set_read_only(false);
            self.touch();
        }
    }

    /// Says again which of the open files may be edited, for another folder. One with unsaved changes is left as it is,
    /// so that they can be saved.
    pub(super) fn lock_library_files(&self) {
        for document in self
            .documents
            .iter()
            .filter(|document| !document.is_dirty())
        {
            document.set_read_only(self.is_library_file(&document.path));
        }
    }
}

/// `path` with its `.` and `..` taken out as written, so that `root/../other` is not taken to be in `root`.
fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            other => plain.push(other),
        }
    }
    plain
}

#[cfg(test)]
#[path = "../tests/workspace/read_only.rs"]
mod tests;
