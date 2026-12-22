//! Syntax highlighting for the text on screen.
//!
//! A [`SyntaxHighlighter`] keeps the tree-sitter parse of a document and makes it again, from the
//! previous tree, after each edit, so a keystroke costs the part of the tree it changed and not the
//! file. The parser reads the text straight out of the editor's rope a chunk at a time, so no copy
//! of the file is made to parse it. The editor asks for the styles of the lines it is about to draw,
//! and only the captures of those lines are looked up.

mod brackets;
mod cache;
mod grammar;
mod macros;
mod palette;
mod returns;
mod test_items;
mod type_name;

use refractor_base::language::Language as AppLanguage;
use refractor_docs::doc_comments::{self, DocRenderer};

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use self::brackets::Brackets;
use self::cache::{HighlightCache, clip};
use self::grammar::CompiledGrammar;
use self::returns::EarlyReturns;
use self::test_items::TestItems;
use self::type_name::TypeName;

use aimer::input::input::{
    HighlightContext, SpanStyle, StyledRange, TextEmbed, TextEmbedder, TextHighlighter,
    TextSnapshot,
};
use aimer::markdown::MarkdownTheme;
use arborium::tree_sitter::{
    InputEdit, Node, Parser, Point, Query, QueryCursor, StreamingIterator, Tree,
};

pub use self::brackets::Pair;
pub use self::macros::{MacroKind, MacroSite};
pub use self::palette::SyntaxPalette;
pub use self::test_items::{TestItem, TestKind};

/// The longest text that is highlighted, in bytes. A file past it is shown plain: parsing it whole
/// the first time would be a pause the user would see, and it is not code anyone edits.
const MAX_HIGHLIGHTED_BYTES: usize = 4 * 1024 * 1024;

/// The most bytes of a text whose highlight is kept: a long file that is scrolled through is held a
/// window at a time and not whole.
const MAX_CACHED_BYTES: usize = 512 * 1024;

/// The syntax of one document: its parse, kept current through the edits, and the styles to draw
/// it with. Clones share the parse.
#[derive(Clone)]
pub struct SyntaxHighlighter {
    engine: Rc<RefCell<Engine>>,
}

impl SyntaxHighlighter {
    /// A highlighter for `language`, or `None` when `language` has no grammar ([`AppLanguage::PlainText`]).
    ///
    /// # Panics
    ///
    /// If the grammar or its highlights query is not one tree-sitter accepts, which is a fault in
    /// the build and not in any input.
    pub fn for_language(language: AppLanguage, palette: SyntaxPalette) -> Option<Self> {
        let grammar = grammar::compiled(language)?;
        Some(Self::from_grammar(
            grammar,
            palette,
            language == AppLanguage::Rust,
        ))
    }

    /// A highlighter for Rust.
    ///
    /// # Panics
    ///
    /// If the grammar or its highlights query is not one tree-sitter accepts, which is a fault in
    /// the build and not in any input.
    pub fn rust(palette: SyntaxPalette) -> Self {
        Self::for_language(AppLanguage::Rust, palette).expect("Rust grammar is bundled")
    }

    /// A highlighter for TOML, which is what `Cargo.toml` is written in.
    ///
    /// # Panics
    ///
    /// As [`SyntaxHighlighter::rust`].
    pub fn toml(palette: SyntaxPalette) -> Self {
        Self::for_language(AppLanguage::Toml, palette).expect("TOML grammar is bundled")
    }

    /// Highlights a complete `source` string once for `language` (for read-only surfaces such as
    /// diff views) without keeping an incremental parse tree or highlight cache.
    pub fn highlight_text(
        language: AppLanguage,
        source: &str,
        palette: SyntaxPalette,
    ) -> Vec<StyledRange> {
        if source.is_empty() || source.len() > MAX_HIGHLIGHTED_BYTES {
            return Vec::new();
        }
        let Some(grammar) = grammar::compiled(language) else {
            return Vec::new();
        };
        let mut parser = Parser::new();
        if parser.set_language(&grammar.language).is_err() {
            return Vec::new();
        }
        let Some(tree) = parser.parse(source, None) else {
            return Vec::new();
        };
        let styles = capture_styles(&grammar.query, &palette);
        let mut cursor = QueryCursor::new();
        let mut found = Vec::new();
        let mut captures = cursor.captures(&grammar.query, tree.root_node(), source.as_bytes());
        while let Some((matched, index)) = captures.next() {
            let capture = matched.captures[*index];
            if let Some(Some(style)) = styles.get(capture.index as usize) {
                found.push(Capture {
                    range: capture.node.start_byte()..capture.node.end_byte(),
                    style: style.clone(),
                    pattern: matched.pattern_index,
                });
            }
        }
        collect_injected_captures_str(
            &grammar,
            tree.root_node(),
            source,
            0..source.len(),
            &palette,
            &mut found,
        );
        flatten(found)
    }

