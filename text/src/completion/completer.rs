//! Completion for one document: opens the menu as the text is typed, moves it with the keys, and puts the
//! chosen item in the text.
//!
//! The items come from the language server. It is asked when a word is begun, or after a `.` or a `::`, and
//! not again as the word grows: the answer is kept, and narrowed by each letter typed, which costs the items that
//! are left and not a trip to the server. Where the server cannot be asked, the keywords of the language are what
//! is offered.

use super::call::{Brackets, Call};
use super::generics::Generics;
use super::keywords::rust_keywords;
use super::menu::{CompletionDoc, Menu, MenuCell};
use super::rank::rank;
use super::unstable::{self, UnstableStd};
use super::web_source::AttributeValue;
use super::word::{Word, WordRules, word_before_with};
use crate::syntax::{HtmlPlace, SyntaxHighlighter};
use aimer::events::element::NamedKey;
use aimer::input::input::TextSnapshot;
use aimer::input::{TextEditingController, TextEditingValue};
use aimer::time::Duration;
use refractor_base::language::Language;
use refractor_lsp::{Answer, Item, ItemKind, ResolvedItem};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::{Rc, Weak};

/// How long a server is given to answer before the keywords are shown in its place, until it does. The first answer
/// of a server that is still loading the project may be a long way off, and a menu that is not there for that long
/// looks as if there were none.
const STALL_AFTER: Duration = Duration::from_millis(250);

/// Where the items come from.
pub trait Source {
    /// Asks what could be put at the caret, and calls `done` with the items, or with none where it cannot say.
    /// `done` is not called if the answer is no longer wanted.
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>);

    /// Calls `more`, once, if asking again would give items that the request made last did not have, such as those of a
    /// search that takes longer. It is not to be called before this returns. The default has nothing more.
    fn later(&self, more: Box<dyn FnOnce()>) {
        let _ = more;
    }

    /// Asks for the resolved edits and documentation of `item`. `done` is called with them, or
    /// with none where they could not be had. The default has none to give.
    fn resolve(&self, item: &Item, done: Box<dyn FnOnce(Option<ResolvedItem>)>) {
        let _ = item;
        done(None);
    }
}

/// An answer that is kept, and narrowed as the word grows.
struct Cache {
    list: Rc<Vec<Item>>,
    /// Where the word it is an answer for starts.
    start: usize,
    /// The word as it was when the answer was asked for: it holds for any word that begins with it.
    requested: String,
    /// Whether the server says that more of the word would give other items, so that the answer holds for no
    /// other word.
    incomplete: bool,
    /// The items that fitted the last word, and the word: what a longer word is looked for in.
    view: Option<(String, Vec<u32>)>,
    /// Tells this answer from another, so that what is said of an item of one is not taken for an item of the other.
    serial: u64,
    /// Resolved edits and documentation of items that were asked for them, by index in `list`.
    resolved: HashMap<u32, ResolvedItem>,
}

pub struct Completer {
    language: Language,
    controller: TextEditingController,
    menu: Rc<MenuCell>,
    /// The value as it was when the menu was last worked out: a change of the caret alone leaves its
    /// text the same, and a change of the text does not. It is a value and not a snapshot because a
    /// short text makes its snapshot again for each copy of the value, so two snapshots of the same
    /// text are not the same object; `same_text` is a pointer or length check for a caret move.
    last: RefCell<TextEditingValue>,
    /// Set while an item is put in, so that the edit does not open the menu again.
    accepting: Cell<bool>,
    source: Option<Rc<dyn Source>>,
    /// The keywords, which are the same list every time, so that a menu of them shares it.
    keywords: Rc<Vec<Item>>,
    cache: RefCell<Option<Cache>>,
    /// Counts the answers that were kept.
    serials: Cell<u64>,
    /// Counts the times the menu has to be thought of again, so that an answer that comes after that is known to
    /// be for what is not there any more.
    generation: Cell<u64>,
    /// The label and text of the item to choose again, and the generation of the answer it is to be chosen in.
    moved_to: RefCell<Option<(u64, String, String)>>,
    /// The parse of the text, which says how a word is used. It is set once, where the document has one.
    syntax: OnceCell<SyntaxHighlighter>,
    me: Weak<Completer>,
}

