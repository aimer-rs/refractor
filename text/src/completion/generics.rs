//! The angle brackets of a generic type, which completing it puts after its name: `Vec` becomes `Vec<>`, with the caret
//! between them.

use super::call::Brackets;
use refractor_lsp::{Item, ItemKind};

/// The rules of completing a generic type.
pub struct Generics;

impl Generics {
    /// The brackets that completing `item` adds where its name is used as a type, or `None` where it takes no
    /// arguments that have to be written. `next` is the byte after the word.
    ///
    /// What a type takes is read from how the server describes it, `Vec<T, A>`. A description that is of another
    /// name is that of what an alias stands for, which says nothing of the alias. Lifetimes are left out where they
    /// can be, so a type that takes only lifetimes is given none, and `Result<(), Error>`, what `fmt::Result` stands
    /// for, has no parameter to give.
    pub fn brackets(item: &Item, next: Option<u8>) -> Option<Brackets> {
        if !matches!(item.kind, ItemKind::Struct | ItemKind::Enum)
            || item.edit.text != item.label
            || next.is_some_and(|next| next == b'<' || Self::is_word(next))
        {
            return None;
        }
        let arguments = item
            .detail
            .as_deref()?
            .strip_prefix(item.label.as_str())?
            .strip_prefix('<')?
            .strip_suffix('>')?;
        // The lifetimes come first, so what follows them is the first that has to be written.
        let first = arguments
            .split(',')
            .map(str::trim)
            .find(|argument| !argument.starts_with('\''))?;
        (!first.is_empty() && first.bytes().all(Self::is_word)).then_some(Brackets {
            pair: "<>",
            caret_inside: true,
        })
    }

    /// Whether `byte` is one of a name. A byte of a character that is not ASCII is taken for one.
    fn is_word(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_lsp::Edit;

    fn described(kind: ItemKind, label: &str, detail: Option<&str>) -> Item {
        Item {
            label: label.to_owned(),
            kind,
            detail: detail.map(str::to_owned),
            label_detail: None,
            sort: label.to_owned(),
            filter: label.to_owned(),
            edit: Edit {
                range: None,
                text: label.to_owned(),
                extra: vec![],
                caret: None,
            },
            resolve: None,
            documentation: None,
            doc_resolve: None,
            deprecated: false,
        }
    }

    fn adds(label: &str, detail: &str) -> bool {
        Generics::brackets(&described(ItemKind::Struct, label, Some(detail)), None).is_some()
    }

    #[test]
    fn a_type_that_takes_arguments_is_given_brackets_with_the_caret_inside() {
        let item = described(ItemKind::Struct, "Vec", Some("Vec<T, A>"));
        let brackets = Generics::brackets(&item, None).expect("a vector is of something");
        assert_eq!((brackets.pair, brackets.caret_inside), ("<>", true));
        let option = described(ItemKind::Enum, "Option", Some("Option<T>"));
        assert!(Generics::brackets(&option, Some(b';')).is_some());
        for (label, detail) in [
            ("Arr", "Arr<N>"),
            ("Ref", "Ref<'b, T>"),
            ("Result", "Result<T, Error>"),
            ("Choice", "Choice<Left, Right>"),
        ] {
            assert!(adds(label, detail), "{detail}");
        }
    }

    #[test]
    fn a_type_that_takes_none_that_have_to_be_written_is_given_no_brackets() {
        for (label, detail) in [
            ("Plain", "Plain"),
            ("Ref", "Ref<'a>"),
            ("Result", "Result<(), Error>"),
            ("Bytes", "Vec<u8, Global>"),
            ("Vec", "VecDeque<T>"),
            ("Vec", ""),
            ("Vec", "Vec<"),
        ] {
            assert!(!adds(label, detail), "{label}: {detail:?}");
        }
        assert!(
            Generics::brackets(&described(ItemKind::Struct, "Vec", None), None).is_none(),
            "nothing is known of it"
        );
    }

    #[test]
    fn only_a_type_is_given_brackets_and_not_where_it_has_them_or_the_word_goes_on() {
        for kind in [ItemKind::Function, ItemKind::Variable, ItemKind::Module] {
            let item = described(kind, "Vec", Some("Vec<T>"));
            assert!(Generics::brackets(&item, None).is_none(), "{kind:?}");
        }
        let item = described(ItemKind::Struct, "Vec", Some("Vec<T>"));
        for next in [b'<', b'd', b'_', b'8'] {
            assert!(
                Generics::brackets(&item, Some(next)).is_none(),
                "{:?}",
                next as char
            );
        }
        let mut written = item.clone();
        written.edit.text = "Vec<u8>".to_owned();
        assert!(
            Generics::brackets(&written, None).is_none(),
            "the server wrote them"
        );
    }
}
