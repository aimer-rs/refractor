//! Showing the place that a link of the app names: the line and the column of a file.

use std::io;
use std::rc::Rc;

use refractor_base::place::Place;

use super::Workspace;

impl Workspace {
    /// Opens the file of `place` and shows it, with the caret where it asks. The column counts characters as the tool that made the
    /// link does, so it is turned into a byte of the line here, from that one line and not the file. A line past the end is the last, and
    /// a column past the end of its line is its end, before the line break. `notify` is told of the document's changes, as for
    /// [`open`](Self::open).
    ///
    /// # Errors
    ///
    /// What [`open`](Self::open) says when the file cannot be opened.
    pub fn open_place(&mut self, place: &Place, notify: Rc<dyn Fn()>) -> io::Result<()> {
        self.open(&place.path, notify)?;
        let document = self
            .documents
            .iter()
            .find(|document| document.path == place.path)
            .expect("a file that was opened is open");
        let snapshot = document.controller.snapshot();
        let row = (place.line - 1).min(snapshot.line_count().saturating_sub(1));
        let range = snapshot.line_range(row);
        let text = snapshot.slice(range.clone());
        let line = text.strip_suffix('\n').unwrap_or(&text);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let at = range.start + Place::byte_column(line, place.column);
        document.show(at..at);
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/workspace/linked_place.rs"]
mod tests;
