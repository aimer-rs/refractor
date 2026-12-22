use super::*;
use refractor_base::scratch::Scratch;
use std::cell::RefCell;

/// The string at the `|` of `marked`.
fn found_at(marked: &str) -> Option<(Reads, PathFrom, String, String)> {
    let caret = marked.find('|').expect("a caret");
    let text = marked.replacen('|', "", 1);
    let found = IncludeString::at(&TextSnapshot::from_text(&text), caret)?;
    Some((
        found.reads,
        found.from,
        found.folders,
        text[found.start..caret].to_owned(),
    ))
}

/// The string at the `|` of `marked`, for a macro with a path from the file: whether it is code, its folders and the name.
fn at(marked: &str) -> Option<(bool, String, String)> {
    let (reads, from, folders, name) = found_at(marked)?;
    assert_eq!(from, PathFrom::File);
    Some((reads == Reads::Code, folders, name))
}

#[test]
fn the_caret_in_the_string_of_an_include_macro_is_found() {
    let found = |code, folders: &str, name: &str| Some((code, folders.to_owned(), name.to_owned()));
    assert_eq!(at("include!(\"|\")"), found(true, "", ""));
    assert_eq!(at("let a = include_str!(\"ab|"), found(false, "", "ab"));
    assert_eq!(
        at("std::include_bytes!(\"../a b/é/lo-go.p|ng\")"),
        found(false, "../a b/é/", "lo-go.p")
    );
    assert_eq!(
        at("const A: &str = include_str!(\r\n    \"a//b|\"\r\n);"),
        found(false, "a//", "b")
    );
    assert_eq!(
        at("include! {\"x|\"}"),
        found(true, "", "x"),
        "a space may be before the bracket"
    );
    assert_eq!(at("include!{ \"x|\" }"), found(true, "", "x"));
    let long = format!("{} include_str!(\"{}|", "é".repeat(500), "a/".repeat(50));
    assert_eq!(
        at(&long),
        found(false, &"a/".repeat(50), ""),
        "on a long line"
    );
}

#[test]
fn what_is_not_the_string_of_an_include_macro_is_not_found() {
    for marked in [
        "|",
        "include_str!(|",
        "include_str!(\"a\"|)",
        "include_str!(\"\")|",
        "println!(\"a|\")",
        "my_include!(\"a|\")",
        "include_str(\"a|\")",
        "// include_str!(\"a|\")",
        "include_str!(\"a\nb|",
        "include_str!(concat!(\"a|\"))",
        "include_str!(\"a\\n|\")",
    ] {
        assert_eq!(at(marked), None, "{marked:?}");
    }
}

/// What `source` answers with.
fn asked(source: &Rc<dyn Source>) -> Option<Answer> {
    let said = Rc::new(RefCell::new(None));
    let into = Rc::clone(&said);
    source.request(Box::new(move |answer| *into.borrow_mut() = Some(answer)));
    said.take().expect("answered at once")
}

fn project() -> Scratch {
    let scratch = Scratch::new("include");
    for file in [
        "src/main.rs",
        "src/table.rs",
        "src/about.txt",
        "src/Zed.md",
        "src/.secret",
        "src/data/one.bin",
        "assets/logo.svg",
    ] {
        scratch.file(file, "x");
    }
    scratch
}

/// The labels offered at the end of `text` in `src/main.rs`, in the order of their sort texts.
fn offered(scratch: &Scratch, text: &str) -> Vec<String> {
    let controller = TextEditingController::with_text(text);
    controller.select_bytes(text.len(), text.len());
    let source = IncludeSource::new(scratch.0.join("src/main.rs"), controller, None);
    let mut items = asked(&source).expect("files").items;
    items.sort_by(|a, b| a.sort.cmp(&b.sort));
    items
        .into_iter()
        .map(|item| item.label)
        .collect()
}