    fn from_grammar(
        grammar: Arc<CompiledGrammar>,
        palette: SyntaxPalette,
        rust_docs: bool,
    ) -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.language)
            .expect("the grammar is one this tree-sitter reads");
        let styles = capture_styles(&grammar.query, &palette);
        let docs = rust_docs.then(|| {
            DocRenderer::new(refractor_docs::markdown::doc_theme(
                refractor_base::settings::ThemeMode::Dark,
            ))
        });
        Self {
            engine: Rc::new(RefCell::new(Engine {
                parser,
                grammar,
                styles,
                palette,
                tree: None,
                text: TextSnapshot::new(),
                incremental_parses: 0,
                cache: None,
                queried_bytes: 0,
                docs,
            })),
        }
    }

    /// Colors the syntax with `palette` from now on. What was highlighted is dropped, so the next draw
    /// asks again; the parse is kept, so nothing is parsed again. The same palette changes nothing.
    pub fn set_palette(&self, palette: SyntaxPalette) {
        let mut engine = self.engine.borrow_mut();
        if engine.palette == palette {
            return;
        }
        engine.styles = capture_styles(&engine.grammar.query, &palette);
        engine.palette = palette;
        engine.cache = None;
    }

    /// Measures the indent of the rendered doc comments in code of `size` logical pixels, which is the size the code
    /// beside them is set in.
    pub fn set_code_size(&self, size: f32) {
        if let Some(docs) = self.engine.borrow_mut().docs.as_mut() {
            docs.set_code_size(size);
        }
    }

    /// Limits the text of the rendered doc comments to `width` logical pixels, so a long line of comment
    /// wraps to a readable column; `None` lets them take the width of the editor. See
    /// [`DocRenderer::set_max_width`].
    pub fn set_doc_max_width(&self, width: Option<f32>) {
        if let Some(docs) = self.engine.borrow_mut().docs.as_mut() {
            docs.set_max_width(width);
        }
    }

    /// Calls `handler` with the link when one in a rendered doc comment is clicked. See [`DocRenderer::set_on_link`].
    pub fn set_doc_on_link(
        &self,
        handler: impl Fn(&refractor_docs::doc_comments::DocLink) + 'static,
    ) {
        if let Some(docs) = self.engine.borrow_mut().docs.as_mut() {
            docs.set_on_link(handler);
        }
    }

    /// Draws the rendered doc comments with `theme` from now on.
    pub fn set_doc_theme(&self, theme: MarkdownTheme) {
        if let Some(docs) = self.engine.borrow_mut().docs.as_mut() {
            docs.set_theme(theme);
        }
    }

    /// The highlighter to give a text area: it is asked for the styles of the lines being drawn, and
    /// parses what changed since it was last asked.
    pub fn highlighter(&self) -> TextHighlighter {
        let engine = Rc::clone(&self.engine);
        TextHighlighter::windowed(move |text, range, _context: &HighlightContext| {
            engine.borrow_mut().ranges(text, range)
        })
    }

    /// [`highlighter`](Self::highlighter) with what the grammar says of a part of the text given to `over`, with the text and the part,
    /// to say what is drawn instead: where something that knows more of the names, a language server, draws over it.
    ///
    /// `over` runs whenever the grammar's runs of a part are asked for, so it is as cheap as it has to be for the lines on screen.
    pub fn highlighter_over(
        &self,
        over: impl Fn(Vec<StyledRange>, &TextSnapshot, Range<usize>) -> Vec<StyledRange> + 'static,
    ) -> TextHighlighter {
        let engine = Rc::clone(&self.engine);
        TextHighlighter::windowed(move |text, range, _context: &HighlightContext| {
            let runs = engine.borrow_mut().ranges(text, range.clone());
            over(runs, text, range)
        })
    }

    /// Like [`highlighter_over`](Self::highlighter_over), but also passes the [`HighlightContext`]
    /// and tracks exact caret/selection changes in place without rebuilding the editor widget.
    pub fn highlighter_over_with_context(
        &self,
        over: impl Fn(
            Vec<StyledRange>,
            &TextSnapshot,
            Range<usize>,
            &HighlightContext,
        ) -> Vec<StyledRange>
        + 'static,
    ) -> TextHighlighter {
        let engine = Rc::clone(&self.engine);
        TextHighlighter::windowed(move |text, range, context: &HighlightContext| {
            let runs = engine.borrow_mut().ranges(text, range.clone());
            over(runs, text, range, context)
        })
        .track_selection()
    }

    /// Whether line `line` starts a doc comment, and if it does, whether the block is rendered
    /// (`Some(true)`) or shown as written: the state the button in the margin shows.
    pub fn doc_block_at(&self, text: &TextSnapshot, line: usize) -> Option<bool> {
        let engine = self.engine.borrow();
        let docs = engine.docs.as_ref()?;
        doc_comments::is_block_start(text, line).then(|| docs.is_rendered(line))
    }

    /// Whether the doc comment that starts on `first_line` is shown rendered. It says nothing of
    /// whether one does start there, which is for the caller to know: this reads none of the text.
    /// `false` for a language with no doc comments.
    pub fn is_doc_block_rendered(&self, first_line: usize) -> bool {
        self.engine
            .borrow()
            .docs
            .as_ref()
            .is_some_and(|docs| docs.is_rendered(first_line))
    }

    /// Whether line `line` starts a doc comment, and if it does, whether the block is rendered
    /// together with the inclusive line span (`first_line..=last_line`) of that block.
    pub fn doc_block_span_at(
        &self,
        text: &TextSnapshot,
        line: usize,
    ) -> Option<(bool, std::ops::RangeInclusive<usize>)> {
        let engine = self.engine.borrow();
        let docs = engine.docs.as_ref()?;
        if !doc_comments::is_block_start(text, line) {
            return None;
        }
        let block = doc_comments::block_at(text, line)?;
        Some((
            docs.is_rendered(block.first_line),
            block.first_line..=block.last_line,
        ))
    }

    /// Whether line `line` of `text` is the first line of a rendered doc comment, the one line of it that
    /// is on screen: how many bytes of indent it has, which is where its bar goes. `None` for a line
    /// that is not.
    pub fn doc_bar(&self, text: &TextSnapshot, line: usize) -> Option<usize> {
        self.engine
            .borrow()
            .docs
            .as_ref()
            .and_then(|docs| docs.bar_indent(text, line))
    }

    /// The rendered doc comments that have a line in `window`, as [`doc_embedder`](Self::doc_embedder) draws them, for
    /// what draws other blocks beside them.
    pub fn doc_embeds(&self, text: &TextSnapshot, window: Range<usize>) -> Vec<TextEmbed> {
        self.engine
            .borrow()
            .docs
            .as_ref()
            .map_or_else(Vec::new, |docs| docs.embeds(text, window))
    }

    /// The embedder that draws the rendered doc comments: each block as its markdown.
    pub fn doc_embedder(&self) -> TextEmbedder {
        let engine = Rc::clone(&self.engine);
        TextEmbedder::windowed(move |text, range, _context| {
            engine
                .borrow()
                .docs
                .as_ref()
                .map_or_else(Vec::new, |docs| docs.embeds(text, range))
        })
    }

    /// Whether an edit that removes the bytes `removed` of `text` (inserts at its start, when it is
    /// empty) would change a rendered doc comment, which cannot be edited while it is rendered.
    pub fn protects(&self, text: &TextSnapshot, removed: Range<usize>) -> bool {
        self.engine
            .borrow()
            .docs
            .as_ref()
            .is_some_and(|docs| docs.protects(text, removed))
    }

    /// Whether Backspace (`backwards`) or Delete with the selection `selection` would change a
    /// rendered doc comment; see [`DocRenderer::refuses_deletion`].
    pub fn refuses_deletion(
        &self,
        text: &TextSnapshot,
        selection: Range<usize>,
        backwards: bool,
    ) -> bool {
        self.engine
            .borrow()
            .docs
            .as_ref()
            .is_some_and(|docs| docs.refuses_deletion(text, selection, backwards))
    }

    /// Shows the doc comment that starts on `line` as written if it is rendered, and rendered if it is
    /// written.
    pub fn toggle_doc_block(&self, line: usize) {
        if let Some(docs) = self.engine.borrow_mut().docs.as_mut() {
            docs.toggle(line);
        }
    }

    /// Toggles the doc comment block containing `line` (any line of the block, not only its first).
    /// Returns `true` if `line` belongs to a doc comment block and was toggled.
    pub fn toggle_doc_block_at(&self, text: &TextSnapshot, line: usize) -> bool {
        let mut engine = self.engine.borrow_mut();
        let Some(docs) = engine.docs.as_mut() else {
            return false;
        };
        let Some(block) = doc_comments::block_at(text, line) else {
            return false;
        };
        docs.toggle(block.first_line);
        true
    }

    /// Toggles rendered view for every doc comment block in the document. Returns `true` when the
    /// document's language supports rendered doc comments.
    pub fn toggle_all_doc_blocks(&self) -> bool {
        let mut engine = self.engine.borrow_mut();
        let Some(docs) = engine.docs.as_mut() else {
            return false;
        };
        docs.toggle_all();
        true
    }

    /// The name of the item the byte `at` is inside of, for a breadcrumb: the innermost function,
    /// type, trait, module or `impl` that holds it, as `impl Trait for Type`, `fn name`, and so on.
    /// `None` outside every item.
    pub fn symbol_at(&self, text: &TextSnapshot, at: usize) -> Option<String> {
        self.engine
            .borrow_mut()
            .symbols_at(text, at)
            .pop()
            .map(|symbol| symbol.label())
    }

    /// Every item the byte `at` is inside of, from the outermost to the innermost: the module that holds the `impl` that
    /// holds the method. Empty outside every item, and for a text that is not parsed.
    pub fn symbols_at(&self, text: &TextSnapshot, at: usize) -> Vec<Symbol> {
        self.engine.borrow_mut().symbols_at(text, at)
    }

    /// The bytes of the name the byte `at` is in, when it is a name that something is defined as and used by: an
    /// identifier, a type, a field. `None` for a comment, a string, a raw string, a keyword, a number, and for what is
    /// beside the name. It is what the jump key shows as a link.
    pub fn link_at(&self, text: &TextSnapshot, at: usize) -> Option<Range<usize>> {
        self.engine.borrow_mut().link_at(text, at)
    }

    /// The bytes of the keyword of Rust that the byte `at` is in: `const`, `fn`, `pub`, `match`. `None` for any other word, and for a
    /// comment or a string that has the word in it. It is for the grammar of Rust, where the words of this list are the keywords.
    pub fn keyword_at(&self, text: &TextSnapshot, at: usize) -> Option<Range<usize>> {
        self.engine.borrow_mut().keyword_at(text, at)
    }

    /// Whether a `return` begins on the line `line` that is not the last thing that its function, or its closure, does, or a `?` is
    /// written on it: a way out before the end. `false` for a line that has none, that the text does not have, or whose text is not parsed.
    pub fn has_early_return(&self, text: &TextSnapshot, line: usize) -> bool {
        if line >= text.line_count() {
            return false;
        }
        let bytes = text.line_range(line);
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| Some(EarlyReturns::begins_in(tree, bytes)))
            .unwrap_or(false)
    }

    /// The bytes of the first early `return`, with what it returns, or of the first early `?` of line `line`. `None` where
    /// [`has_early_return`](Self::has_early_return) is `false`.
    pub fn early_return_at(&self, text: &TextSnapshot, line: usize) -> Option<Range<usize>> {
        if line >= text.line_count() {
            return None;
        }
        let bytes = text.line_range(line);
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| EarlyReturns::first_in(tree, bytes))
    }

    /// The test function, or the module of tests, whose name is on line `line`. `None` for any other line, for a line the text does
    /// not have, and where the text is not parsed.
    pub fn test_item_at(&self, text: &TextSnapshot, line: usize) -> Option<TestItem> {
        if line >= text.line_count() {
            return None;
        }
        let bytes = text.line_range(line);
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| TestItems::named_in(tree, text, bytes))
    }

    /// Whether the word that starts at the byte `at` of `text` is the use of the name of a type, such as that of `let a: Vec`,
    /// where arguments may be written after it: not a value, a declaration, or the name of a struct that is built.
    pub fn is_type_name_at(&self, text: &TextSnapshot, at: usize) -> bool {
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| Some(TypeName::used_at(tree, at)))
            .unwrap_or(false)
    }

    /// The use of a macro that the byte `at` of `text` is in. `None` where it is in none, or where the text is not parsed.
    pub fn macro_at(&self, text: &TextSnapshot, at: usize) -> Option<MacroSite> {
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| MacroSite::find(tree, text, at))
    }

    /// The pair of brackets that the caret at `at` is beside, as the parse of `text` has it: a bracket before it, or else
    /// one after it. `None` where it is beside none, or where the text is not parsed.
    pub fn pair_beside(&self, text: &TextSnapshot, at: usize) -> Option<Pair> {
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| Brackets::adjacent(tree, at.min(text.len())))
    }

    /// The innermost pair of brackets that holds the caret at `at`.
    pub fn pair_around(&self, text: &TextSnapshot, at: usize) -> Option<Pair> {
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| Brackets::enclosing(tree, at.min(text.len())))
    }

    /// The byte offset of the opening `(` of the innermost function or macro call whose argument list holds `at`,
    /// or `None` when `at` is outside any call arguments.
    pub fn call_arguments_at(&self, text: &TextSnapshot, at: usize) -> Option<usize> {
        self.engine
            .borrow_mut()
            .with_tree(text, |tree| {
                Brackets::call_arguments(tree, at.min(text.len()))
            })
    }

    /// The styled ranges of a line of code that is shown on its own, such as one of the lines that use a name. It is parsed as it
    /// is, and so is a fragment where the line is: the colors are those of what the parse makes of it. Use a highlighter of its
    /// own for this and not a document's, whose parse each line would replace.
    pub fn snippet(&self, text: &str) -> Vec<StyledRange> {
        let text = TextSnapshot::from_text(text);
        let len = text.len();
        self.engine.borrow_mut().ranges(&text, 0..len)
    }

    /// The styled ranges of `range` of `text`, with nothing focused.
    #[cfg(test)]
    pub fn ranges(&self, text: &TextSnapshot, range: Range<usize>) -> Vec<StyledRange> {
        self.engine.borrow_mut().ranges(text, range)
    }

    /// The styled ranges of `range` as a query of it gives them, without the kept highlight.
    #[cfg(test)]
    pub fn uncached_ranges(&self, text: &TextSnapshot, range: Range<usize>) -> Vec<StyledRange> {
        let mut engine = self.engine.borrow_mut();
        engine.sync(text);
        let range = range.start.min(text.len())..range.end.min(text.len());
        let found = engine.query(text, range.clone());
        engine.rainbowed(clip(found, &range), range)
    }

    /// How many bytes of the text tree-sitter was asked about.
    #[cfg(test)]
    fn queried_bytes(&self) -> usize {
        self.engine.borrow().queried_bytes
    }

    /// How many times the tree was made again from the one before it, and not from scratch.
    #[cfg(test)]
    fn incremental_parses(&self) -> usize {
        self.engine.borrow().incremental_parses
    }
}

