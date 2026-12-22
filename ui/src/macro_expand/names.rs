//! Going to what a name of a block is, and saying what it is: see [`definition`](super::definition) for how it is found.

use std::ops::Range;
use std::rc::Rc;

use aimer::input::input::{HoverSpot, TextSnapshot};
use refractor_lsp::{Place, Symbol};
use refractor_text::document::Document;

use super::definition::{Pick, Wanted, describe};
use super::{Context, MacroExpander};
use crate::hover::Card;

/// What a name of a block turned out to be.
enum Found {
    /// The macro is written with it, at this byte of the file.
    Written(usize),
    /// The one definition that is called so.
    Symbol(Symbol),
    Several,
    Nothing,
}

impl MacroExpander {
    /// Goes to where the name at the bytes `name` of `shown`, the text of the block of the macro at `anchor`, is
    /// defined, or says why not. Nothing is done if the file changes before the server answers.
    pub fn go_from(self: &Rc<Self>, anchor: usize, shown: &TextSnapshot, name: Range<usize>) {
        let Some(go) = self
            .links
            .borrow()
            .as_ref()
            .map(|links| Rc::clone(&links.go))
        else {
            return;
        };
        let this = Rc::downgrade(self);
        self.find(
            anchor,
            Wanted::at(shown, name),
            move |context, found| match found {
                Found::Written(at) => {
                    let (say, document) = (Rc::clone(&context.say), Rc::clone(&context.document));
                    context
                        .lsp
                        .definition(&context.document.path, at, move |places| {
                            match places.and_then(|places| places.into_iter().next()) {
                                Some(place) => {
                                    if let Some(this) = this.upgrade() {
                                        this.uncover(&document, anchor, &place);
                                    }
                                    go(place);
                                }
                                None => say(Self::NO_DEFINITION),
                            }
                        });
                }
                Found::Symbol(symbol) => go(symbol.place),
                Found::Several => (context.say)(Self::SEVERAL),
                Found::Nothing => (context.say)(Self::NO_DEFINITION),
            },
        );
    }

    /// Shows the macro at `anchor` as written if `place` is on a line that its block stands for, which would not be
    /// seen otherwise.
    fn uncover(&self, document: &Document, anchor: usize, place: &Place) {
        let Some(syntax) = &document.syntax else {
            return;
        };
        let text = document.controller.snapshot();
        let covered = syntax
            .macro_at(&text, anchor)
            .is_some_and(|site| {
                let lines =
                    text.byte_to_line(site.replaces.start)..=text.byte_to_line(site.replaces.end);
                place.path == document.path && lines.contains(&(place.at.line as usize))
            });
        if covered && document.expansions.hide(&text, anchor) {
            self.changed.fire();
        }
    }

    /// Shows a card of the name the pointer rests on in the block of the macro at `anchor`, or lets the card go where
    /// there is no `spot`.
    pub fn hover_from(
        self: &Rc<Self>,
        anchor: usize,
        shown: &TextSnapshot,
        spot: Option<HoverSpot>,
    ) {
        let Some(links) = self.links.borrow().clone() else {
            return;
        };
        let rest = self.resting.get() + 1;
        self.resting.set(rest);
        let Some(spot) = spot else {
            links.card.leave();
            return;
        };
        links.card.hold();
        let wanted = Wanted::at(shown, spot.range.clone());
        let this = Rc::downgrade(self);
        let latest = move || {
            this.upgrade()
                .is_some_and(|this| this.resting.get() == rest)
        };
        let spot = (links.place)(spot);
        let card = links.card;
        self.find(anchor, wanted, move |context, found| {
            if !latest() {
                return;
            }
            match found {
                Found::Written(at) => context
                    .lsp
                    .hover(&context.document.path, at, move |said| {
                        match said.filter(|_| latest()) {
                            Some(hover) => card.show(Card::docs(spot, hover.markdown)),
                            None => card.hide(),
                        }
                    }),
                Found::Symbol(symbol) => card.show(Card::docs(spot, describe(&symbol))),
                Found::Several | Found::Nothing => card.hide(),
            }
        });
    }

    /// Lets the card of a block's name go at once.
    pub fn dismiss_card(&self) {
        self.resting.set(self.resting.get() + 1);
        if let Some(links) = self.links.borrow().as_ref() {
            links.card.hide();
        }
    }

    /// Calls `found` with what `wanted`, a name of the block of the macro at `anchor`, is.
    fn find(
        self: &Rc<Self>,
        anchor: usize,
        wanted: Wanted,
        found: impl FnOnce(&Context, Found) + 'static,
    ) {
        let Some(context) = self.context.borrow().clone() else {
            return;
        };
        let Some(syntax) = &context.document.syntax else {
            return;
        };
        let text = context.document.controller.snapshot();
        let Some(site) = syntax
            .macro_at(&text, anchor)
            .filter(|site| site.head.start == anchor)
        else {
            return;
        };
        // The whole of the lines that the block stands for: what shares a line with the macro is shown in the block too.
        let first = text.line_to_byte(text.byte_to_line(site.replaces.start));
        let last = text
            .line_range(text.byte_to_line(site.replaces.end))
            .end;
        if let Some(at) = wanted.written_in(&text, syntax, first..last) {
            found(&context, Found::Written(at));
            return;
        }
        // `#*` asks for what is not a type too, and in the crates that are depended on.
        let query = format!("{}#*", wanted.name);
        let lsp = context.lsp.clone();
        lsp.workspace_symbols(&query, move |symbols| {
            // What was asked about may not be what is there any more.
            if Self::unchanged(&context.document, &text).is_none() {
                return;
            }
            let symbols = symbols.unwrap_or_default();
            let said = match wanted.pick(&symbols) {
                Pick::One(symbol) => Found::Symbol(symbol.clone()),
                Pick::Several => Found::Several,
                Pick::None => Found::Nothing,
            };
            found(&context, said);
        });
    }
}
