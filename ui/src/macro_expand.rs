//! The macros that are shown expanded in a pane: asking the language server for what they expand to, keeping it
//! current, drawing a block for each, and saying why where there is nothing to show.

mod block;
mod definition;
mod menu;
mod names;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use aimer::Venus;
use aimer::input::input::{HoverSpot, TextEmbed, TextEmbedder, TextSnapshot};
use aimer::time::Duration;
use refractor_base::redraw::Redraw;
use refractor_base::settings::ThemeMode;
use refractor_lsp::{Expanded, Lsp, Place};
use refractor_text::document::Document;
use refractor_text::expansion::replacement;
use refractor_text::syntax::{MacroKind, SyntaxHighlighter};

use self::block::{BlockStyle, ExpansionView};
use self::menu::BlockHandle;
use crate::hover::HoverCell;

/// What a block reaches into its pane for.
#[derive(Clone)]
pub struct Links {
    /// Goes to a place of a file.
    pub go: Rc<dyn Fn(Place)>,
    /// The card that is shown over the text.
    pub card: Rc<HoverCell>,
    /// Makes a place of a block's own text one of the pane's, which is what the card is placed by.
    pub place: Rc<dyn Fn(HoverSpot) -> HoverSpot>,
}

/// Asks for the expansions of one pane's file.
#[derive(Default)]
pub struct MacroExpander {
    context: RefCell<Option<Context>>,
    links: RefCell<Option<Links>>,
    /// Which rest of the pointer is the latest: an answer to an earlier one is not shown.
    resting: Cell<u64>,
    /// Where the macro of each block is now, by the key of the block: a block that stays on screen is made once, and
    /// its macro moves as the text before it is edited.
    places: RefCell<HashMap<u64, Rc<Cell<usize>>>>,
    /// What draws the pane again when what is expanded changes.
    changed: Redraw,
    /// Which wait to ask again is the latest: an earlier one finds it is not and does nothing.
    generation: Cell<u64>,
}

#[derive(Clone)]
struct Context {
    document: Rc<Document>,
    lsp: Lsp,
    say: Rc<dyn Fn(&'static str)>,
}

impl MacroExpander {
    /// The keys that expand the macro at the caret, or show it as written again.
    pub const SHORTCUT: &'static str = "CmdOrCtrl+Alt+E";
    /// How long after the text settles the open macros are asked about again.
    pub const EDIT_DELAY: Duration = Duration::from_millis(600);

    pub const NO_MACRO: &'static str = "There is no macro here";
    pub const NOTHING: &'static str = "rust-analyzer has nothing to expand here";
    pub const NOTHING_OF_DERIVE: &'static str =
        "rust-analyzer does not expand the standard derives, such as Debug";
    pub const NOT_READY: &'static str = "rust-analyzer is not ready to expand this";
    pub const NO_DEFINITION: &'static str = "Nothing says where this is defined";
    pub const SEVERAL: &'static str =
        "Several things are called this, and the expansion does not say which";
    pub const NOT_OF_DERIVE: &'static str =
        "A derive adds to its item, so it cannot be replaced by what it expands to";
    pub const READ_ONLY: &'static str = "The file is read-only";