/// Maximum byte length of a single injected region (such as `<script>` or `<style>` in HTML,
/// Svelte, or Vue) that is parsed for embedded syntax highlighting.
const MAX_INJECTION_BYTES: usize = 512 * 1024;

/// Runs `grammar`'s injections query over `region` of `text` and appends captures from any
/// embedded language (e.g. TypeScript/JavaScript/CSS inside HTML, Svelte, or Vue) to `found`.
fn collect_injected_captures(
    grammar: &CompiledGrammar,
    root: Node,
    text: &TextSnapshot,
    region: Range<usize>,
    palette: &SyntaxPalette,
    found: &mut Vec<Capture>,
) {
    let Some(inj) = &grammar.injections else {
        return;
    };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(region.clone());
    let mut matches = cursor.matches(&inj.query, root, |node: Node| {
        text.chunks(node.byte_range())
    });
    let mut injections: Vec<(Range<usize>, AppLanguage)> = Vec::new();
    while let Some(matched) = matches.next() {
        let mut content_range = None;
        let mut lang_name: Option<String> = None;
        for prop in inj
            .query
            .property_settings(matched.pattern_index)
        {
            if prop.key.as_ref() == "injection.language"
                && let Some(value) = &prop.value
            {
                lang_name = Some(value.to_string());
            }
        }
        for capture in matched.captures {
            if Some(capture.index) == inj.content_idx {
                content_range = Some(capture.node.byte_range());
            } else if Some(capture.index) == inj.language_idx && lang_name.is_none() {
                lang_name = Some(
                    text.slice(capture.node.byte_range())
                        .into_owned(),
                );
            }
        }
        if let (Some(range), Some(name)) = (content_range, lang_name)
            && !range.is_empty()
            && range.len() <= MAX_INJECTION_BYTES
            && let Some(target_lang) = AppLanguage::from_name(&name)
            && target_lang != grammar.app_language
        {
            // Later injection patterns override earlier ones for the same range (e.g. `<script lang="ts">`
            // overrides the default `<script>` -> `javascript` rule in Svelte/Vue).
            if let Some(existing) = injections.iter_mut().find(|(r, _)| *r == range) {
                existing.1 = target_lang;
            } else {
                injections.push((range, target_lang));
            }
        }
    }
    if injections.is_empty() {
        return;
    }
    let pattern_base = grammar.query.pattern_count() + 1;
    let mut parser = Parser::new();
    for (range, target_lang) in injections {
        let Some(sub_grammar) = grammar::compiled(target_lang) else {
            continue;
        };
        if parser
            .set_language(&sub_grammar.language)
            .is_err()
        {
            continue;
        }
        let slice = text.slice(range.clone());
        let Some(sub_tree) = parser.parse(slice.as_ref(), None) else {
            continue;
        };
        let sub_styles = capture_styles(&sub_grammar.query, palette);
        let local_start = region.start.saturating_sub(range.start);
        let local_end = region
            .end
            .saturating_sub(range.start)
            .min(slice.len());
        if local_start >= local_end {
            continue;
        }
        let mut sub_cursor = QueryCursor::new();
        sub_cursor.set_byte_range(local_start..local_end);
        let mut sub_captures =
            sub_cursor.captures(&sub_grammar.query, sub_tree.root_node(), slice.as_bytes());
        while let Some((matched, index)) = sub_captures.next() {
            let capture = matched.captures[*index];
            if let Some(Some(style)) = sub_styles.get(capture.index as usize) {
                found.push(Capture {
                    range: (range.start + capture.node.start_byte())
                        ..(range.start + capture.node.end_byte()),
                    style: style.clone(),
                    pattern: pattern_base + matched.pattern_index,
                });
            }
        }
    }
}

