//! The ways out of a function before its end, as the parse of the text has them: a `return`, and a `?`.
//!
//! A `return` is early unless it is the last thing that the function, or the closure, does: the last statement of its body, or of a
//! plain block that is the last of it. One in a branch, a loop or a `match` is early, though it may be the last line of the text.
//! A `?` is always early: it leaves with the error where it is written, whatever comes after it, and it is marked on the line of
//! the `?` and not of the start of what it is written after, which may be lines above it.

use std::ops::Range;

use arborium::tree_sitter::{Node, Tree};

/// Where the early returns are.
pub struct EarlyReturns;

impl EarlyReturns {
    /// Whether an early `return`, or a `?`, is in `bytes`, the bytes of a line: a `return` where it begins.
    pub fn begins_in(tree: &Tree, bytes: Range<usize>) -> bool {
        Self::first_in(tree, bytes).is_some()
    }

    /// The bytes of the first of them in `bytes`: a `return` with what it returns, or a `?`.
    pub fn first_in(tree: &Tree, bytes: Range<usize>) -> Option<Range<usize>> {
        if bytes.is_empty() {
            return None;
        }
        Self::search(tree.root_node(), &bytes).map(|node| node.byte_range())
    }

    /// Looks for one in `node`, and in the nodes inside it that reach into `bytes`, and in no other: a long block is not read whole for
    /// a line of it.
    fn search<'tree>(node: Node<'tree>, bytes: &Range<usize>) -> Option<Node<'tree>> {
        if node.kind() == "return_expression"
            && bytes.contains(&node.start_byte())
            && Self::is_early(node)
        {
            return Some(node);
        }
        if node.kind() == "?" && bytes.contains(&node.start_byte()) && Self::is_try(node) {
            return Some(node);
        }
        let mut cursor = node.walk();
        cursor.goto_first_child_for_byte(bytes.start)?;
        loop {
            let child = cursor.node();
            if child.start_byte() >= bytes.end {
                return None;
            }
            if let Some(found) = Self::search(child, bytes) {
                return Some(found);
            }
            if !cursor.goto_next_sibling() {
                return None;
            }
        }
    }

    /// Whether `question`, a `?` token, is the operator of an expression that it ends. A `?` that is a bound (`?Sized`) is a token of
    /// another node. In the arguments of a macro, which are tokens and no expression, it is one that follows what is an expression, and not a
    /// `:` or a `+`, which a bound follows; and in the definition of a macro it is the one of a repetition, which is no way out.
    fn is_try(question: Node<'_>) -> bool {
        let Some(parent) = question.parent() else {
            return false;
        };
        match parent.kind() {
            "try_expression" => true,
            "token_tree" => {
                let follows_an_expression = question.prev_sibling().is_some_and(|before| {
                    !matches!(before.kind(), ":" | "+" | "," | "(" | "[" | "{" | "$")
                });
                let mut above = parent.parent();
                while let Some(node) = above {
                    match node.kind() {
                        "macro_invocation" => return follows_an_expression,
                        "macro_definition" => return false,
                        _ => above = node.parent(),
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// Whether the `return` is followed by something of its function: it goes up through what it ends, and is early where it meets
    /// something that goes on after it.
    fn is_early(ret: Node<'_>) -> bool {
        let mut node = ret;
        while let Some(parent) = node.parent() {
            match parent.kind() {
                // What a statement or a block that is unsafe is made of ends where it does.
                "expression_statement" | "unsafe_block" => {}
                "block" if !Self::ends(parent, node) => return true,
                "block" => {}
                // Where it comes to the function, it ended it. The same of the text that is not in one, which is not a place to leave.
                "function_item" | "closure_expression" | "async_block" | "source_file" => {
                    return false;
                }
                _ => return true,
            }
            node = parent;
        }
        false
    }

    /// Whether `child` is the last of what `block` has: a comment after it is not.
    fn ends(block: Node<'_>, child: Node<'_>) -> bool {
        (0..block.named_child_count() as u32)
            .rev()
            .filter_map(|at| block.named_child(at))
            .find(|node| !node.kind().ends_with("comment"))
            .is_some_and(|last| last.id() == child.id())
    }
}
