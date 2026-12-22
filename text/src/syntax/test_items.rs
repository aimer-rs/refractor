//! The test functions and the modules that hold them, as the parse of the text has them: what can be run from the margin.

use std::ops::Range;

use aimer::input::input::TextSnapshot;
use arborium::tree_sitter::{Node, Tree};

/// What a test item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestKind {
    Function,
    Module,
}

/// A test function, or a module of tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestItem {
    pub kind: TestKind,
    /// The bytes of its name.
    pub name: Range<usize>,
}

pub(super) struct TestItems;

impl TestItems {
    /// The last names of the attributes that make a function a test: the built-in one, those of the async runtimes
    /// (`tokio::test`), and of `rstest` and `test_case`.
    const TEST_ATTRIBUTES: [&str; 4] = ["test", "rstest", "test_case", "test_matrix"];

    /// The test item whose name starts in `bytes`, the bytes of a line.
    pub(super) fn named_in(
        tree: &Tree,
        text: &TextSnapshot,
        bytes: Range<usize>,
    ) -> Option<TestItem> {
        if bytes.is_empty() {
            return None;
        }
        Self::search(tree.root_node(), text, &bytes)
    }

    /// Looks in `node` and in the nodes inside it that reach into `bytes`, and in no other: a long block is not read whole for
    /// a line of it.
    fn search(node: Node<'_>, text: &TextSnapshot, bytes: &Range<usize>) -> Option<TestItem> {
        let kind = match node.kind() {
            "function_item" => Some(TestKind::Function),
            "mod_item" => Some(TestKind::Module),
            // What is written in a macro is tokens, not items.
            "token_tree" => return None,
            _ => None,
        };
        if let Some(kind) = kind
            && let Some(name) = node.child_by_field_name("name")
            && bytes.contains(&name.start_byte())
        {
            let is_test = match kind {
                TestKind::Function => Self::is_test_function(node, text),
                TestKind::Module => Self::is_test_module(node, text),
            };
            if is_test {
                return Some(TestItem {
                    kind,
                    name: name.byte_range(),
                });
            }
        }
        let mut cursor = node.walk();
        cursor.goto_first_child_for_byte(bytes.start)?;
        loop {
            let child = cursor.node();
            if child.start_byte() >= bytes.end {
                return None;
            }
            if let Some(found) = Self::search(child, text, bytes) {
                return Some(found);
            }
            if !cursor.goto_next_sibling() {
                return None;
            }
        }
    }

    /// The attributes written on `item`: the grammar holds them, and the comments between them, in a node of the item.
    fn attributes<'tree>(item: Node<'tree>) -> impl Iterator<Item = Node<'tree>> {
        item.child_by_field_name("attributes")
            .into_iter()
            .flat_map(|list| {
                (0..list.named_child_count() as u32).filter_map(move |at| list.named_child(at))
            })
            .filter(|node| node.kind() == "attribute_item")
            .filter_map(|node| node.named_child(0))
    }

    fn is_test_function(item: Node<'_>, text: &TextSnapshot) -> bool {
        Self::attributes(item).any(|attribute| {
            attribute.named_child(0).is_some_and(|path| {
                let last = path.child_by_field_name("name").unwrap_or(path);
                Self::TEST_ATTRIBUTES
                    .iter()
                    .any(|name| Self::is_word(text, last, name))
            })
        })
    }

    /// A module with a body is one of tests where a test is in it. The body of `mod x;` is in another file, so it is one
    /// where it is compiled for tests only.
    fn is_test_module(item: Node<'_>, text: &TextSnapshot) -> bool {
        match item.child_by_field_name("body") {
            Some(body) => Self::holds_a_test(body, text),
            None => Self::attributes(item).any(|attribute| Self::is_cfg_test(attribute, text)),
        }
    }

    /// Whether `body`, the list of the items of a module, has a test function, or a module of tests.
    fn holds_a_test(body: Node<'_>, text: &TextSnapshot) -> bool {
        let mut cursor = body.walk();
        body.named_children(&mut cursor)
            .any(|child| match child.kind() {
                "function_item" => Self::is_test_function(child, text),
                "mod_item" => Self::is_test_module(child, text),
                _ => false,
            })
    }

    /// `#[cfg(test)]`, or `#[cfg(all(test, ..))]`: not `not(test)`, and not a feature that is named `test`.
    fn is_cfg_test(attribute: Node<'_>, text: &TextSnapshot) -> bool {
        let (Some(path), Some(arguments)) = (
            attribute.named_child(0),
            attribute.child_by_field_name("arguments"),
        ) else {
            return false;
        };
        if !Self::is_word(text, path, "cfg") {
            return false;
        }
        let (Some(first), count) = (arguments.named_child(0), arguments.named_child_count()) else {
            return false;
        };
        if count == 1 {
            return Self::is_word(text, first, "test");
        }
        count == 2
            && Self::is_word(text, first, "all")
            && arguments.named_child(1).is_some_and(|all| {
                let mut cursor = all.walk();
                all.named_children(&mut cursor)
                    .any(|name| Self::is_word(text, name, "test"))
            })
    }

    fn is_word(text: &TextSnapshot, node: Node<'_>, word: &str) -> bool {
        let bytes = node.byte_range();
        bytes.len() == word.len() && text.slice(bytes) == word
    }
}

#[cfg(test)]
#[path = "../tests/syntax/test_items.rs"]
mod tests;