/// Runs `grammar`'s injections query over `source` (for one-shot highlighting such as diffs).
fn collect_injected_captures_str(
    grammar: &CompiledGrammar,
    root: Node,
    source: &str,
    region: Range<usize>,
    palette: &SyntaxPalette,
    found: &mut Vec<Capture>,
) {
    let Some(inj) = &grammar.injections else {
        return;
    };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(region.clone());
    let mut matches = cursor.matches(&inj.query, root, source.as_bytes());
    let mut injections: Vec<(Range<usize>, AppLanguage)> = Vec::new();
    while let Some(matched) = matches.next() {
        let mut content_range = None;
        let mut lang_name: Option<String> = None;
        for prop in inj
            .query
            .property_settings(matched.pattern_index)
        {
            if prop.key.as_ref() == "injection.language"
                && let Some(value) = &prop.value
            {
                lang_name = Some(value.to_string());
            }
        }
        for capture in matched.captures {
            if Some(capture.index) == inj.content_idx {
                content_range = Some(capture.node.byte_range());
            } else if Some(capture.index) == inj.language_idx
                && lang_name.is_none()
                && let Ok(name) = capture.node.utf8_text(source.as_bytes())
            {
                lang_name = Some(name.to_owned());
            }
        }
        if let (Some(range), Some(name)) = (content_range, lang_name)
            && !range.is_empty()
            && range.len() <= MAX_INJECTION_BYTES
            && let Some(target_lang) = AppLanguage::from_name(&name)
            && target_lang != grammar.app_language
        {
            if let Some(existing) = injections.iter_mut().find(|(r, _)| *r == range) {
                existing.1 = target_lang;
            } else {
                injections.push((range, target_lang));
            }
        }
    }
    if injections.is_empty() {
        return;
    }
    let pattern_base = grammar.query.pattern_count() + 1;
    let mut parser = Parser::new();
    for (range, target_lang) in injections {
        let Some(sub_grammar) = grammar::compiled(target_lang) else {
            continue;
        };
        if parser
            .set_language(&sub_grammar.language)
            .is_err()
        {
            continue;
        }
        let Some(slice) = source.get(range.clone()) else {
            continue;
        };
        let Some(sub_tree) = parser.parse(slice, None) else {
            continue;
        };
        let sub_styles = capture_styles(&sub_grammar.query, palette);
        let mut sub_cursor = QueryCursor::new();
        let mut sub_captures =
            sub_cursor.captures(&sub_grammar.query, sub_tree.root_node(), slice.as_bytes());
        while let Some((matched, index)) = sub_captures.next() {
            let capture = matched.captures[*index];
            if let Some(Some(style)) = sub_styles.get(capture.index as usize) {
                found.push(Capture {
                    range: (range.start + capture.node.start_byte())
                        ..(range.start + capture.node.end_byte()),
                    style: style.clone(),
                    pattern: pattern_base + matched.pattern_index,
                });
            }
        }
    }
}

