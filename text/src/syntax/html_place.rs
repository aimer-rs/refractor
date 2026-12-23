//! What a place in a page of HTML is: its markup, or something that is not.

use std::ops::Range;

use arborium::tree_sitter::Tree;

/// What is written at a place in a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HtmlPlace {
    /// Tags and the words between them.
    Markup,
    /// The JavaScript of a `<script>`.
    Script,
    /// The CSS of a `<style>`.
    Style,
    /// A comment.
    Comment,
}

impl HtmlPlace {
    /// What the bytes `at` are in, as the parse of the page has it.
    pub(super) fn of(tree: &Tree, at: Range<usize>) -> Self {
        let node = tree
            .root_node()
            .descendant_for_byte_range(at.start, at.end);
        match node.map(|node| (node, node.kind())) {
            Some((_, "comment")) => Self::Comment,
            Some((node, "raw_text")) => match node.parent().map(|parent| parent.kind()) {
                Some("script_element") => Self::Script,
                Some("style_element") => Self::Style,
                _ => Self::Markup,
            },
            _ => Self::Markup,
        }
    }
}
