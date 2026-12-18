//! What the file tree leaves out and what it writes after a name: the files git ignores are hidden until they are asked for, and a
//! folder that holds a crate of another name than its own is followed by the name of the crate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use refractor_base::tree;

use super::Workspace;

impl Workspace {
    /// Whether the tree shows the files git ignores. They are hidden until asked for, as a build folder of thousands of files is no
    /// part of what is worked on.
    pub fn show_ignored(&self) -> bool {
        self.show_ignored
    }

    /// Shows the ignored files in the tree, or hides them; reads the folders that are open again if that changes what is shown.
    pub fn set_show_ignored(&mut self, show: bool) {
        if self.show_ignored != show {
            self.show_ignored = show;
            self.refresh();
        }
    }

    /// Shows the ignored files if they are hidden, and hides them if they are shown.
    pub fn toggle_show_ignored(&mut self) {
        self.set_show_ignored(!self.show_ignored);
    }

    /// The name of the crate in the folder `path` of the tree, if the folder is named otherwise. `None` for a folder with no crate, a
    /// crate named as its folder, and anything that is not a folder of the tree.
    pub fn crate_name_of(&self, path: &Path) -> Option<Rc<str>> {
        self.crate_names.get(path).cloned()
    }

    /// The rows of the tree for the folders in `expanded`, without the ignored entries unless they are shown.
    pub(super) fn read_rows(&self) -> Vec<tree::Row> {
        if self.show_ignored {
            tree::rows(&self.root, &self.expanded)
        } else {
            // Git lists a folder it ignores by itself and not what is inside it, and a hidden folder is not read, so each entry is
            // one look at the status and no walk up from it.
            tree::rows_without(&self.root, &self.expanded, |path| {
                self.status.is_ignored(path)
            })
        }
    }

    /// The crate names to write after the folders among `rows`. Each folder is one failed read where it holds no `Cargo.toml`,
    /// and this is made with the rows and not each time they are drawn.
    pub(super) fn read_crate_names(rows: &[tree::Row]) -> HashMap<PathBuf, Rc<str>> {
        rows.iter()
            .filter(|row| row.is_dir)
            .filter_map(|row| {
                let name = refractor_cargo::package::package_name_in(&row.path)?;
                (name != row.name).then(|| (row.path.clone(), Rc::from(name)))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "../tests/workspace/ignored.rs"]
mod tests;