/// The style `palette` gives each capture of `query`, by the index of the capture.
fn capture_styles(query: &Query, palette: &SyntaxPalette) -> Vec<Option<SpanStyle>> {
    query
        .capture_names()
        .iter()
        .map(|name| palette.style_for(name))
        .collect()
}

struct Engine {
    parser: Parser,
    grammar: Arc<CompiledGrammar>,
    /// The style of each capture of the query, by its index; `None` leaves the text plain.
    styles: Vec<Option<SpanStyle>>,
    /// The palette `styles` were made from.
    palette: SyntaxPalette,
    tree: Option<Tree>,
    /// The text `tree` is the parse of.
    text: TextSnapshot,
    incremental_parses: usize,
    /// The highlight of the part of the text that was asked for, moved over the edits since.
    cache: Option<HighlightCache>,
    /// How many bytes of the text were asked tree-sitter about, which is what the cache is for.
    queried_bytes: usize,
    /// The doc comments rendered as markdown, and which are shown as written (Rust only).
    docs: Option<DocRenderer>,
}

/// A capture that was found: the bytes, its style and the pattern it came from. A later pattern
/// of the query wins where captures overlap, which is how a query makes the specific beat the
/// general.
struct Capture {
    range: Range<usize>,
    style: SpanStyle,
    pattern: usize,
}