#[test]
fn the_files_beside_the_file_are_offered_with_the_folders_first_and_the_way_up_last() {
    let scratch = project();
    assert_eq!(
        offered(&scratch, "include_str!(\""),
        ["data/", "about.txt", "main.rs", "table.rs", "Zed.md", "../"]
    );
    assert_eq!(
        offered(&scratch, "include_str!(\"data/"),
        ["one.bin", "../"]
    );
    assert_eq!(
        offered(&scratch, "include_bytes!(\"../"),
        ["assets/", "src/", "../"]
    );
    assert_eq!(
        offered(&scratch, "include_bytes!(\"../assets/lo"),
        ["logo.svg", "../"]
    );
    assert_eq!(
        offered(&scratch, "include_str!(\"gone/"),
        Vec::<String>::new()
    );
}

#[test]
fn code_that_is_included_comes_first_and_a_file_does_not_include_itself() {
    let scratch = project();
    assert_eq!(
        offered(&scratch, "include!(\""),
        ["table.rs", "data/", "about.txt", "Zed.md", "../"]
    );
}

#[test]
fn hidden_files_are_offered_once_a_dot_is_typed() {
    let scratch = project();
    assert!(offered(&scratch, "include_str!(\".").contains(&".secret".to_owned()));
    let controller = TextEditingController::with_text("include_str!(\"");
    controller.select_bytes(14, 14);
    let source = IncludeSource::new(scratch.0.join("src/main.rs"), controller, None);
    assert!(
        asked(&source).expect("files").incomplete,
        "so that the dot asks again"
    );
}

#[test]
fn an_item_takes_the_place_of_the_name_and_a_folder_leaves_the_caret_to_go_on() {
    let scratch = project();
    let controller = TextEditingController::with_text("include_str!(\"");
    controller.select_bytes(14, 14);
    let items = asked(&IncludeSource::new(
        scratch.0.join("src/main.rs"),
        controller,
        None,
    ))
    .expect("files")
    .items;
    let of = |label: &str| {
        items
            .iter()
            .find(|item| item.label == label)
            .expect("offered")
    };
    assert_eq!(
        (
            of("data/").kind,
            of("data/").edit.text.as_str(),
            of("data/").edit.caret
        ),
        (ItemKind::Folder, "data/", Some(5))
    );
    assert_eq!(
        (
            of("about.txt").kind,
            of("about.txt").edit.caret,
            of("about.txt").edit.range.clone()
        ),
        (ItemKind::File, None, None)
    );
}

#[test]
fn elsewhere_the_other_source_is_asked() {
    struct Other(Rc<Cell<u32>>);
    impl Source for Other {
        fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
            self.0.set(self.0.get() + 1);
            done(Some(Answer {
                items: Vec::new(),
                incomplete: false,
            }));
        }
    }
    let count = Rc::new(Cell::new(0));
    let controller = TextEditingController::with_text("let a = b.");
    controller.select_bytes(10, 10);
    let other: Rc<dyn Source> = Rc::new(Other(Rc::clone(&count)));
    let source = IncludeSource::new(
        PathBuf::from("/nowhere/main.rs"),
        controller.clone(),
        Some(other),
    );
    assert!(asked(&source).is_some());
    assert_eq!(count.get(), 1);
    // With no other source, nothing is said, and the keywords are shown.
    let alone = IncludeSource::new(PathBuf::from("/nowhere/main.rs"), controller, None);
    assert!(asked(&alone).is_none());
}

#[test]
fn a_path_joined_to_a_folder_of_the_package_is_found() {
    let found = |reads, from, folders: &str, name: &str| {
        Some((reads, from, folders.to_owned(), name.to_owned()))
    };
    assert_eq!(
        found_at("include!(concat!(env!(\"OUT_DIR\"), \"/gen/b|\"));"),
        found(Reads::Code, PathFrom::OutDir, "/gen/", "b")
    );
    assert_eq!(
        found_at("include_str!(concat!(\r\n    env!(\"CARGO_MANIFEST_DIR\"),\r\n    \"|\"\r\n));"),
        found(Reads::Data, PathFrom::Package, "", "")
    );
    assert_eq!(
        found_at("include_bytes!( concat!( env!( \"OUT_DIR\" ) , r\"/a|"),
        found(Reads::Data, PathFrom::OutDir, "/", "a")
    );
}

