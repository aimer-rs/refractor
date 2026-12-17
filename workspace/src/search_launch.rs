//! How something that is not the search, or Run Anything, asks for it to be opened, with what is typed in it.

use std::cell::RefCell;
use std::rc::Rc;

/// What the menu of the file tree, which is far from the layer that holds the search, asks it through. The layer sets what opens the
/// search each time it is built, and what asks calls [`SearchLauncher::launch`]. It is shared by the copies of the workspace.
#[derive(Default)]
pub struct SearchLauncher {
    open: RefCell<Option<Rc<dyn Fn(String)>>>,
}

impl SearchLauncher {
    /// Sets what opens the search with the query it is given typed in, in place of the one before.
    pub fn set(&self, open: Rc<dyn Fn(String)>) {
        *self.open.borrow_mut() = Some(open);
    }

    /// Opens the search with `query` typed in. Whether there was something to open it: nothing is, in a window that has no editor.
    pub fn launch(&self, query: String) -> bool {
        // Cloned out of the cell first: what opens the search may set another, or launch.
        let open = self.open.borrow().clone();
        match open {
            Some(open) => {
                open(query);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
#[path = "tests/search_launch.rs"]
mod tests;