impl Engine {
    /// The styled ranges of `range`: the runs that have a byte in it, from what is kept of the highlight
    /// and asked of tree-sitter only for the part that is not kept.
    fn ranges(&mut self, text: &TextSnapshot, range: Range<usize>) -> Vec<StyledRange> {
        if text.len() > MAX_HIGHLIGHTED_BYTES {
            self.tree = None;
            self.cache = None;
            return Vec::new();
        }
        self.sync(text);
        if self.tree.is_none() {
            return Vec::new();
        }
        let range = range.start.min(text.len())..range.end.min(text.len());
        if range.is_empty() {
            return Vec::new();
        }
        self.cover(text, &range);
        let kept = self
            .cache
            .as_ref()
            .map_or_else(Vec::new, |cache| cache.ranges_in(range.clone()));
        self.rainbowed(kept, range)
    }

    /// `ranges`, the runs of `region`, with the brackets in it in the colors of their depth.
    ///
    /// How deep a bracket is depends on the brackets around it, which an edit far from it can change, so the colors are not
    /// kept with the runs: they are made from the tree as it is, for the part that is asked about.
    fn rainbowed(&self, ranges: Vec<StyledRange>, region: Range<usize>) -> Vec<StyledRange> {
        let Some(tree) = &self.tree else {
            return ranges;
        };
        // A run that reaches out of `region` may be several brackets, which are one run while they are the same color: they
        // are told apart over the whole of it, and the pieces that are not in `region` are dropped after.
        let reach = ranges
            .first()
            .map_or(region.start, |run| run.range.start.min(region.start))
            ..ranges
                .last()
                .map_or(region.end, |run| run.range.end.max(region.end));
        let brackets: Vec<(Range<usize>, SpanStyle)> = Brackets::depths(tree, reach)
            .into_iter()
            .map(|(range, depth)| (range, SpanStyle::new().color(self.palette.rainbow(depth))))
            .collect();
        let mut ranges = with_brackets(ranges, brackets);
        ranges.retain(|run| run.range.start < region.end && run.range.end > region.start);
        ranges
    }

    /// Makes the kept highlight cover `range`: asks about the parts of it that it does not.
    fn cover(&mut self, text: &TextSnapshot, range: &Range<usize>) {
        let Some(mut cache) = self.cache.take() else {
            self.cache = Some(self.fresh_cache(text, range));
            return;
        };
        let covered = cache.covered();
        if covered.start <= range.start && range.end <= covered.end {
            self.cache = Some(cache);
            return;
        }
        let touches = range.start <= covered.end && range.end >= covered.start;
        let hull = covered.start.min(range.start)..covered.end.max(range.end);
        if !touches || hull.len() > MAX_CACHED_BYTES {
            // A window far from the last one, or too much to keep: a new start.
            self.cache = Some(self.fresh_cache(text, range));
            return;
        }
        if range.start < covered.start {
            let part = range.start..covered.start;
            let fresh = self.query_clipped(text, &part);
            cache.extend(part, fresh);
        }
        if range.end > covered.end {
            let part = covered.end..range.end;
            let fresh = self.query_clipped(text, &part);
            cache.extend(part, fresh);
        }
        self.cache = Some(cache);
    }

    fn fresh_cache(&mut self, text: &TextSnapshot, range: &Range<usize>) -> HighlightCache {
        let fresh = self.query_clipped(text, range);
        HighlightCache::new(range.clone(), fresh)
    }

    /// The runs of `region`, from tree-sitter, cut at its edges.
    fn query_clipped(&mut self, text: &TextSnapshot, region: &Range<usize>) -> Vec<StyledRange> {
        let found = self.query(text, region.clone());
        clip(found, region)
    }

