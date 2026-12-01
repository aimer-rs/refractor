//! The manifest of a folder as the source of the items that complete a word: what the schema says could be written at the caret.

use std::path::PathBuf;
use std::rc::Rc;

use aimer::input::TextEditingController;

use super::complete::{Candidate, Place, complete};
use super::intel;
use super::scan::Scan;
use super::schema::{ManifestKind, Schema};
use refractor_text::completion::Source;
use refractor_lsp::{Answer, Edit, Item, ItemKind};

/// The items for the caret of one manifest or Rust config file.
pub struct ManifestSource {
    kind: ManifestKind,
    dir: Option<PathBuf>,
    controller: TextEditingController,
}

impl ManifestSource {
    /// The most bytes of a manifest that are read to answer: a file past it is not one that anyone writes by hand.
    pub const MAX_BYTES: usize = 512 * 1024;

    pub fn new(controller: TextEditingController) -> Rc<dyn Source> {
        Self::for_kind(ManifestKind::Cargo, controller)
    }

    pub fn for_kind(kind: ManifestKind, controller: TextEditingController) -> Rc<dyn Source> {
        Rc::new(Self {
            kind,
            dir: None,
            controller,
        })
    }

    pub fn for_file(
        kind: ManifestKind,
        path: PathBuf,
        controller: TextEditingController,
    ) -> Rc<dyn Source> {
        Rc::new(Self {
            kind,
            dir: path.parent().map(std::path::Path::to_path_buf),
            controller,
        })
    }

    /// What could be put at the caret now; `None` where there is nothing.
    pub fn answer(&self) -> Option<Answer> {
        let snapshot = self.controller.snapshot();
        if snapshot.len() > Self::MAX_BYTES {
            return None;
        }
        let caret = self.controller.value().selection().focus();
        let text = snapshot.slice(0..snapshot.len());
        let scan = Scan::of(&text);
        let found = if self.kind == ManifestKind::Cargo {
            intel::complete_dependency(&text, &scan.entries, caret, self.dir.as_deref())
                .or_else(|| complete(Schema::for_kind(self.kind), &text, &scan.entries, caret))
        } else {
            complete(Schema::for_kind(self.kind), &text, &scan.entries, caret)
        }?;
        let kind = match found.place {
            Place::Table => ItemKind::Module,
            Place::Key => ItemKind::Property,
            Place::Value => ItemKind::Value,
        };
        let items = found
            .items
            .into_iter()
            .map(|candidate| item(candidate, kind))
            .collect();
        Some(Answer {
            items,
            incomplete: false,
        })
    }
}

fn item(candidate: Candidate, kind: ItemKind) -> Item {
    Item {
        sort: candidate.label.clone(),
        filter: candidate.label.clone(),
        label: candidate.label,
        kind,
        detail: Some(candidate.detail).filter(|detail| !detail.is_empty()),
        label_detail: None,
        edit: Edit {
            range: None,
            text: candidate.insert,
            extra: Vec::new(),
        },
        resolve: None,
        documentation: None,
        doc_resolve: None,
        deprecated: false,
    }
}

impl Source for ManifestSource {
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        done(self.answer());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn source(text: &str) -> (TextEditingController, ManifestSource) {
        let controller = TextEditingController::with_str(text);
        (
            controller.clone(),
            ManifestSource {
                kind: ManifestKind::Cargo,
                dir: None,
                controller,
            },
        )
    }

    #[test]
    fn the_items_are_those_of_the_schema_at_the_caret() {
        let (_, source) = source("[package]\nname = \"a\"\ned");
        let answer = source.answer().expect("offered");
        let edition = answer
            .items
            .iter()
            .find(|item| item.label == "edition")
            .expect("edition");
        assert_eq!(edition.kind, ItemKind::Property);
        assert_eq!(edition.edit.text, "edition");
        assert!(
            answer
                .items
                .iter()
                .all(|item| item.label != "name")
        );
        assert!(!answer.incomplete);
    }

    #[test]
    fn the_request_is_answered_at_once_and_a_value_is_put_with_its_quotes() {
        let (_, source) = source("[profile.release]\nopt-level = ");
        let heard = Rc::new(Cell::new(false));
        let seen = Rc::clone(&heard);
        source.request(Box::new(move |answer| {
            let answer = answer.expect("offered");
            let s = answer
                .items
                .iter()
                .find(|item| item.label == "s")
                .expect("s");
            assert_eq!(s.edit.text, "\"s\"");
            seen.set(true);
        }));
        assert!(heard.get());
    }

    #[test]
    fn a_manifest_that_is_too_large_is_not_read() {
        let (_, source) = source(&"# x\n".repeat(ManifestSource::MAX_BYTES / 4 + 1));
        assert!(source.answer().is_none());
    }
}