#[test]
fn the_path_of_a_module_is_found_in_its_attribute() {
    let found = |folders: &str, name: &str| {
        Some((
            Reads::Module,
            PathFrom::File,
            folders.to_owned(),
            name.to_owned(),
        ))
    };
    assert_eq!(found_at("#[path = \"|\"]\nmod a;"), found("", ""));
    assert_eq!(found_at("    #[path=\"os/un|"), found("os/", "un"));
    assert_eq!(found_at("#[cfg_attr(unix, path = \"u|\")]"), found("", "u"));
    assert_eq!(
        found_at("#[cfg_attr(\n    target_os = \"macos\",\n    path = \"m|\"\n)]"),
        found("", "m")
    );
}

#[test]
fn a_raw_string_is_a_path_too() {
    let data = |name: &str| Some((false, String::new(), name.to_owned()));
    assert_eq!(at("include_str!(r\"a|\")"), data("a"));
    assert_eq!(at("include_str!(r##\"é|\"##)"), data("é"));
    assert_eq!(at("include_str!(er\"a|\")"), None);
    assert_eq!(at("include_str!(#\"a|\")"), None);
}

#[test]
fn other_strings_are_not_paths() {
    for marked in [
        "concat!(env!(\"OUT_DIR\"), \"a|\")",
        "include!(concat!(env!(\"HOME\"), \"/a|\"))",
        "include!(concat!(\"a\", \"b|\"))",
        "include!(env!(\"OUT_DIR|\"))",
        "include!(concat!(env!(\"OUT_DIR|\"), \"\"))",
        "let path = \"a|\";",
        "#[doc = \"a|\"]",
        "#[some_path = \"a|\"]",
        "// #[path = \"a|\"]",
        "#[cfg_attr(unix, doc = \"x\")] foo(a, path = \"a|\")",
        "call(a, path = \"a|\")",
    ] {
        assert_eq!(found_at(marked), None, "{marked:?}");
    }
}

#[test]
fn the_path_of_a_module_offers_folders_and_rust_files_but_not_the_file_itself() {
    let scratch = project();
    assert_eq!(
        offered(&scratch, "#[path = \""),
        ["table.rs", "data/", "../"]
    );
}

#[test]
fn a_path_from_the_package_begins_with_a_slash_that_is_written_with_the_first_name() {
    let scratch = project();
    scratch.file("Cargo.toml", "[package]\nname = \"inc\"\n");
    let text = "include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"";
    assert_eq!(
        offered(&scratch, text),
        ["assets/", "src/", "Cargo.toml", "../"]
    );
    let controller = TextEditingController::with_text(text);
    controller.select_bytes(text.len(), text.len());
    let items = asked(&IncludeSource::new(
        scratch.0.join("src/main.rs"),
        controller,
        None,
    ))
    .expect("files")
    .items;
    let folder = items
        .iter()
        .find(|item| item.label == "assets/")
        .expect("offered");
    assert_eq!(
        (
            folder.edit.text.as_str(),
            folder.edit.caret,
            folder.filter.as_str()
        ),
        ("/assets/", Some(8), "assets/")
    );
    // After the slash it is the name alone, and from the package still.
    assert_eq!(
        offered(&scratch, &format!("{text}/assets/")),
        ["logo.svg", "../"]
    );
    // What is not begun with a slash would be glued to the folder's name.
    assert_eq!(
        offered(&scratch, &format!("{text}assets/")),
        Vec::<String>::new()
    );
}