impl Completer {
    pub fn new(
        language: Language,
        controller: TextEditingController,
        source: Option<Rc<dyn Source>>,
    ) -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Completer>| {
            let menu: Rc<MenuCell> = Rc::default();
            let picked = me.clone();
            menu.on_pick(Rc::new(move |number| {
                if let Some(completer) = picked.upgrade() {
                    completer.pick(number);
                }
            }));
            let dismissed = me.clone();
            menu.on_dismiss(Rc::new(move || {
                if let Some(completer) = dismissed.upgrade() {
                    completer.close();
                }
            }));
            let selected = me.clone();
            menu.on_select(Rc::new(move || {
                if let Some(completer) = selected.upgrade() {
                    completer.resolve_chosen();
                }
            }));
            Self {
                language,
                last: RefCell::new(controller.value()),
                controller,
                menu,
                accepting: Cell::new(false),
                // Markdown is prose and never completes; other languages complete when given a source.
                source: source.filter(|_| language != Language::Markdown),
                keywords: Rc::new(if language == Language::Rust {
                    rust_keywords()
                } else {
                    Vec::new()
                }),
                cache: RefCell::new(None),
                serials: Cell::new(0),
                generation: Cell::new(0),
                moved_to: RefCell::new(None),
                syntax: OnceCell::new(),
                me: me.clone(),
            }
        })
    }

    /// Gives the parse of the document's text, with which a generic type is completed with its angle brackets.
    /// The first that is given is kept.
    pub fn set_syntax(&self, syntax: SyntaxHighlighter) {
        let _ = self.syntax.set(syntax);
    }

    /// What a word and a comment are in the language of the document.
    fn rules(&self) -> WordRules {
        match self.language {
            Language::Toml => WordRules::TOML,
            Language::Rust => WordRules::RUST,
            Language::Html => WordRules::HTML,
            Language::Css | Language::Scss => WordRules::CSS,
            _ => WordRules {
                includes: false,
                ..WordRules::RUST
            },
        }
    }

    /// The menu, for what draws it.
    pub fn menu(&self) -> &Rc<MenuCell> {
        &self.menu
    }

    /// Shows or hides documentation for the selected completion item (driven by holding Alt/Option).
    pub fn set_show_docs(&self, show: bool) {
        self.menu.set_show_docs(show);
        if show && self.menu.is_open() {
            self.update_chosen_doc();
        }
    }

    /// Works out the menu again. Call it whenever the controller changes: the menu follows what was
    /// typed, and goes away when only the caret moved or a range is selected.
    pub fn refresh(&self) {
        // A language with nothing to offer reads nothing: not even the snapshot, which for a short
        // text is a copy of all of it.
        if self.source.is_none() && self.keywords.is_empty() {
            return;
        }
        let value = self.controller.value();
        let typed = !value.same_text(&self.last.borrow());
        *self.last.borrow_mut() = value.clone();
        let selection = value.selection().range();
        if !typed || self.accepting.get() || !selection.is_empty() {
            self.close();
            return;
        }
        let Some(word) = word_before_with(&value.snapshot(), selection.start, self.rules())
            .filter(Word::is_completable)
        else {
            self.close();
            return;
        };
        let (usable, incomplete) = match self.cache.borrow().as_ref() {
            Some(cache) => (
                cache.start == word.start && word.text.starts_with(&cache.requested),
                cache.incomplete,
            ),
            None => (false, false),
        };
        // What was answered for the word as it was holds for the word as it is, if it has only grown: it is shown
        // narrowed at once, and where the server says that its answer is cut short, it is asked again.
        if usable {
            self.show(&word.text);
        } else {
            // What was shown is for another word, and is not shown while the answer for this one is waited for.
            *self.cache.borrow_mut() = None;
            self.menu.set(None);
        }
        if !usable || incomplete {
            self.ask(word);
        }
    }

    /// Shuts the menu and forgets what was asked: the word is not one that is completed, or the caret left it.
    fn close(&self) {
        *self.cache.borrow_mut() = None;
        self.generation.set(self.generation.get() + 1);
        self.menu.set_doc(None);
        self.menu.set(None);
    }

    /// Where the items for `word` are to come from: the server, and the keywords where it cannot say.
    fn ask(&self, word: Word) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let Some(source) = &self.source else {
            self.show_keywords(&word);
            return;
        };
        let me = self.me.clone();
        // The keywords are shown if there is nothing by then. Where there is no runtime there is no moment, and
        // the server alone is waited for.
        if let Some(venus) = aimer::Venus::current() {
            let (waited, me, word) = (venus.sleep(STALL_AFTER), self.me.clone(), word.clone());
            venus.spawn(async move {
                // A runtime that has no timers answers at once, which is a moment of no length.
                let _ = waited.await;
                if let Some(me) = me.upgrade() {
                    me.stalled(generation, &word);
                }
            });
        }
        source.request(Box::new(move |answer| {
            if let Some(me) = me.upgrade() {
                me.arrived(generation, word, answer);
            }
        }));
        let me = self.me.clone();
        source.later(Box::new(move || {
            if let Some(me) = me.upgrade() {
                me.more(generation);
            }
        }));
    }

    /// The source has more to say than it did when it was asked at `generation`: it is asked again, if the word is still
    /// the one that is typed, and an item that was moved to stays the one that is chosen.
    fn more(&self, generation: u64) {
        if generation != self.generation.get() {
            return;
        }
        let selection = self.controller.value().selection().range();
        if !selection.is_empty() {
            return;
        }
        let Some(word) =
            word_before_with(&self.controller.snapshot(), selection.start, self.rules())
                .filter(Word::is_completable)
        else {
            return;
        };
        let moved_to = self.menu.with(|menu| {
            menu.filter(|menu| menu.selected() > 0)
                .map(|menu| (menu.chosen().label.clone(), menu.chosen().edit.text.clone()))
        });
        // Asking is the next generation, and its answer is what the item is looked for in.
        *self.moved_to.borrow_mut() = moved_to.map(|(label, text)| (generation + 1, label, text));
        self.ask(word);
    }

    /// Chooses again the item that was moved to before the answer of `generation` was asked for, if it has it.
    fn choose_again(&self, generation: u64) {
        let Some((wanted, label, text)) = self.moved_to.take() else {
            return;
        };
        if wanted == generation {
            self.menu.change(|menu| {
                if let Some(number) =
                    menu.position(|item| item.label == label && item.edit.text == text)
                {
                    menu.select(number);
                }
            });
            self.resolve_chosen();
        }
    }

    /// The server has not answered the request made for `word` at `generation` in the moment it was given: the
    /// keywords are shown, if the word is still the one that is typed and there is nothing shown for it.
    fn stalled(&self, generation: u64, word: &Word) {
        if generation == self.generation.get() && !self.menu.is_open() {
            self.show_keywords(word);
        }
    }

    /// The answer to the request made for `word` at `generation`.
    fn arrived(&self, generation: u64, word: Word, answer: Option<Answer>) {
        // The word has been typed on, or the caret has left it, and what is wanted is another answer.
        if generation != self.generation.get() {
            return;
        }
        let Some(answer) = answer else {
            self.show_keywords(&word);
            return;
        };
        let mut items = answer.items;
        let snapshot = self.controller.snapshot();
        items.retain_mut(|item| Self::begin_at(item, word.start, &snapshot));
        self.name_web_kinds(word.start, &snapshot, &mut items);
        // The server offers what a toolchain that is not nightly does not allow, and what the file has not asked for.
        if let Some(index) = unstable::installed() {
            self.without_unstable(index, word.start, &mut items);
        }
        if items.is_empty() {
            *self.cache.borrow_mut() = None;
            self.menu.set(None);
            return;
        }
        let start = word.start;
        self.serials.set(self.serials.get() + 1);
        *self.cache.borrow_mut() = Some(Cache {
            list: Rc::new(items),
            start,
            requested: word.text.clone(),
            incomplete: answer.incomplete,
            view: None,
            serial: self.serials.get(),
            resolved: HashMap::new(),
        });
        self.show(&word.text);
        self.choose_again(generation);
    }

    /// Gives `items`, for the word that starts at `start` of `text`, the kinds that HTML and CSS have and the protocol does not: the
    /// servers call the name of an element a property, that of an attribute a value, and a class a keyword.
    fn name_web_kinds(&self, start: usize, text: &TextSnapshot, items: &mut [Item]) {
        if !matches!(self.language, Language::Html | Language::Css | Language::Scss) {
            return;
        }
        for item in items.iter_mut() {
            if item.kind == ItemKind::Keyword && item.label.starts_with('.') {
                item.kind = ItemKind::StyleClass;
            }
        }
        if self.language != Language::Html {
            return;
        }
        let before = |back: usize| start.checked_sub(back).and_then(|at| text.byte_at(at));
        // The word is the name of an element after the `<` or the `</` of a tag, and that of an attribute in the tag but not in
        // the quotes of a value. What looks like either in a script or a style is not.
        let (place, from, to) = match (before(2), before(1)) {
            (_, Some(b'<')) => (start - 1, ItemKind::Property, ItemKind::Tag),
            (Some(b'<'), Some(b'/')) => (start - 2, ItemKind::Property, ItemKind::Tag),
            (_, Some(_)) if AttributeValue::at(text, start).is_none() => {
                (start - 1, ItemKind::Value, ItemKind::Attribute)
            }
            _ => return,
        };
        let is_markup = self.syntax.get().is_none_or(|syntax| {
            syntax.html_place(text, place..place + 1) == HtmlPlace::Markup
        });
        if is_markup {
            for item in items.iter_mut().filter(|item| item.kind == from) {
                item.kind = to;
            }
        }
    }

    /// Makes what `item` replaces of `text` begin at `start`, where the word does. Whether it could.
    ///
    /// A server may count a mark before the word as part of it, as the `:` of `:hover`, the `@` of `@media` and the `/` of `/div`.
    /// Where the item begins with what is there already, that is left as it is. Any other item that begins elsewhere, such as a
    /// postfix snippet that replaces the receiver before a `.`, cannot be looked for by the word, and is left out.
    fn begin_at(item: &mut Item, start: usize, text: &TextSnapshot) -> bool {
        /// The most bytes of such a mark.
        const LONGEST_MARK: usize = 8;
        let Some(range) = item.edit.range.clone() else {
            return true;
        };
        if range.start == start {
            return true;
        }
        if range.start > start || start - range.start > LONGEST_MARK {
            return false;
        }
        let mark = text.slice(range.start..start);
        let (Some(put), Some(filter)) = (
            item.edit.text.strip_prefix(mark.as_ref()),
            item.filter.strip_prefix(mark.as_ref()),
        ) else {
            return false;
        };
        (item.edit.text, item.filter) = (put.to_owned(), filter.to_owned());
        item.edit.caret = item
            .edit
            .caret
            .and_then(|at| at.checked_sub(mark.len()));
        item.edit.range = Some(start..range.end.max(start));
        true
    }

    /// Shows the items of the answer that is kept that fit `word`.
    fn show(&self, word: &str) {
        let menu = {
            let mut cache = self.cache.borrow_mut();
            let Some(cache) = cache.as_mut() else {
                return;
            };
            // A word that has grown fits what fitted it before and nothing else.
            let within = cache
                .view
                .as_ref()
                .filter(|(seen, _)| word.starts_with(seen.as_str()))
                .map(|(_, view)| view.as_slice());
            let mut view = rank(&cache.list, within, word, true);
            cache.view = Some((word.to_owned(), view.clone()));
            // The word as it is typed is not offered where it is all there is: there is nothing to add.
            if let [only] = view[..] {
                if self.changes_nothing(&cache.list[only as usize], word, cache.start) {
                    view.clear();
                }
            }
            Menu::new(Rc::clone(&cache.list), view, cache.start, word)
        };
        self.menu.set(menu);
        self.resolve_chosen();
    }

    /// Asks for the other edits of the item that is chosen, if it has some to give that are not had, so that they are
    /// there when it is put in: a moment after it is chosen, which is long before a key is pressed to put it in.
    /// When Shift is held (`show_docs`), also resolves or displays documentation for the chosen item.
    fn resolve_chosen(&self) {
        let Some((index, item)) = self
            .menu
            .with(|menu| menu.map(|menu| (menu.chosen_index(), menu.chosen().clone())))
        else {
            self.menu.set_doc(None);
            return;
        };
        let show_docs = self.menu.show_docs();
        if show_docs {
            self.update_chosen_doc();
            return;
        }
        let (Some(source), Some(_)) = (&self.source, &item.resolve) else {
            return;
        };
        let serial = match self.cache.borrow().as_ref() {
            Some(cache) if !cache.resolved.contains_key(&index) => cache.serial,
            _ => return,
        };
        self.request_resolve(source, serial, index, &item);
    }

    /// Updates the documentation state for the currently selected item, lazily resolving it from
    /// the language server if needed and not already cached.
    fn update_chosen_doc(&self) {
        let Some((index, item)) = self
            .menu
            .with(|menu| menu.map(|menu| (menu.chosen_index(), menu.chosen().clone())))
        else {
            self.menu.set_doc(None);
            return;
        };
        if let Some(doc) = &item.documentation {
            self.menu.set_doc(Some(CompletionDoc::Ready {
                detail: item.detail.clone(),
                markdown: Some(doc.clone()),
            }));
            // Still pre-resolve imports if needed.
            if let (Some(source), Some(_)) = (&self.source, &item.resolve)
                && let Some(serial) = self
                    .cache
                    .borrow()
                    .as_ref()
                    .filter(|cache| !cache.resolved.contains_key(&index))
                    .map(|cache| cache.serial)
            {
                self.request_resolve(source, serial, index, &item);
            }
            return;
        }
        if let Some(resolved) = self
            .cache
            .borrow()
            .as_ref()
            .and_then(|cache| cache.resolved.get(&index).cloned())
        {
            self.menu.set_doc(Some(CompletionDoc::Ready {
                detail: resolved.detail.or_else(|| item.detail.clone()),
                markdown: resolved.documentation,
            }));
            return;
        }
        if let Some(source) = &self.source
            && (item.resolve.is_some() || item.doc_resolve.is_some())
            && let Some(serial) = self
                .cache
                .borrow()
                .as_ref()
                .map(|cache| cache.serial)
        {
            self.menu.set_doc(Some(CompletionDoc::Loading));
            self.request_resolve(source, serial, index, &item);
        } else {
            self.menu.set_doc(Some(CompletionDoc::Ready {
                detail: item.detail.clone(),
                markdown: None,
            }));
        }
    }

    fn request_resolve(&self, source: &Rc<dyn Source>, serial: u64, index: u32, item: &Item) {
        let me = self.me.clone();
        source.resolve(
            item,
            Box::new(move |resolved| {
                if let Some(me) = me.upgrade() {
                    me.resolved(serial, index, resolved.unwrap_or_default());
                }
            }),
        );
    }

    /// The resolved edits and documentation of the item `index` of the answer `serial`, which is
    /// ignored if the word has been typed on since.
    fn resolved(&self, serial: u64, index: u32, resolved: ResolvedItem) {
        let updated = if let Some(cache) = self
            .cache
            .borrow_mut()
            .as_mut()
            .filter(|cache| cache.serial == serial)
        {
            cache.resolved.insert(index, resolved.clone());
            true
        } else {
            false
        };
        if updated
            && self.menu.show_docs()
            && let Some((chosen_index, item_detail)) = self
                .menu
                .with(|menu| menu.map(|menu| (menu.chosen_index(), menu.chosen().detail.clone())))
            && chosen_index == index
        {
            self.menu.set_doc(Some(CompletionDoc::Ready {
                detail: resolved.detail.or(item_detail),
                markdown: resolved.documentation,
            }));
        }
    }

    fn show_keywords(&self, word: &Word) {
        let mut view = rank(&self.keywords, None, &word.text, false);
        if let [only] = view[..] {
            if self.changes_nothing(&self.keywords[only as usize], &word.text, word.start) {
                view.clear();
            }
        }
        // Keywords are said of a word that is begun: after a `.` there is no keyword to say, and in a path none.
        let menu = if word.text.is_empty() || word.path {
            None
        } else {
            Menu::new(Rc::clone(&self.keywords), view, word.start, &word.text)
        };
        self.menu.set(menu);
    }

    /// Takes a key while the menu is showing: the arrows move in it, Return and Tab insert the item,
    /// Escape closes it. Answers whether the key was taken, which keeps it from the text.
    pub fn handle_key(&self, key: &NamedKey) -> bool {
        if !self.menu.is_open() {
            return false;
        }
        match key {
            NamedKey::ArrowDown => self.menu.step(true),
            NamedKey::ArrowUp => self.menu.step(false),
            NamedKey::PageDown => self.menu.page(true),
            NamedKey::PageUp => self.menu.page(false),
            NamedKey::Escape => self.close(),
            // Return takes the item that is chosen, also when it is the word that is typed whole and puts in nothing:
            // the menu was asked, so the key is its, and the text does not make a new line too.
            NamedKey::Enter | NamedKey::Tab => self.accept(),
            _ => return false,
        }
        // The item that is chosen may be another.
        self.resolve_chosen();
        true
    }

    /// Picks the item `number` of the menu, as a click on its row does.
    fn pick(&self, number: usize) {
        self.menu.change(|menu| menu.select(number));
        self.accept();
    }

    /// Puts the chosen item in place of the word before the caret, as one edit that undo takes back, with the other
    /// changes it asks for, such as the line that imports it.
    pub fn accept(&self) {
        let Some(menu) = self.menu.take() else { return };
        let caret = self.controller.value().selection().range().end;
        let item = menu.chosen();
        let start = menu.start();
        // What the server has said of the item since it was chosen, if it has said it by now: an item that is put in
        // before that has the edits it came with, which are not the line that imports it.
        let resolved = self
            .cache
            .borrow()
            .as_ref()
            .and_then(|cache| {
                cache
                    .resolved
                    .get(&menu.chosen_index())
                    .map(|item| item.edits.clone())
            })
            .unwrap_or_default();
        // The other changes are about the text as it was asked about, in which what is before the word is as it is
        // now. One that is not wholly before it is not known to be where it was, and is not made.
        let mut edits: Vec<(Range<usize>, &str)> = item
            .edit
            .extra
            .iter()
            .chain(&resolved)
            .filter(|(range, _)| range.end <= start)
            .map(|(range, text)| (range.clone(), text.as_str()))
            .collect();
        // A function is called and a generic type is given its arguments: the brackets are put after the name, and the
        // caret goes into them where there is something to type.
        let added = self.brackets(item, start, caret);
        let text: Cow<str> = match added {
            Some(brackets) => Cow::Owned(format!("{}{}", item.edit.text, brackets.pair)),
            None => Cow::Borrowed(item.edit.text.as_str()),
        };
        // Those begin where the word does or before it, so the word's is the last of them in the text.
        let word_is = edits.len();
        edits.push((start..caret, text.as_ref()));
        self.accepting.set(true);
        if !self.controller.replace_ranges(&edits, word_is) {
            // Changes that overlap are not made, and the word still is.
            self.controller
                .replace_range(start..caret, &text);
        }
        if added.is_some_and(|brackets| brackets.caret_inside) {
            // Between the brackets: the edit left the caret after them, which are the last two bytes of the word.
            let end = self.controller.value().selection().range().end;
            self.controller.select_bytes(end - 1, end - 1);
        }
        // A snippet leaves the caret where there is something to type, and what can go there is asked for at once.
        let inside = item
            .edit
            .caret
            .filter(|&at| added.is_none() && at <= text.len());
        if let Some(at) = inside {
            let end = self.controller.value().selection().range().end;
            let at = end - (text.len() - at);
            self.controller.select_bytes(at, at);
        }
        self.accepting.set(false);
        self.close();
        // So does the name of a property, which is put in with its colon, and has its value to be typed.
        let value_next = self.rules().after_colon && text.ends_with(": ");
        if inside.is_some() || value_next {
            let caret = self.controller.value().selection().range().end;
            if let Some(word) = word_before_with(&self.controller.snapshot(), caret, self.rules())
                .filter(Word::is_completable)
            {
                self.ask(word);
            }
        }
    }

    /// Makes an edit that is not typing, such as a color that is picked: the menu does not open for the word that it leaves the caret
    /// after.
    pub fn without_menu<R>(&self, edit: impl FnOnce() -> R) -> R {
        let before = self.accepting.replace(true);
        let made = edit();
        self.accepting.set(before);
        made
    }

    /// How many lines that begin a file are looked at for the attributes of it.
    const ATTRIBUTE_LINES: usize = 60;

    /// Takes out of `items`, the answer for a word that starts at `start`, those of the standard library that are unstable, and the file
    /// does not enable the feature of: what an item is imported from says it for one that is not in scope, and the path before the
    /// word for one that is in a module.
    fn without_unstable(&self, index: &UnstableStd, start: usize, items: &mut Vec<Item>) {
        let snapshot = self.controller.snapshot();
        let path = path_before(&snapshot, start);
        // What the file enables is read when an item that needs it is found, and once.
        let mut enabled = None;
        items.retain(|item| {
            let Some(feature) = unstable_feature(index, item, path.as_deref()) else {
                return true;
            };
            enabled
                .get_or_insert_with(|| {
                    unstable::enabled_features(
                        (0..snapshot.line_count().min(Self::ATTRIBUTE_LINES)).map(|line| {
                            snapshot
                                .slice(snapshot.line_range(line))
                                .into_owned()
                        }),
                    )
                })
                .contains(feature)
        });
    }

    /// Whether putting `item` in place of `word` (starting at `start`) would do nothing: it is the word,
    /// has no extra or unresolved edits, and would not add brackets.
    fn changes_nothing(&self, item: &Item, word: &str, start: usize) -> bool {
        if item.edit.text != word || !item.edit.extra.is_empty() || item.resolve.is_some() {
            return false;
        }
        let caret = self.controller.value().selection().range().end;
        self.brackets(item, start, caret).is_none()
    }

    /// The brackets that `item`, put in the place of the word from `start` to `caret`, is followed by: those of a call, or
    /// those of a generic type where the word is used as one.
    fn brackets(&self, item: &Item, start: usize, caret: usize) -> Option<Brackets> {
        let snapshot = self.controller.snapshot();
        let next = snapshot.byte_at(caret);
        Call::brackets(item, next, &line_start(&snapshot, start)).or_else(|| {
            // What the server describes an item as is read first: it costs a look at a few words, and the parse more.
            let brackets =
                Generics::brackets(item, next).filter(|_| self.language == Language::Rust)?;
            self.syntax
                .get()?
                .is_type_name_at(&snapshot, start)
                .then_some(brackets)
        })
    }
}