    /// The runs of the captures that have a byte in `region`, as tree-sitter gives them: the whole of a
    /// run that reaches out of `region` is in them.
    fn query(&mut self, text: &TextSnapshot, region: Range<usize>) -> Vec<StyledRange> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        self.queried_bytes += region.len();
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(region.clone());
        let mut found = Vec::new();
        let mut captures = cursor.captures(&self.grammar.query, tree.root_node(), |node: Node| {
            text.chunks(node.byte_range())
        });
        while let Some((matched, index)) = captures.next() {
            let capture = matched.captures[*index];
            if let Some(Some(style)) = self.styles.get(capture.index as usize) {
                found.push(Capture {
                    range: capture.node.start_byte()..capture.node.end_byte(),
                    style: style.clone(),
                    pattern: matched.pattern_index,
                });
            }
        }
        collect_injected_captures(
            &self.grammar,
            tree.root_node(),
            text,
            region,
            &self.palette,
            &mut found,
        );
        flatten(found)
    }

    /// Moves the kept highlight over the edit that made `text` of the text before it, `old` bytes of the
    /// one replaced by `new` of this, and asks again about what the edit can have changed: the lines it
    /// touched and the next to them, and the parts of the tree that changed shape, which an edit that
    /// opens a string or a comment reaches far from itself.
    fn keep_cache_over(
        &mut self,
        text: &TextSnapshot,
        old: Range<usize>,
        new: Range<usize>,
        changed: Vec<Range<usize>>,
    ) {
        let Some(mut cache) = self.cache.take() else {
            return;
        };
        cache.edited(old, new.len());
        let covered = cache.covered();
        if covered.is_empty() || text.len() == 0 {
            return;
        }
        let last_line = text.line_count() - 1;
        let mut regions: Vec<Range<usize>> = Vec::new();
        for dirty in changed.into_iter().chain([new]) {
            let start = dirty.start.min(text.len());
            let end = dirty.end.min(text.len()).max(start);
            let first = text.byte_to_line(start).saturating_sub(1);
            let last =
                (text.byte_to_line(if end > start { end - 1 } else { start }) + 1).min(last_line);
            let region = text.line_range(first).start.max(covered.start)
                ..text.line_range(last).end.min(covered.end);
            if region.start < region.end {
                regions.push(region);
            }
        }
        regions.sort_by_key(|region| region.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for region in regions {
            match merged.last_mut() {
                Some(last) if region.start <= last.end => last.end = last.end.max(region.end),
                _ => merged.push(region),
            }
        }
        for region in merged {
            let fresh = self.query_clipped(text, &region);
            cache.replace(region, fresh);
        }
        self.cache = Some(cache);
    }

    /// Reads the parse of `text`, made current first: `None` for a text that is not parsed.
    fn with_tree<T>(
        &mut self,
        text: &TextSnapshot,
        read: impl FnOnce(&Tree) -> Option<T>,
    ) -> Option<T> {
        if text.len() > MAX_HIGHLIGHTED_BYTES {
            return None;
        }
        self.sync(text);
        read(self.tree.as_ref()?)
    }

    fn symbols_at(&mut self, text: &TextSnapshot, at: usize) -> Vec<Symbol> {
        let mut chain = Vec::new();
        if text.len() > MAX_HIGHLIGHTED_BYTES {
            return chain;
        }
        self.sync(text);
        let Some(tree) = self.tree.as_ref() else {
            return chain;
        };
        let at = at.min(text.len());
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(at, at);
        while let Some(current) = node {
            chain.extend(Symbol::of(&current, text));
            node = current.parent();
        }
        chain.reverse();
        chain
    }

    fn link_at(&mut self, text: &TextSnapshot, at: usize) -> Option<Range<usize>> {
        if at >= text.len() || text.len() > MAX_HIGHLIGHTED_BYTES {
            return None;
        }
        self.sync(text);
        let node = self
            .tree
            .as_ref()?
            .root_node()
            .descendant_for_byte_range(at, at + 1)?;
        // The leaf the byte is in, and only the kinds of leaf that name something. A string and a comment are leaves of
        // their own kinds, and a keyword has no named kind at all, so none of them is in this list.
        matches!(
            node.kind(),
            "identifier"
                | "type_identifier"
                | "field_identifier"
                | "shorthand_field_identifier"
                | "property_identifier"
        )
        .then(|| node.byte_range())
    }

    fn keyword_at(&mut self, text: &TextSnapshot, at: usize) -> Option<Range<usize>> {
        if at >= text.len() || text.len() > MAX_HIGHLIGHTED_BYTES {
            return None;
        }
        self.sync(text);
        let node = self
            .tree
            .as_ref()?
            .root_node()
            .descendant_for_byte_range(at, at + 1)?;
        // A leaf: a comment or a string has the same word in it, but as part of a leaf of its own kind, and a name is an `identifier`.
        // The grammar names a keyword leaf by the word itself; `mut` is the one it names for what it is.
        (node.child_count() == 0
            && (node.kind() == "mutable_specifier"
                || refractor_docs::keywords::is_keyword(node.kind())))
        .then(|| node.byte_range())
    }

    /// Makes the tree the parse of `text`: from the tree of the text before it, told what changed,
    /// when there is one.
    fn sync(&mut self, text: &TextSnapshot) {
        if self.text.ptr_eq(text) && self.tree.is_some() {
            return;
        }
        let mut reuse = false;
        let mut edit = None;
        match (self.text.diff(text), self.tree.as_mut()) {
            (None, Some(_)) => {
                self.text = text.clone();
                return;
            }
            (Some((old, new)), Some(tree)) => {
                // The blocks shown as written stay on their lines: lines were added or taken out.
                if let Some(docs) = self.docs.as_mut() {
                    let line = self.text.byte_to_line(old.start);
                    let removed = self
                        .text
                        .slice(old.clone())
                        .matches('\n')
                        .count();
                    let inserted = text.slice(new.clone()).matches('\n').count();
                    docs.edited(line, removed, inserted);
                }
                tree.edit(&InputEdit {
                    start_byte: old.start,
                    old_end_byte: old.end,
                    new_end_byte: new.end,
                    start_position: point_at(&self.text, old.start),
                    old_end_position: point_at(&self.text, old.end),
                    new_end_position: point_at(text, new.end),
                });
                reuse = true;
                edit = Some((old, new));
            }
            _ => {}
        }
        let previous = if reuse { self.tree.as_ref() } else { None };
        let parsed = self.parser.parse_with_options(
            &mut |byte, _| text.bytes_from(byte).unwrap_or(&[]),
            previous,
            None,
        );
        // Where the shape of the tree is other than the one the edit was made to.
        let changed: Vec<Range<usize>> = match (&parsed, previous) {
            (Some(tree), Some(before)) => tree
                .changed_ranges(before)
                .map(|range| range.start_byte..range.end_byte)
                .collect(),
            _ => Vec::new(),
        };
        if reuse && parsed.is_some() {
            self.incremental_parses += 1;
        }
        self.tree = parsed;
        self.text = text.clone();
        match edit {
            Some((old, new)) if reuse && self.tree.is_some() => {
                self.keep_cache_over(text, old, new, changed)
            }
            // A tree made from nothing says nothing of what the old one held.
            _ => self.cache = None,
        }
    }
}

