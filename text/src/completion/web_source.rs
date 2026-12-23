//! The names of classes and ids as what completes a word: in the `class` and the `id` of a page those that its styles have, and in a
//! selector those that the pages have. The language server knows one file at a time, and is asked for the rest.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use aimer::input::TextEditingController;
use aimer::input::input::TextSnapshot;
use refractor_base::language::Language;
use refractor_lsp::{Answer, Edit, Item, ItemKind, ResolvedItem};

use super::completer::Source;
use super::web_names::{Pages, WebIndex, WebNames, escaped};
use crate::syntax::{HtmlPlace, SyntaxHighlighter};

/// The attribute whose value a place is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AttributeValue {
    /// Its name, in small letters.
    pub name: String,
    /// The byte its value starts at, after the quote.
    pub start: usize,
}

impl AttributeValue {
    /// How far back the start of the value is looked for.
    const LOOKBACK: usize = 2048;

    /// The attribute of a tag of `text`, a page, in whose quotes the byte `at` is.
    pub fn at(text: &TextSnapshot, at: usize) -> Option<Self> {
        let (from, before) = before(text, at, Self::LOOKBACK);
        let quote = before.rfind(['"', '\''])?;
        let head = before[..quote]
            .trim_end()
            .strip_suffix('=')?
            .trim_end();
        let name = head
            .rsplit(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '/'))
            .next()
            .filter(|name| !name.is_empty())?;
        // An attribute is in a tag.
        head[..head.len() - name.len()].rfind('<')?;
        Some(Self {
            name: name.to_ascii_lowercase(),
            start: from + quote + 1,
        })
    }
}

/// The at most `most` bytes of `text` before `at`, and where they start.
fn before(text: &TextSnapshot, at: usize, most: usize) -> (usize, String) {
    let mut from = at.saturating_sub(most);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    (from, text.slice(from..at).into_owned())
}

/// Which names are wanted at a place, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wanted {
    ids: bool,
    /// Whether it is in a selector, where the names are those that pages have, and not in a page's markup.
    selector: bool,
    /// The byte the name being typed starts at.
    start: usize,
}

impl Wanted {
    /// How far back the start of a selector is looked for.
    const LOOKBACK: usize = 1024;

    /// What is wanted at `caret` in `text`, which is in `language` and has the parse `syntax`.
    fn at(
        text: &TextSnapshot,
        caret: usize,
        language: Language,
        syntax: Option<&SyntaxHighlighter>,
    ) -> Option<Self> {
        if language != Language::Html {
            return Self::in_selector(text, caret);
        }
        let place = syntax.map_or(HtmlPlace::Markup, |syntax| {
            syntax.html_place(text, caret.saturating_sub(1)..caret)
        });
        match place {
            HtmlPlace::Style => Self::in_selector(text, caret),
            HtmlPlace::Script | HtmlPlace::Comment => None,
            HtmlPlace::Markup => {
                let value = AttributeValue::at(text, caret)?;
                let ids = match value.name.as_str() {
                    "class" => false,
                    "id" => true,
                    _ => return None,
                };
                let typed = text.slice(value.start..caret);
                let name = typed.rfind(char::is_whitespace).map_or(0, |at| {
                    at + typed[at..].chars().next().map_or(1, char::len_utf8)
                });
                Some(Self {
                    ids,
                    selector: false,
                    start: value.start + name,
                })
            }
        }
    }

    /// The name of a class or an id in a selector: after a `.` or a `#` that is not in the value of a property.
    fn in_selector(text: &TextSnapshot, caret: usize) -> Option<Self> {
        let (from, before) = before(text, caret, Self::LOOKBACK);
        let head = before.trim_end_matches(|c: char| {
            c.is_alphanumeric() || matches!(c, '-' | '_' | '\\') || !c.is_ascii()
        });
        let ids = match head.chars().next_back()? {
            '.' => false,
            '#' => true,
            _ => return None,
        };
        if head.rfind("/*") > head.rfind("*/") {
            return None;
        }
        let statement = head
            .rsplit(['{', '}', ';'])
            .next()
            .unwrap_or(head);
        // The name of a pseudo-class is right after its colon, and a value is a blank, a color or a number.
        let has_value = statement
            .match_indices(':')
            .any(|(at, _)| {
                !statement[at + 1..].starts_with(|c: char| c.is_alphabetic() || matches!(c, ':' | '-'))
            });
        let in_address = statement
            .rfind("url(")
            .is_some_and(|at| !statement[at..].contains(')'));
        let at_rule = statement.trim_start().starts_with('@');
        (!has_value && !in_address && !at_rule).then_some(Self {
            ids,
            selector: true,
            start: from + head.len(),
        })
    }

