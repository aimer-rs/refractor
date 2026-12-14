//! The buttons in the margin for macros: the open book beside one that is shown expanded, and the book with a mark
//! beside an attribute or a derive that can be.

use std::ops::Range;
use std::rc::Rc;

use aimer::input::input::{GutterMarker, TextSnapshot};
use aimer::Icons;
use aimer::svg::SvgDocument;
use refractor_text::document::Document;
use refractor_text::syntax::SyntaxHighlighter;

use crate::components::marker::tinted;
use crate::macro_expand::MacroExpander;
use crate::semantic::Semantic;
use crate::theme::CodeTheme;

pub(super) struct MacroMarkers {
    document: Rc<Document>,
    syntax: SyntaxHighlighter,
    expander: Rc<MacroExpander>,
    semantic: Rc<Semantic>,
    open: SvgDocument,
    closed: SvgDocument,
}

impl MacroMarkers {
    pub fn new(
        document: Rc<Document>,
        syntax: SyntaxHighlighter,
        expander: Rc<MacroExpander>,
        semantic: Rc<Semantic>,
        theme: CodeTheme,
    ) -> Self {
        Self {
            document,
            syntax,
            expander,
            semantic,
            open: tinted(Icons::BOOK_OPEN, theme.marker),
            closed: tinted(Icons::BOOK_ALERT, theme.marker),
        }
    }

    /// The button beside the first line of a macro that is shown expanded, which shows it as written.
    pub fn expanded(&self, text: &TextSnapshot, line: usize) -> Option<GutterMarker> {
        let start = self
            .document
            .expansions
            .starting_on(text, &self.syntax, line)?;
        Some(self.button(&self.open, start))
    }

    /// The button beside the attribute or derive that is the bytes `head` of `text`, if the server can expand it. A
    /// button never opens on nothing: there is none until the server has said what the names are.
    pub fn unexpanded(&self, text: &TextSnapshot, head: Range<usize>) -> Option<GutterMarker> {
        let start = head.start;
        (self.semantic.macro_in(text, head) == Some(true))
            .then(|| self.button(&self.closed, start))
    }

    fn button(&self, icon: &SvgDocument, start: usize) -> GutterMarker {
        let expander = Rc::clone(&self.expander);
        GutterMarker::new(icon.scene().clone(), move || expander.toggle_at(start))
    }
}
