//! The languages that are written inside another: the CSS of a `<style>` and the JavaScript of a `<script>`.
//!
//! The grammar of the outer language says where they are, and each is parsed on its own. The parses are kept, and told of
//! the edits, so that a key in a page with a long script costs the part of the script it changed, and not the script.

use std::ops::Range;
use std::sync::Arc;

use aimer::input::input::TextSnapshot;
use arborium::tree_sitter::{
    InputEdit, Node, Parser, Point, QueryCursor, StreamingIterator, Tree,
};
use refractor_base::language::Language;

use super::grammar::{self, CompiledGrammar};
use super::{Capture, SyntaxPalette, capture_styles, names_something, point_at};

/// A stretch of the text that is in another language, and its parse.
struct Part {
    language: Language,
    /// Where it is in the text.
    range: Range<usize>,
    grammar: Arc<CompiledGrammar>,
    /// The parse of the stretch alone, whose places count from its start. `None` until it is asked for.
    tree: Option<Tree>,
    /// Whether the stretch was edited since it was parsed: the tree was told, and is to be made again from itself.
    stale: bool,
}

/// The stretches that were asked about, each with its parse.
pub(super) struct EmbeddedParts {
    parser: Parser,
    parts: Vec<Part>,
}

impl EmbeddedParts {
    /// The longest stretch that is parsed.
    const MAX_BYTES: usize = 512 * 1024;
    /// The most stretches that are kept: the oldest makes room for another.
    const MAX_PARTS: usize = 64;

    pub fn new() -> Self {
        Self {
            parser: Parser::new(),
            parts: Vec::new(),
        }
    }

    /// Forgets every parse: the text is another.
    pub fn clear(&mut self) {
        self.parts.clear();
    }

    /// Moves what is kept over the edit that made `after` of `before`: the bytes `old` of the one are the bytes `new` of
    /// the other. A stretch that the edit reaches out of is forgotten, as it is not known what is left of it.
    pub fn edited(
        &mut self,
        before: &TextSnapshot,
        after: &TextSnapshot,
        old: &Range<usize>,
        new: &Range<usize>,
    ) {
        let moved = |byte: usize| byte - old.end + new.end;
        self.parts.retain_mut(|part| {
            let range = part.range.clone();
            if range.start <= old.start && old.end <= range.end {
                part.range.end = moved(range.end);
                if let Some(tree) = &mut part.tree {
                    let local = |text: &TextSnapshot, at: usize| Self::local_point(text, range.start, at);
                    tree.edit(&InputEdit {
                        start_byte: old.start - range.start,
                        old_end_byte: old.end - range.start,
                        new_end_byte: new.end - range.start,
                        start_position: local(before, old.start),
                        old_end_position: local(before, old.end),
                        new_end_position: local(after, new.end),
                    });
                    part.stale = true;
                }
                true
            } else if old.end <= range.start {
                part.range = moved(range.start)..moved(range.end);
                true
            } else {
                old.start >= range.end
            }
        });
    }

    /// The place of the byte `at` in the stretch that starts at `start`.
    fn local_point(text: &TextSnapshot, start: usize, at: usize) -> Point {
        let (from, to) = (point_at(text, start), point_at(text, at));
        if from.row == to.row {
            Point::new(0, to.column - from.column)
        } else {
            Point::new(to.row - from.row, to.column)
        }
    }

    /// The stretch `range` of `text`, which is in `language`, with its parse made current.
    fn parsed(
        &mut self,
        text: &TextSnapshot,
        range: &Range<usize>,
        language: Language,
    ) -> Option<&Part> {
        let known = self
            .parts
            .iter()
            .position(|part| part.range == *range && part.language == language);
        let at = match known {
            Some(at) => at,
            None => {
                let grammar = grammar::compiled(language)?;
                // What overlaps it was found in the text as it was before.
                self.parts
                    .retain(|part| part.range.end <= range.start || part.range.start >= range.end);
                if self.parts.len() >= Self::MAX_PARTS {
                    self.parts.remove(0);
                }
                self.parts.push(Part {
                    language,
                    range: range.clone(),
                    grammar,
                    tree: None,
                    stale: true,
                });
                self.parts.len() - 1
            }
        };
        let part = &mut self.parts[at];
        if part.stale {
            self.parser
                .set_language(&part.grammar.language)
                .ok()?;
            part.tree = self.parser.parse_with_options(
                &mut |byte, _| {
                    let from = range.start + byte;
                    let bytes = match from < range.end {
                        true => text.bytes_from(from).unwrap_or(&[]),
                        false => &[],
                    };
                    &bytes[..bytes.len().min(range.end.saturating_sub(from))]
                },
                part.tree.as_ref(),
                None,
            );
            part.stale = part.tree.is_none();
        }
        Some(&self.parts[at])
    }

