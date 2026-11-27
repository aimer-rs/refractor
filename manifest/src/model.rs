//! The manifest of one document as it is asked about: the scan of its text, kept until the text changes, so that what is asked on every move of
//! the pointer costs a lookup and not a read of the file.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aimer::input::input::TextSnapshot;

use super::check::{Hover, Problem, check_kind, hover_at};
use super::intel;
use super::scan::Scan;
use super::schema::{ManifestKind, Schema};

/// The most bytes of a manifest that are read: a file past it is not one that anyone writes by hand.
pub const MAX_BYTES: usize = 512 * 1024;

/// What was read of a text, and the text it is the reading of.
pub struct Manifest {
    kind: Cell<ManifestKind>,
    dir: RefCell<Option<PathBuf>>,
    last: RefCell<Option<(TextSnapshot, Rc<Scan>)>>,
    last_inlays: RefCell<Option<(TextSnapshot, Rc<[(usize, String)]>)>>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            kind: Cell::new(ManifestKind::Cargo),
            dir: RefCell::new(None),
            last: RefCell::new(None),
            last_inlays: RefCell::new(None),
        }
    }
}

impl Manifest {
    /// Sets which manifest/config schema this reader validates and documents against.
    pub fn set_kind(&self, kind: ManifestKind) {
        if self.kind.replace(kind) != kind {
            *self.last_inlays.borrow_mut() = None;
        }
    }

    /// Sets the file path of the manifest so Cargo intelligence can resolve `Cargo.lock` and
    /// relative `path = "..."` dependencies.
    pub fn set_path(&self, path: &Path) {
        let dir = path.parent().map(Path::to_path_buf);
        let mut current = self.dir.borrow_mut();
        if *current != dir {
            *current = dir;
            *self.last_inlays.borrow_mut() = None;
        }
    }

    /// Which manifest/config schema is active.
    pub fn kind(&self) -> ManifestKind {
        self.kind.get()
    }

    /// The scan of `text`, which is the one kept where the text is the same; `None` for a text that is too large.
    pub fn scan(&self, text: &TextSnapshot) -> Option<Rc<Scan>> {
        if text.len() > MAX_BYTES {
            return None;
        }
        if let Some((kept, scan)) = self.last.borrow().as_ref()
            && kept.ptr_eq(text)
        {
            return Some(Rc::clone(scan));
        }
        let whole = text.slice(0..text.len());
        let scan = Rc::new(Scan::of(&whole));
        *self.last.borrow_mut() = Some((text.clone(), Rc::clone(&scan)));
        Some(scan)
    }

    /// What is wrong in `text` (schema validation + Cargo dependency semantic checks).
    pub fn problems(&self, text: &TextSnapshot) -> Vec<Problem> {
        let Some(scan) = self.scan(text) else {
            return Vec::new();
        };
        let kind = self.kind.get();
        let mut out = check_kind(kind, &scan.entries);
        if kind == ManifestKind::Cargo {
            let dir = self.dir.borrow();
            out.extend(intel::check_dependencies(&scan.entries, dir.as_deref()));
        }
        out
    }

    /// The card for the key or dependency at the byte `at` of `text`.
    pub fn hover(&self, text: &TextSnapshot, at: usize) -> Option<Hover> {
        let scan = self.scan(text)?;
        let kind = self.kind.get();
        if kind == ManifestKind::Cargo {
            let dir = self.dir.borrow();
            if let Some(card) = intel::hover_dependency(&scan.entries, at, dir.as_deref()) {
                return Some(card);
            }
        }
        hover_at(Schema::for_kind(kind), &scan.entries, at)
    }

    /// Resolved/latest version inlay hints for dependencies in a `Cargo.toml` manifest, cached
    /// per [`TextSnapshot`] so unchanged builds do zero disk I/O.
    pub fn inlays(&self, text: &TextSnapshot) -> Rc<[(usize, String)]> {
        if self.kind.get() != ManifestKind::Cargo {
            return Rc::from([]);
        }
        if let Some((kept, cached)) = self.last_inlays.borrow().as_ref()
            && kept.ptr_eq(text)
        {
            return Rc::clone(cached);
        }
        let Some(scan) = self.scan(text) else {
            return Rc::from([]);
        };
        let dir = self.dir.borrow();
        let computed: Rc<[(usize, String)]> =
            intel::dependency_inlays(&scan.entries, dir.as_deref()).into();
        *self.last_inlays.borrow_mut() = Some((text.clone(), Rc::clone(&computed)));
        computed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_is_kept_for_the_same_text_and_made_again_for_another() {
        let manifest = Manifest::default();
        let text = TextSnapshot::from_text("[package]\nname = \"a\"\n");
        let first = manifest.scan(&text).expect("read");
        assert!(Rc::ptr_eq(&first, &manifest.scan(&text).expect("read")));
        let edited = text.with_replaced(0..0, "# c\n");
        assert!(!Rc::ptr_eq(&first, &manifest.scan(&edited).expect("read")));

        let first_inlays = manifest.inlays(&text);
        assert!(Rc::ptr_eq(&first_inlays, &manifest.inlays(&text)));
        assert!(!Rc::ptr_eq(&first_inlays, &manifest.inlays(&edited)));
    }

    #[test]
    fn problems_and_cards_are_read_from_the_text() {
        let manifest = Manifest::default();
        let text = TextSnapshot::from_text("[package]\nnme = 1\n");
        let problems = manifest.problems(&text);
        assert_eq!(problems.len(), 1);
        assert_eq!(&"[package]\nnme = 1\n"[problems[0].span.clone()], "nme");
        assert!(
            manifest
                .hover(&text, 2)
                .expect("a card")
                .markdown
                .starts_with("**package**")
        );
        assert!(
            manifest.hover(&text, 11).is_none(),
            "an unknown key has no words"
        );
    }

    #[test]
    fn a_text_that_is_too_large_is_not_read() {
        let manifest = Manifest::default();
        let text = TextSnapshot::from_text(&"# x\n".repeat(MAX_BYTES / 4 + 1));
        assert!(manifest.scan(&text).is_none());
        assert!(manifest.problems(&text).is_empty());
    }
}
