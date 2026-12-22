use std::path::PathBuf;

use aimer::input::TextEditingController;
use refractor_base::settings::ThemeMode;
use refractor_lsp::{Place, Position, Symbol, SymbolKind};
use refractor_text::syntax::{SyntaxHighlighter, SyntaxPalette};

use super::*;

fn wanted(text: &str, name: &str) -> Wanted {
    let controller = TextEditingController::with_text(text);
    let start = text.rfind(name).expect("the name is there");
    Wanted::at(&controller.snapshot(), start..start + name.len())
}

fn named(name: &str, qualifier: Option<&str>) -> Wanted {
    Wanted {
        name: name.into(),
        qualifier: qualifier.map(str::to_owned),
    }
}

#[test]
fn a_name_is_wanted_with_the_part_of_the_path_before_it() {
    for (text, name, qualifier) in [
        ("alloc::boxed::Box::new_uninit()", "new_uninit", Some("Box")),
        ("a;\nstd::io::_print(x)", "_print", Some("io")),
        ("Vec::<u8>::new()", "new", Some("Vec")),
        ("Vec::<fn() -> u8>::new()", "new", Some("Vec")),
        ("<[_]>::into_vec(x)", "into_vec", None),
        ("<T as Debug>::fmt(x)", "fmt", None),
        ("$crate::panic::panic_2021", "panic_2021", Some("panic")),
        ("crate::run()", "run", None),
        ("Self::new()", "new", None),
        ("::core::fmt", "core", None),
        ("items.len()", "len", None),
        ("é€::née", "née", Some("é€")),
        ("one", "one", None),
    ] {
        assert_eq!(wanted(text, name), named(name, qualifier), "{text:?}");
    }
}

fn written(file: &str, wanted: &Wanted) -> Option<usize> {
    let controller = TextEditingController::with_text(file);
    let syntax = SyntaxHighlighter::rust(SyntaxPalette::for_mode(ThemeMode::Dark));
    wanted.written_in(&controller.snapshot(), &syntax, 0..file.len())
}

#[test]
fn a_name_the_macro_is_written_with_is_found_where_it_is_written() {
    let file = "fn f() { println!(\"{} len\", items.len(), one()); }";
    assert_eq!(
        written(file, &named("len", None)),
        file.rfind("len("),
        "not the one in the string"
    );
    assert_eq!(written(file, &named("one", None)), file.find("one()"));
    assert_eq!(
        written(file, &named("item", None)),
        None,
        "part of a longer name is not it"
    );
    assert_eq!(written(file, &named("_print", Some("io"))), None);
    assert_eq!(
        written(file, &named("len", Some("Vec"))),
        None,
        "another path, another thing"
    );
    let file = "fn f() { vec![Box::new(1)]; }";
    assert_eq!(written(file, &named("new", Some("Box"))), file.find("new"));
    assert_eq!(written(file, &named("new", Some("Rc"))), None);
}

fn symbol(name: &str, container: Option<&str>, path: &str, line: u32) -> Symbol {
    Symbol {
        name: name.into(),
        kind: SymbolKind::Function,
        container: container.map(str::to_owned),
        place: Place {
            path: PathBuf::from(path),
            at: Position { line, character: 0 },
            end: Position { line, character: 1 },
        },
    }
}

#[test]
fn a_definition_is_picked_only_where_one_fits() {
    let symbols = [
        symbol(
            "new_uninit",
            Some("Box<T>"),
            "/r/library/alloc/src/boxed.rs",
            1,
        ),
        symbol("new_uninit", Some("Rc<T>"), "/r/library/alloc/src/rc.rs", 2),
        symbol(
            "new_uninit_slice",
            Some("Box<T>"),
            "/r/library/alloc/src/boxed.rs",
            3,
        ),
    ];
    assert_eq!(
        named("new_uninit", Some("Box")).pick(&symbols),
        Pick::One(&symbols[0])
    );
    assert_eq!(named("new_uninit", None).pick(&symbols), Pick::Several);
    assert_eq!(
        named("new_uninit", Some("Arc")).pick(&symbols),
        Pick::None,
        "another's is not gone to"
    );
    assert_eq!(named("missing", None).pick(&symbols), Pick::None);
    assert_eq!(
        named("new_uninit_slice", None).pick(&symbols),
        Pick::One(&symbols[2])
    );
    assert_eq!(named("new_uninit", None).pick(&[]), Pick::None);
}

#[test]
fn a_module_or_a_crate_before_a_name_is_looked_for_in_the_path_of_the_file() {
    let symbols = [
        symbol("_print", None, "/r/library/std/src/io/stdio.rs", 1),
        symbol(
            "format_args_nl",
            None,
            "/r/library/core/src/macros/mod.rs",
            2,
        ),
        symbol("to_string", None, "/c/serde_json-1.0.2/src/ser.rs", 3),
        symbol("to_string", None, "/c/toml-0.8.0/src/ser.rs", 4),
        symbol("run", None, "/p/src/tasks.rs", 5),
        symbol("run", None, "/p/src/jobs/mod.rs", 6),
    ];
    assert_eq!(
        named("_print", Some("io")).pick(&symbols),
        Pick::One(&symbols[0])
    );
    assert_eq!(
        named("format_args_nl", Some("std")).pick(&symbols),
        Pick::One(&symbols[1]),
        "std gives what core has"
    );
    assert_eq!(
        named("to_string", Some("serde_json")).pick(&symbols),
        Pick::One(&symbols[2])
    );
    assert_eq!(
        named("run", Some("tasks")).pick(&symbols),
        Pick::One(&symbols[4])
    );
    assert_eq!(
        named("run", Some("jobs")).pick(&symbols),
        Pick::One(&symbols[5])
    );
}