    /// The parse of the stretch `range` of `text`, which is in `language`, made current. Its places count from the start of the
    /// stretch. `None` for one that is too long.
    pub fn tree(
        &mut self,
        text: &TextSnapshot,
        range: &Range<usize>,
        language: Language,
    ) -> Option<&Tree> {
        if range.len() > Self::MAX_BYTES {
            return None;
        }
        self.parsed(text, range, language)?.tree.as_ref()
    }

    /// The name that the byte `at` of `text` is in, in the stretch `range`, which is in `language`.
    pub fn name_at(
        &mut self,
        text: &TextSnapshot,
        range: &Range<usize>,
        language: Language,
        at: usize,
    ) -> Option<Range<usize>> {
        let local = at - range.start;
        let node = self
            .tree(text, range, language)?
            .root_node()
            .descendant_for_byte_range(local, local + 1)?;
        names_something(&node)
            .then(|| range.start + node.start_byte()..range.start + node.end_byte())
    }

    /// Adds to `found` the captures of the languages that are written in `region` of `text`, whose parse as the outer
    /// language `grammar` has the root `root`.
    pub fn collect(
        &mut self,
        grammar: &CompiledGrammar,
        root: Node,
        text: &TextSnapshot,
        region: Range<usize>,
        palette: &SyntaxPalette,
        found: &mut Vec<Capture>,
    ) {
        let pattern_base = grammar.query.pattern_count() + 1;
        for (range, language) in Self::stretches(grammar, root, text, region.clone()) {
            let local = region.start.saturating_sub(range.start)
                ..region.end.min(range.end).saturating_sub(range.start);
            if local.is_empty() {
                continue;
            }
            let Some(part) = self.parsed(text, &range, language) else {
                continue;
            };
            let Some(tree) = &part.tree else {
                continue;
            };
            let styles = capture_styles(&part.grammar.query, palette);
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(local);
            let mut captures =
                cursor.captures(&part.grammar.query, tree.root_node(), |node: Node| {
                    text.chunks(range.start + node.start_byte()..range.start + node.end_byte())
                });
            while let Some((matched, index)) = captures.next() {
                let capture = matched.captures[*index];
                if let Some(Some(style)) = styles.get(capture.index as usize) {
                    found.push(Capture {
                        range: range.start + capture.node.start_byte()
                            ..range.start + capture.node.end_byte(),
                        style: style.clone(),
                        pattern: pattern_base + matched.pattern_index,
                    });
                }
            }
        }
    }

    /// The stretches of `text` that have a byte in `region` and are in another language than `grammar`'s, and which.
    fn stretches(
        grammar: &CompiledGrammar,
        root: Node,
        text: &TextSnapshot,
        region: Range<usize>,
    ) -> Vec<(Range<usize>, Language)> {
        let mut stretches: Vec<(Range<usize>, Language)> = Vec::new();
        let Some(injections) = &grammar.injections else {
            return stretches;
        };
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(region);
        let mut matches = cursor.matches(&injections.query, root, |node: Node| {
            text.chunks(node.byte_range())
        });
        while let Some(matched) = matches.next() {
            let mut content = None;
            let mut name: Option<String> = None;
            for property in injections
                .query
                .property_settings(matched.pattern_index)
            {
                if property.key.as_ref() == "injection.language"
                    && let Some(value) = &property.value
                {
                    name = Some(value.to_string());
                }
            }
            for capture in matched.captures {
                if Some(capture.index) == injections.content_idx {
                    content = Some(capture.node.byte_range());
                } else if Some(capture.index) == injections.language_idx && name.is_none() {
                    name = Some(
                        text.slice(capture.node.byte_range())
                            .into_owned(),
                    );
                }
            }
            if let (Some(range), Some(name)) = (content, name)
                && !range.is_empty()
                && range.len() <= Self::MAX_BYTES
                && let Some(language) = Language::from_name(&name)
                && language != grammar.app_language
            {
                // Later injection patterns override earlier ones for the same range (e.g. `<script lang="ts">`
                // overrides the default `<script>` -> `javascript` rule in Svelte/Vue).
                match stretches.iter_mut().find(|(known, _)| *known == range) {
                    Some(known) => known.1 = language,
                    None => stretches.push((range, language)),
                }
            }
        }
        stretches
    }
}