/// The feature that the standard library asks for the item, if it is unstable: where it is imported from, for an item that is to be
/// imported, and else the module that the path before the word is, with the item in it. An item that has more than one place to be
/// imported from is not unstable where there is one that is not.
fn unstable_feature<'a>(
    index: &'a UnstableStd,
    item: &Item,
    path: Option<&str>,
) -> Option<&'a str> {
    let imports = item
        .resolve
        .as_ref()
        .and_then(|resolve| resolve.pointer("/data/imports"))
        .and_then(|imports| imports.as_array())
        .filter(|imports| !imports.is_empty());
    if let Some(imports) = imports {
        let mut feature = None;
        for import in imports {
            let from = import.get("full_import_path")?.as_str()?;
            feature = Some(index.feature_of(from)?);
        }
        return feature;
    }
    let path = path?;
    index.feature_of(&format!("{path}::{}", item.label.trim_end_matches("::")))
}

/// The path that ends before `at` with a `::`, such as `std::str` in `std::str::|`: the names and the `::` between them as far back
/// as there are any, and none for a word that is not after a path.
fn path_before(text: &TextSnapshot, at: usize) -> Option<String> {
    // A path is not a long word, and a line may be: only as far back as a path goes.
    const LONGEST: usize = 256;
    let at = at.min(text.len());
    let mut from = at;
    while from > 0 && at - from < LONGEST {
        match text.byte_at(from - 1) {
            Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':' => from -= 1,
            _ => break,
        }
    }
    let path = text.slice(from..at);
    let path = path.strip_suffix("::")?.trim_start_matches(':');
    (!path.is_empty()).then(|| path.to_owned())
}

/// The start of the line that `at` is on, up to `at`, as far as [`Call::IMPORT_LOOKBEHIND`] bytes of it: what tells that the
/// word at `at` is in an import.
fn line_start(text: &TextSnapshot, at: usize) -> String {
    let line = text.line_range(text.byte_to_line(at.min(text.len())));
    let end = at.min(line.start + Call::IMPORT_LOOKBEHIND);
    let bytes: Vec<u8> = (line.start..end)
        .map_while(|byte| text.byte_at(byte))
        .collect();
    // A cut in the middle of a character is only a character that is not an import.
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
#[path = "../tests/completion/completer.rs"]
mod tests;
