//! Whether a word is the use of the name of a type, after which its arguments may be written.

use arborium::tree_sitter::Tree;

pub(super) struct TypeName;

impl TypeName {
    /// The items whose name is that of a type being made, and not of one being used.
    const DECLARATIONS: [&str; 5] = [
        "struct_item",
        "enum_item",
        "union_item",
        "trait_item",
        "type_item",
    ];

    /// Whether the word that starts at the byte `at` is parsed as the name of a type that is used. The name of a struct that
    /// is built or matched, `Name { .. }`, is not: it is an expression or a pattern, where `Name<>` cannot be written.
    pub(super) fn used_at(tree: &Tree, at: usize) -> bool {
        let Some(name) = tree
            .root_node()
            .descendant_for_byte_range(at, at + 1)
            .filter(|node| node.kind() == "type_identifier" && node.start_byte() == at)
        else {
            return false;
        };
        // The whole of a path, `a::b::Name`, is where the name is.
        let mut whole = name;
        let mut parent = whole.parent();
        while let Some(path) = parent.filter(|node| node.kind() == "scoped_type_identifier") {
            whole = path;
            parent = path.parent();
        }
        parent.is_none_or(|parent| {
            let declares = Self::DECLARATIONS.contains(&parent.kind())
                && parent.child_by_field_name("name") == Some(whole);
            !declares && !matches!(parent.kind(), "struct_expression" | "struct_pattern")
        })
    }
}
