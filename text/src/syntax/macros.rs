//! Where a macro is used, as the parse of the text has it: what is asked about to expand it, and what its expansion
//! stands in place of.

use std::ops::Range;

use aimer::input::input::TextSnapshot;
use arborium::tree_sitter::{Node, Tree};

/// How a macro is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroKind {
    /// `name!(..)`, of a function-like macro or of a `macro_rules!` one.
    Call,
    /// An attribute that may be a macro: the server says whether it is.
    Attribute,
    /// A `#[derive(..)]`.
    Derive,
}

/// One use of a macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroSite {
    pub kind: MacroKind,
    /// What it is called: `vec!`, `tokio::main`, `derive(Hello)`.
    pub name: String,
    /// The bytes of the call, or of the attribute alone. Its start tells the site from every other.
    pub head: Range<usize>,
    /// Where the server is asked: at the name of each macro that is used here.
    pub asks: Vec<usize>,
    /// The bytes that the expansion stands in place of: those of `head`, and for an attribute the item it is on too.
    pub replaces: Range<usize>,
}

impl MacroSite {
    /// The use of a macro that the byte `at` of `text` is in, the innermost one.
    pub(super) fn find(tree: &Tree, text: &TextSnapshot, at: usize) -> Option<Self> {
        if at >= text.len() {
            return None;
        }
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(at, at + 1)?;
        loop {
            match node.kind() {
                "macro_invocation" => return Self::call(node, text),
                "attribute_item" => return Self::attribute(node, text),
                _ => node = node.parent()?,
            }
        }
    }

    fn call(node: Node<'_>, text: &TextSnapshot) -> Option<Self> {
        let path = node.child_by_field_name("macro")?;
        Some(Self {
            kind: MacroKind::Call,
            name: format!("{}!", text.slice(path.byte_range())),
            head: node.byte_range(),
            asks: vec![last_name(path)],
            replaces: node.start_byte()..Self::call_end(node),
        })
    }

    /// Where what the call `node` stands for ends. One that stands for items has a `;` that is its own, as no item
    /// that it expands to is followed by one; that of a statement is the statement's.
    fn call_end(node: Node<'_>) -> usize {
        // The grammar wraps a call that is an item, or is at the top of a file.
        let item = match node.parent() {
            Some(wrapper)
                if matches!(
                    wrapper.kind(),
                    "expression_statement" | "macro_invocation_item"
                ) =>
            {
                wrapper
            }
            _ => node,
        };
        let of_items = item
            .parent()
            .is_some_and(|parent| matches!(parent.kind(), "source_file" | "declaration_list"));
        match item.next_sibling() {
            _ if !of_items => node.end_byte(),
            Some(next) if next.kind() == "empty_statement" => next.end_byte(),
            _ => item.end_byte(),
        }
    }

    /// The site of `item`, which is `#[..]`. None for one that is surely no macro, or is on nothing.
    fn attribute(item: Node<'_>, text: &TextSnapshot) -> Option<Self> {
        let mut cursor = item.walk();
        let attribute = item
            .named_children(&mut cursor)
            .find(|child| child.kind() == "attribute")?;
        let path = attribute.named_child(0)?;
        let name = text.slice(path.byte_range()).into_owned();
        match name.as_str() {
            "derive" => Self::derive(item, attribute.child_by_field_name("arguments")?, text),
            // `cfg` is no macro, and what `cfg_attr` gives is not asked about where it is written.
            "cfg" | "cfg_attr" => None,
            _ => {
                let end = match item.parent()? {
                    // The attributes of an item are in the item.
                    list if list.kind() == "attributes" => list.parent()?.end_byte(),
                    // And those of a statement or the like are beside it.
                    _ => {
                        let mut on = item.next_named_sibling()?;
                        while on.kind() == "attribute_item" || on.is_extra() {
                            on = on.next_named_sibling()?;
                        }
                        on.end_byte()
                    }
                };
                Some(Self {
                    kind: MacroKind::Attribute,
                    name,
                    head: item.byte_range(),
                    asks: vec![last_name(path)],
                    replaces: item.start_byte()..end,
                })
            }
        }
    }

    /// The site of a derive whose traits are in the brackets `traits`.
    fn derive(item: Node<'_>, traits: Node<'_>, text: &TextSnapshot) -> Option<Self> {
        let (mut names, mut asks) = (Vec::new(), Vec::new());
        // The path being read: where its last name starts, and all of it.
        let mut read: (Option<usize>, String) = (None, String::new());
        let mut cursor = traits.walk();
        for child in traits.children(&mut cursor) {
            match child.kind() {
                "identifier" | "type_identifier" => {
                    read.0 = Some(child.start_byte());
                    read.1.push_str(&text.slice(child.byte_range()));
                }
                "::" => read.1.push_str("::"),
                "," | ")" => {
                    if let (Some(ask), name) = std::mem::take(&mut read) {
                        asks.push(ask);
                        names.push(name);
                    }
                }
                _ => {}
            }
        }
        (!asks.is_empty()).then(|| Self {
            kind: MacroKind::Derive,
            name: format!("derive({})", names.join(", ")),
            head: item.byte_range(),
            asks,
            replaces: item.byte_range(),
        })
    }
}

/// Where the last name of the path `path` starts, which is where the server is asked about it.
fn last_name(path: Node<'_>) -> usize {
    path.child_by_field_name("name")
        .unwrap_or(path)
        .start_byte()
}

#[cfg(test)]
#[path = "../tests/syntax_macros.rs"]
mod tests;
