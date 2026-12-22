//! The manifest of a folder as the source of the items that complete a word: what the schema says could be written at the caret,
//! and the crates there are to depend on.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use aimer::Venus;
use aimer::input::TextEditingController;

use super::complete::{Candidate, Place, complete};
use super::intel;
use super::registry::{self, Search};
use super::scan::Scan;
use super::schema::{ManifestKind, Schema};
use refractor_lsp::{Answer, Edit, Item, ItemKind};
use refractor_text::completion::Source;

/// The items for the caret of one manifest or Rust config file.
pub struct ManifestSource {
    kind: ManifestKind,
    dir: Option<PathBuf>,
    controller: TextEditingController,
    search: Search,
    /// Counts the requests, so that a search that waits can tell that another word was typed.
    asked: Rc<Cell<u64>>,
}

impl ManifestSource {
    /// How long a name has to be left as it is typed before crates.io is asked for it.
    const SEARCH_DELAY: Duration = Duration::from_millis(250);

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
            search: registry::cargo_search,
            asked: Rc::default(),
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
            search: registry::cargo_search,
            asked: Rc::default(),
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
        let incomplete = found.incomplete;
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
        Some(Answer { items, incomplete })
    }

    /// The name of a dependency that is typed at the caret, if crates.io has yet to be asked for it.
    fn unsearched(&self) -> Option<String> {
        let snapshot = self.controller.snapshot();
        if self.kind != ManifestKind::Cargo || snapshot.len() > Self::MAX_BYTES {
            return None;
        }
        let caret = self.controller.value().selection().focus();
        let text = snapshot.slice(0..snapshot.len());
        let typed = intel::name_being_typed(&text, &Scan::of(&text).entries, caret)?;
        (registry::can_search(typed) && !registry::was_searched(typed)).then(|| typed.to_owned())
    }
}

fn item(candidate: Candidate, kind: ItemKind) -> Item {
    Item {
        sort: candidate
            .sort
            .unwrap_or_else(|| candidate.label.clone()),
        filter: candidate
            .filter
            .unwrap_or_else(|| candidate.label.clone()),
        label: candidate.label,
        kind: candidate.kind.unwrap_or(kind),
        detail: Some(candidate.detail).filter(|detail| !detail.is_empty()),
        label_detail: None,
        edit: Edit {
            range: None,
            text: candidate.insert,
            extra: Vec::new(),
            caret: candidate.caret,
        },
        resolve: None,
        documentation: None,
        doc_resolve: None,
        deprecated: false,
    }
}

impl Source for ManifestSource {
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        self.asked.set(self.asked.get() + 1);
        done(self.answer());
    }

    fn later(&self, more: Box<dyn FnOnce()>) {
        let (Some(venus), Some(query)) = (Venus::current(), self.unsearched()) else {
            return;
        };
        let (asked, now, search) = (Rc::clone(&self.asked), self.asked.get(), self.search);
        let waited = venus.sleep(Self::SEARCH_DELAY);
        let runner = venus.clone();
        venus.spawn(async move {
            // A runtime that has no timers answers at once, which is a moment of no length.
            let _ = waited.await;
            if asked.get() != now {
                return;
            }
            let word = query.clone();
            if let Some(output) = runner
                .spawn_blocking(move || search(&word))
                .await
            {
                registry::remember(&query, &output);
                more();
            }
        });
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
                search: |_| None,
                asked: Rc::default(),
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
        assert_eq!(
            (edition.edit.text.as_str(), edition.edit.caret),
            ("edition = \"\"", Some(11))
        );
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

    /// Runs what the source has put on the runtime until it is done.
    fn finish(venus: &Rc<aimer::Venus>) {
        while venus.task_count() > 0 {
            venus.run_microtasks();
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_name_that_is_typed_is_searched_for_and_what_is_found_is_offered_when_asked_again() {
        static SEARCHES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        let venus = aimer::Venus::new();
        venus.install();
        let (controller, mut source) = source("[dependencies]\nzz-nowh");
        source.search = |query| {
            SEARCHES
                .lock()
                .expect("not poisoned")
                .push(query.to_owned());
            Some("zz-nowhere = \"2.1.0\"    # Not a crate\n".to_owned())
        };
        controller.select_bytes(controller.value().len(), controller.value().len());
        let has = |source: &ManifestSource| {
            source.answer().is_some_and(|answer| {
                answer
                    .items
                    .iter()
                    .any(|item| item.edit.text == "zz-nowhere = \"2.1.0\"")
            })
        };
        assert!(!has(&source), "not before it is searched for");
        // Two words, one after the other, before the first was waited for: the last is the one searched for.
        let heard = Rc::new(Cell::new(0));
        for _ in 0..2 {
            source.request(Box::new(|_| {}));
            let heard = Rc::clone(&heard);
            source.later(Box::new(move || heard.set(heard.get() + 1)));
        }
        finish(&venus);
        assert_eq!(heard.get(), 1);
        assert_eq!(*SEARCHES.lock().expect("not poisoned"), ["zz-nowh"]);
        assert!(has(&source));
        assert!(
            source.answer().expect("offered").incomplete,
            "more of the name finds others"
        );
        // What was searched for is not searched for again.
        source.request(Box::new(|_| {}));
        source.later(Box::new(|| panic!("there is no more")));
        finish(&venus);
        let _ = aimer::Venus::uninstall();
    }

    #[test]
    fn nothing_is_searched_for_but_the_name_of_a_dependency() {
        let venus = aimer::Venus::new();
        venus.install();
        for text in [
            "[package]\nna",
            "[dependencies]\nserde = \"1",
            "[dependencies]\nserde = { fea",
            "[dependencies]\n# serde",
            "[dependencies]\ns",
            "[dependencies.serde]\nver",
            "",
        ] {
            let (controller, mut source) = source(text);
            source.search = |query| panic!("searched for {query}");
            controller.select_bytes(text.len(), text.len());
            source.later(Box::new(|| panic!("there is no more")));
            finish(&venus);
            assert_eq!(venus.task_count(), 0, "{text:?}");
        }
        let _ = aimer::Venus::uninstall();
    }
}