/// An item of the text that has a name, as a breadcrumb shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// What kind of item it is, as the keyword that starts it: `fn`, `struct`, `enum`, `trait`, `mod`, `type`, `const`,
    /// `static`, `macro` or `impl`.
    pub kind: &'static str,
    /// What it is called. For an `impl` it is the type, or `Trait for Type`.
    pub name: String,
    /// The bytes of the name to go to: the name of an item, and the type of an `impl`.
    pub target: Range<usize>,
    /// Whether `target` is where the item is defined. It is not for an `impl`, whose type is defined where the server says.
    pub is_definition: bool,
}

impl Symbol {
    /// What to call the item in one line: `fn name`, `impl Trait for Type`.
    pub fn label(&self) -> String {
        format!("{} {}", self.kind, self.name)
    }

    /// The symbol `node` is, if it is an item that has a name.
    fn of(node: &Node, text: &TextSnapshot) -> Option<Self> {
        let (kind, field) = match node.kind() {
            "function_item" => ("fn", "name"),
            "struct_item" => ("struct", "name"),
            "enum_item" => ("enum", "name"),
            "trait_item" => ("trait", "name"),
            "mod_item" => ("mod", "name"),
            "type_item" => ("type", "name"),
            "const_item" => ("const", "name"),
            "static_item" => ("static", "name"),
            "macro_definition" => ("macro", "name"),
            "impl_item" => ("impl", "type"),
            _ => return None,
        };
        let name = node.child_by_field_name(field)?;
        let target = name.byte_range();
        let mut label = text.slice(target.clone()).to_string();
        if kind == "impl"
            && let Some(trait_node) = node.child_by_field_name("trait")
        {
            // `impl Trait for Type` names both; `impl Type` the one.
            label = format!("{} for {label}", text.slice(trait_node.byte_range()));
        }
        Some(Self {
            kind,
            name: label,
            target,
            is_definition: kind != "impl",
        })
    }
}

/// Where the byte `at` is, as tree-sitter says it: the line, and the byte from the line's start.
fn point_at(text: &TextSnapshot, at: usize) -> Point {
    let row = text.byte_to_line(at);
    Point {
        row,
        column: at - text.line_range(row).start,
    }
}

/// Cuts overlapping captures into ranges that do not overlap, each with the style of the capture
/// that wins there (the one of the latest pattern, and of the innermost where patterns tie).
fn flatten(mut captures: Vec<Capture>) -> Vec<StyledRange> {
    if captures.is_empty() {
        return Vec::new();
    }
    captures.sort_by_key(|capture| (capture.range.start, std::cmp::Reverse(capture.range.end)));
    let mut edges: Vec<usize> = captures
        .iter()
        .flat_map(|capture| [capture.range.start, capture.range.end])
        .collect();
    edges.sort_unstable();
    edges.dedup();

    let mut out: Vec<StyledRange> = Vec::with_capacity(edges.len());
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        while next < captures.len() && captures[next].range.start <= start {
            active.push(next);
            next += 1;
        }
        active.retain(|&index| captures[index].range.end > start);
        // Later patterns win; between captures of one pattern, the one that starts later is inside.
        let Some(&winner) = active
            .iter()
            .max_by_key(|&&index| (captures[index].pattern, captures[index].range.start))
        else {
            continue;
        };
        let style = &captures[winner].style;
        // A run of the same capture is one range.
        match out.last_mut() {
            Some(last) if last.range.end == start && last.style == *style => last.range.end = end,
            _ => out.push(StyledRange::new(start..end, style.clone())),
        }
    }
    out
}

/// `ranges`, which are in order and do not overlap, with each of `brackets`, which are too, as a run of its own: a run that
/// has one in it is cut round it, and one that is in no run is a run by itself.
fn with_brackets(
    ranges: Vec<StyledRange>,
    brackets: Vec<(Range<usize>, SpanStyle)>,
) -> Vec<StyledRange> {
    if brackets.is_empty() {
        return ranges;
    }
    let mut out: Vec<StyledRange> = Vec::with_capacity(ranges.len() + brackets.len() * 2);
    let mut next = 0;
    for run in ranges {
        let mut start = run.range.start;
        // Brackets that lie before the run are in no run.
        while next < brackets.len() && brackets[next].0.end <= start {
            out.push(StyledRange::new(
                brackets[next].0.clone(),
                brackets[next].1.clone(),
            ));
            next += 1;
        }
        while next < brackets.len() && brackets[next].0.start < run.range.end {
            let (bracket, style) = &brackets[next];
            if bracket.start > start {
                out.push(StyledRange::new(start..bracket.start, run.style.clone()));
            }
            out.push(StyledRange::new(bracket.clone(), style.clone()));
            start = bracket.end.min(run.range.end);
            next += 1;
        }
        if start < run.range.end {
            out.push(StyledRange::new(start..run.range.end, run.style.clone()));
        }
    }
    for (bracket, style) in &brackets[next..] {
        out.push(StyledRange::new(bracket.clone(), style.clone()));
    }
    out
}

#[cfg(test)]
#[path = "tests/syntax.rs"]
mod tests;