    /// Gives the expander the file it is for. `say` tells the user why something asked for is not shown.
    pub fn attach(
        self: &Rc<Self>,
        document: Rc<Document>,
        lsp: Lsp,
        say: Rc<dyn Fn(&'static str)>,
    ) {
        *self.context.borrow_mut() = Some(Context { document, lsp, say });
    }

    /// Gives the blocks what they reach into the pane for.
    pub fn link(&self, links: Links) {
        *self.links.borrow_mut() = Some(links);
    }

    /// Adds what is called to draw the pane again, which says whether the pane is still there.
    pub fn on_change(&self, hook: Rc<dyn Fn() -> bool>) {
        self.changed.add(hook);
    }

    /// Expands the macro that the byte `byte` is in, or just after, or shows it as written if it is expanded.
    pub fn toggle_at(self: &Rc<Self>, byte: usize) {
        let Some(Context { document, lsp, say }) = self.context.borrow().clone() else {
            return;
        };
        let Some(syntax) = &document.syntax else {
            return;
        };
        let text = document.controller.snapshot();
        let site = syntax
            .macro_at(&text, byte)
            .or_else(|| syntax.macro_at(&text, byte.checked_sub(1)?));
        let Some(site) = site else {
            say(Self::NO_MACRO);
            return;
        };
        if document.expansions.hide(&text, site.head.start) {
            self.changed.fire();
            return;
        }
        let this = Rc::downgrade(self);
        let shown = Rc::clone(&document);
        lsp.expand_macros(&document.path, &site.asks, move |said| {
            let Some(this) = this.upgrade() else {
                return;
            };
            // What was asked about may not be what is there any more.
            let Some(syntax) = Self::unchanged(&shown, &text) else {
                return;
            };
            match said {
                Ok(parts) => {
                    shown
                        .expansions
                        .show(&text, syntax, site.head.start, &parts);
                    Self::let_go_of_hidden(&shown, &text, syntax);
                    this.changed.fire();
                }
                Err(Expanded::Nothing) if site.kind == MacroKind::Derive => {
                    say(Self::NOTHING_OF_DERIVE)
                }
                Err(Expanded::Nothing) => say(Self::NOTHING),
                Err(_) => say(Self::NOT_READY),
            }
        });
    }

    /// Gives the keyboard back to the file. Says whether there is one.
    fn focus_file(&self) -> bool {
        let context = self.context.borrow();
        if let Some(context) = context.as_ref() {
            context.document.focus.request_focus();
        }
        context.is_some()
    }

    /// Shows the macro that starts at the byte `anchor` as written, and gives the keyboard back to the file: the block
    /// that goes may have had it.
    pub fn collapse_at(&self, anchor: usize) {
        let Some(Context { document, .. }) = self.context.borrow().clone() else {
            return;
        };
        if document
            .expansions
            .hide(&document.controller.snapshot(), anchor)
        {
            self.changed.fire();
        }
        document.focus.request_focus();
    }

    /// Writes what the macro that starts at `anchor` expands to into the file in place of it, as one edit that can be
    /// undone. The server is asked at this moment, and nothing is written if the text changes before it answers.
    pub fn replace_at(self: &Rc<Self>, anchor: usize) {
        let Some(Context { document, lsp, say }) = self.context.borrow().clone() else {
            return;
        };
        if document.is_read_only() {
            say(Self::READ_ONLY);
            return;
        }
        let Some(syntax) = &document.syntax else {
            return;
        };
        let text = document.controller.snapshot();
        let Some(site) = syntax
            .macro_at(&text, anchor)
            .filter(|site| site.head.start == anchor)
        else {
            say(Self::NO_MACRO);
            return;
        };
        if site.kind == MacroKind::Derive {
            say(Self::NOT_OF_DERIVE);
            return;
        }
        let (this, shown) = (Rc::downgrade(self), Rc::clone(&document));
        lsp.expand_macros(&document.path, &site.asks, move |said| {
            let (Some(this), Some(syntax)) = (this.upgrade(), Self::unchanged(&shown, &text))
            else {
                return;
            };
            let parts = match said {
                Ok(parts) => parts,
                Err(Expanded::Nothing) => return say(Self::NOTHING),
                Err(_) => return say(Self::NOT_READY),
            };
            let Some((lines, with)) = replacement(&text, syntax, anchor, &parts) else {
                return;
            };
            shown.expansions.hide(&text, anchor);
            shown.controller.replace_range(lines, &with);
            this.changed.fire();
            shown.focus.request_focus();
        });
    }

    fn copy(text: &str) {
        if let Err(error) = aimer::clipboard::clipboard::set_text(text) {
            eprintln!("Failed to copy a macro expansion: {error}");
        }
    }

    /// Asks again about the open macros `delay` from now, unless this is called again before. Does nothing where none
    /// is open, or outside the runtime.
    pub fn schedule(self: &Rc<Self>, delay: Duration) {
        let open = self
            .context
            .borrow()
            .as_ref()
            .is_some_and(|context| !context.document.expansions.is_empty());
        let (true, Some(venus)) = (open, Venus::current()) else {
            return;
        };
        let wanted = self.generation.get() + 1;
        self.generation.set(wanted);
        let (this, waited) = (Rc::downgrade(self), venus.sleep(delay));
        venus.spawn(async move {
            // A runtime that has no timers answers at once.
            let _ = waited.await;
            if let Some(this) = this.upgrade()
                && this.generation.get() == wanted
            {
                this.refresh();
            }
        });
    }

    /// Asks again about every open macro. Where the server cannot say, what is shown stays; where there is nothing to
    /// expand any more, the macro is shown as written.
    pub fn refresh(self: &Rc<Self>) {
        let Some(Context { document, lsp, .. }) = self.context.borrow().clone() else {
            return;
        };
        let Some(syntax) = &document.syntax else {
            return;
        };
        let text = document.controller.snapshot();
        for anchor in document.expansions.anchors(&text) {
            let Some(site) = syntax
                .macro_at(&text, anchor)
                .filter(|site| site.head.start == anchor)
            else {
                continue;
            };
            let (this, shown, asked) = (Rc::downgrade(self), Rc::clone(&document), text.clone());
            lsp.expand_macros(&document.path, &site.asks, move |said| {
                let (Some(this), Some(syntax)) = (this.upgrade(), Self::unchanged(&shown, &asked))
                else {
                    return;
                };
                let before = shown.expansions.blocks(&asked, syntax);
                match said {
                    Ok(parts) => shown
                        .expansions
                        .show(&asked, syntax, anchor, &parts),
                    Err(Expanded::Nothing) => {
                        shown.expansions.hide(&asked, anchor);
                    }
                    Err(_) => return,
                }
                if shown.expansions.blocks(&asked, syntax) != before {
                    this.changed.fire();
                }
            });
        }
    }

    /// Collapses a selection all of which is on lines that are not drawn, such as the word a right click selected: it
    /// would be drawn as the whole block selected.
    fn let_go_of_hidden(document: &Document, text: &TextSnapshot, syntax: &SyntaxHighlighter) {
        let selection = document.controller.value().selection().range();
        let hidden = !selection.is_empty()
            && document
                .expansions
                .blocks(text, syntax)
                .iter()
                .any(|block| {
                    block.lines.start <= selection.start && selection.end <= block.lines.end
                });
        if hidden {
            document
                .controller
                .select_bytes(selection.start, selection.start);
        }
    }

    /// The syntax of `document`, if its text is still `text`.
    fn unchanged<'a>(document: &'a Document, text: &TextSnapshot) -> Option<&'a SyntaxHighlighter> {
        let now = document.controller.snapshot();
        document
            .syntax
            .as_ref()
            .filter(|_| now.ptr_eq(text) || now.diff(text).is_none())
    }