    /// The items for `names`, for the caret at `caret`.
    fn items(&self, names: &WebNames, caret: usize) -> Vec<Item> {
        let (names, kind, mark) = match self.ids {
            true => (&names.ids, ItemKind::StyleId, "#"),
            false => (&names.classes, ItemKind::StyleClass, "."),
        };
        names
            .iter()
            .filter_map(|name| {
                let (label, text) = match self.selector {
                    true => {
                        let text = escaped(name)?;
                        (format!("{mark}{text}"), text)
                    }
                    false => (name.clone(), name.clone()),
                };
                Some(Item {
                    label,
                    kind,
                    detail: None,
                    label_detail: None,
                    // Before what the server says of the same letters.
                    sort: format!(" {name}"),
                    filter: text.clone(),
                    edit: Edit {
                        range: Some(self.start..caret),
                        text,
                        extra: Vec::new(),
                        caret: None,
                    },
                    resolve: None,
                    documentation: None,
                    doc_resolve: None,
                    deprecated: false,
                })
            })
            .collect()
    }
}

/// What completes a word of a page or a stylesheet: the names of classes and ids, and what the server says.
pub struct WebSource {
    path: PathBuf,
    language: Language,
    controller: TextEditingController,
    syntax: Option<SyntaxHighlighter>,
    index: Arc<Mutex<WebIndex>>,
    server: Option<Rc<dyn Source>>,
}

impl WebSource {
    /// The source for the file `path` of the site at `root`, which is in `language`. `list_pages` lists the pages of the site, on
    /// a thread that nothing waits on.
    pub fn new(
        root: PathBuf,
        path: PathBuf,
        language: Language,
        controller: TextEditingController,
        syntax: Option<SyntaxHighlighter>,
        list_pages: Pages,
        server: Option<Rc<dyn Source>>,
    ) -> Rc<dyn Source> {
        Rc::new(Self {
            path,
            language,
            controller,
            syntax,
            index: Arc::new(Mutex::new(WebIndex::new(root, list_pages))),
            server,
        })
    }

    /// `names` with what the server said, `answer`, without what it has of them too.
    fn joined(names: Vec<Item>, answer: Option<Answer>) -> Option<Answer> {
        if names.is_empty() {
            return answer;
        }
        // A server that could not say may be able to for the next letter.
        let (theirs, incomplete) =
            answer.map_or((Vec::new(), true), |answer| (answer.items, answer.incomplete));
        let mut items = names;
        let ours: std::collections::HashSet<String> =
            items.iter().map(|item| item.label.clone()).collect();
        items.extend(
            theirs
                .into_iter()
                .filter(|item| !ours.contains(&item.label)),
        );
        Some(Answer { items, incomplete })
    }

    fn ask_server(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        match &self.server {
            Some(server) => server.request(done),
            None => done(None),
        }
    }
}

impl Source for WebSource {
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        let (text, caret) = (
            self.controller.snapshot(),
            self.controller.value().selection().range().end,
        );
        let Some(wanted) = Wanted::at(&text, caret, self.language, self.syntax.as_ref()) else {
            self.ask_server(done);
            return;
        };
        let (index, path, language) = (Arc::clone(&self.index), self.path.clone(), self.language);
        let selector = wanted.selector;
        let look = move || {
            // What another look left half done is only a cache.
            let mut index = index.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match (language, selector) {
                (Language::Html, true) => {
                    super::web_names::WebFile::of_page(&text.slice(0..text.len())).used
                }
                (Language::Html, false) => index.defined_for(&path, &text.slice(0..text.len())),
                _ => index.used_with(&path),
            }
        };
        let Some(venus) = aimer::Venus::current() else {
            let items = wanted.items(&look(), caret);
            self.ask_server(Box::new(move |answer| done(Self::joined(items, answer))));
            return;
        };
        // The files are read while the server thinks, and what comes last is what the answer waits for.
        let looking = venus.spawn_blocking(look);
        self.ask_server(Box::new(move |answer| {
            venus.spawn(async move {
                let items = wanted.items(&looking.await, caret);
                done(Self::joined(items, answer));
            });
        }));
    }

    fn later(&self, more: Box<dyn FnOnce()>) {
        if let Some(server) = &self.server {
            server.later(more);
        }
    }

    fn resolve(&self, item: &Item, done: Box<dyn FnOnce(Option<ResolvedItem>)>) {
        match &self.server {
            Some(server) => server.resolve(item, done),
            None => done(None),
        }
    }
}

#[cfg(test)]
#[path = "../tests/completion/web_source.rs"]
mod tests;
