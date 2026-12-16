//! Where the search is asked to look for the file that is shown.

use std::path::Path;

use refractor_search::Scope;

use super::Workspace;

impl Workspace {
    /// The folder of the file that is shown, if one is: where the search that is for the folder at hand is.
    pub fn active_directory(&self) -> Option<&Path> {
        self.active_document()?.path.parent()
    }

    /// What is typed in the search when it is opened for the folder of the file that is shown: its folder, `in:src/body `, or
    /// nothing when there is no file, or the file is at the root of the project, or outside it.
    pub fn search_query_for_active_directory(&self) -> String {
        self.active_directory()
            .map_or_else(String::new, |dir| Scope::query_in(&self.root, dir))
    }
}

#[cfg(test)]
#[path = "../tests/workspace/search_scope.rs"]
mod tests;