    /// What draws the blocks of a document: its rendered doc comments, and its expanded macros in place of the lines of
    /// each, with the comments that are on those lines left out.
    pub fn embedder(
        self: &Rc<Self>,
        document: Rc<Document>,
        syntax: SyntaxHighlighter,
        mode: ThemeMode,
        code_size: u32,
    ) -> TextEmbedder {
        let host = Rc::downgrade(self);
        TextEmbedder::windowed(move |text, window, _context| {
            let mut embeds = syntax.doc_embeds(text, window.clone());
            let blocks = document.expansions.blocks(text, &syntax);
            let places = host.upgrade();
            if blocks.is_empty() {
                if let Some(host) = &places {
                    host.places.borrow_mut().clear();
                }
                return embeds;
            }
            let covered: Vec<Range<usize>> = blocks
                .iter()
                .map(|block| block.lines.clone())
                .collect();
            leave_out_covered(&mut embeds, &covered);
            // Two macros that give the same are two blocks.
            let mut seen: HashMap<u64, u64> = HashMap::new();
            let mut live: HashMap<u64, Rc<Cell<usize>>> = HashMap::new();
            for block in blocks {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (
                    &block.title,
                    &block.code,
                    block.indent,
                    code_size,
                    mode == ThemeMode::Dark,
                )
                    .hash(&mut hasher);
                let occurrence = seen
                    .entry(hasher.finish())
                    .and_modify(|count| *count += 1)
                    .or_insert(0);
                occurrence.hash(&mut hasher);
                let key = hasher.finish();
                let anchor = places
                    .as_ref()
                    .and_then(|host| host.places.borrow().get(&key).cloned())
                    .unwrap_or_default();
                anchor.set(block.anchor);
                live.insert(key, Rc::clone(&anchor));
                if block.lines.start > window.end || block.lines.end < window.start {
                    continue;
                }
                let style = BlockStyle {
                    mode,
                    code_size,
                    indent: block.indent,
                };
                let handle = BlockHandle {
                    host: host.clone(),
                    anchor,
                    code: block.code.into(),
                    replaceable: block.replaceable,
                };
                let widget = ExpansionView::new(&block.title, handle, style);
                embeds.push(TextEmbed::new(block.lines, key, move || widget.clone()));
            }
            if let Some(host) = &places {
                *host.places.borrow_mut() = live;
            }
            embeds.sort_by_key(|embed| embed.range().start);
            embeds
        })
    }
}

/// Removes the embeds that share a line with one of the ranges `covered`: an area shows one thing on a line.
fn leave_out_covered(embeds: &mut Vec<TextEmbed>, covered: &[Range<usize>]) {
    embeds.retain(|embed| {
        let range = embed.range();
        !covered
            .iter()
            .any(|lines| range.start <= lines.end && lines.start <= range.end)
    });
}

#[cfg(test)]
#[path = "tests/macro_expand.rs"]
mod tests;
