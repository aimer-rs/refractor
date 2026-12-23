//! The two tags of an element as a pair, as an opener and its closer are: for a caret that is in one of them, or between them.

use arborium::tree_sitter::{Node, Tree};

use aimer::input::input::TextSnapshot;

use super::brackets::Pair;
use crate::auto_tag::AutoTag;

/// Finds the tags that go together, in HTML and in the JSX of JavaScript. The halves of the pair are the whole tags, from
/// the `<` to the `>`.
pub(super) struct TagPairs;

impl TagPairs {
    /// The tags of the element that the caret at `caret` is in a tag of, or at the edge of one: of two, the one before it. `None`
    /// for a tag with no other half.
    pub fn adjacent(tree: &Tree, caret: usize) -> Option<Pair> {
        let before = caret
            .checked_sub(1)
            .and_then(|at| Self::tag_at(tree, at));
        let tag = before.or_else(|| Self::tag_at(tree, caret))?;
        Self::pair_of(tag.parent()?)
    }

    /// The tags of the innermost element that holds the caret between them. One that is not closed is passed over.
    pub fn enclosing(tree: &Tree, caret: usize) -> Option<Pair> {
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(caret, caret)?;
        loop {
            if let Some((open, close)) = Self::tags_of(node)
                && open.end_byte() <= caret
                && caret <= close.start_byte()
            {
                return Self::pair_of(node);
            }
            node = node.parent()?;
        }
    }

    /// Where the start tag begins of the innermost element that is open at `at`: one that has no end tag before it. It is of those
    /// called `name`, where one is given.
    ///
    /// The page is being typed, and the parser leaves the tags that it can make no element of side by side: so it is the tags that
    /// are matched here, among what is before `at` at each depth.
    pub fn open_before(tree: &Tree, text: &TextSnapshot, at: usize, name: Option<&str>) -> Option<usize> {
        let mut last = at;
        while last > 0 && text.byte_at(last - 1).is_some_and(|byte| byte.is_ascii_whitespace()) {
            last -= 1;
        }
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(last.checked_sub(1)?, last)?;
        loop {
            let mut open: Vec<(usize, String)> = Vec::new();
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.end_byte() > at {
                    break;
                }
                let called = |tag: Node| {
                    tag.named_child(0)
                        .map(|name| text.slice(name.byte_range()).into_owned())
                        .unwrap_or_default()
                };
                if Self::is_open(child) {
                    let called = called(child);
                    if !AutoTag::is_void(&called) {
                        open.push((child.start_byte(), called));
                    }
                } else if matches!(child.kind(), "end_tag" | "erroneous_end_tag") {
                    let called = called(child);
                    if let Some(closed) = open
                        .iter()
                        .rposition(|(_, name)| name.eq_ignore_ascii_case(&called))
                    {
                        open.truncate(closed);
                    }
                }
            }
            let found = open
                .iter()
                .rev()
                .find(|(_, called)| name.is_none_or(|name| called.eq_ignore_ascii_case(name)));
            if let Some((start, _)) = found {
                return Some(*start);
            }
            node = node.parent()?;
        }
    }

    /// The tag that the byte at `at` is in, if it is in one.
    fn tag_at(tree: &Tree, at: usize) -> Option<Node<'_>> {
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(at, at + 1)?;
        loop {
            if Self::is_open(node) || Self::is_close(node) {
                return Some(node);
            }
            // Code in the value of an attribute of JSX is not the tag.
            if Self::is_element(node) || node.kind() == "jsx_expression" {
                return None;
            }
            node = node.parent()?;
        }
    }

    fn is_open(node: Node) -> bool {
        matches!(node.kind(), "start_tag" | "jsx_opening_element")
    }

    fn is_close(node: Node) -> bool {
        matches!(node.kind(), "end_tag" | "jsx_closing_element")
    }

    fn is_element(node: Node) -> bool {
        matches!(node.kind(), "element" | "script_element" | "style_element" | "jsx_element")
    }

    /// The two tags of `element`, if it is one that has both.
    fn tags_of(element: Node) -> Option<(Node, Node)> {
        if !Self::is_element(element) {
            return None;
        }
        let mut cursor = element.walk();
        cursor.goto_first_child();
        let open = cursor.node();
        cursor.reset(element);
        cursor.goto_last_child();
        let close = cursor.node();
        // The parser puts in a tag of no bytes where one is missing.
        (Self::is_open(open) && Self::is_close(close) && !close.byte_range().is_empty())
            .then_some((open, close))
    }

    fn pair_of(element: Node) -> Option<Pair> {
        let (open, close) = Self::tags_of(element)?;
        let mut depth = 0;
        let mut node = element;
        while let Some(parent) = node.parent() {
            depth += usize::from(Self::is_element(parent));
            node = parent;
        }
        Some(Pair {
            open: open.byte_range(),
            close: close.byte_range(),
            depth,
        })
    }
}

#[cfg(test)]
#[path = "../tests/syntax/tag_pairs.rs"]
mod tests;
