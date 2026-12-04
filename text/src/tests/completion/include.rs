use super::*;
use refractor_base::scratch::Scratch;
use std::cell::RefCell;

/// The string at the `|` of `marked`: whether it is code, its folders, and what is before the name being typed.
fn at(marked: &str) -> Option<(bool, String, String)> {
    let caret = marked.find('|').expect("a caret");
    let text = marked.replacen('|', "", 1);
    let found = IncludeString::at(&TextSnapshot::from_text(&text), caret)?;
    Some((found.code, found.folders, text[found.start..caret].to_owned()))
}

#[test]
fn the_caret_in_the_string_of_an_include_macro_is_found() {
    let found = |code, folders: &str, name: &str| Some((code, folders.to_owned(), name.to_owned()));
    assert_eq!(at("include!(\"|\")"), found(true, "", ""));
    assert_eq!(at("let a = include_str!(\"ab|"), found(false, "", "ab"));
    assert_eq!(at("std::include_bytes!(\"../a b/é/lo-go.p|ng\")"), found(false, "../a b/é/", "lo-go.p"));
    assert_eq!(at("const A: &str = include_str!(\r\n    \"a//b|\"\r\n);"), found(false, "a//", "b"));
    assert_eq!(at("include! {\"x|\"}"), found(true, "", "x"), "a space may be before the bracket");
    assert_eq!(at("include!{ \"x|\" }"), found(true, "", "x"));
    let long = format!("{} include_str!(\"{}|", "é".repeat(500), "a/".repeat(50));
    assert_eq!(at(&long), found(false, &"a/".repeat(50), ""), "on a long line");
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
    for file in ["src/main.rs", "src/table.rs", "src/about.txt", "src/Zed.md", "src/.secret", "src/data/one.bin", "assets/logo.svg"] {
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
    items.into_iter().map(|item| item.label).collect()
}

#[test]
fn the_files_beside_the_file_are_offered_with_the_folders_first_and_the_way_up_last() {
    let scratch = project();
    assert_eq!(
        offered(&scratch, "include_str!(\""),
        ["data/", "about.txt", "main.rs", "table.rs", "Zed.md", "../"]
    );
    assert_eq!(offered(&scratch, "include_str!(\"data/"), ["one.bin", "../"]);
    assert_eq!(offered(&scratch, "include_bytes!(\"../"), ["assets/", "src/", "../"]);
    assert_eq!(offered(&scratch, "include_bytes!(\"../assets/lo"), ["logo.svg", "../"]);
    assert_eq!(offered(&scratch, "include_str!(\"gone/"), Vec::<String>::new());
}

#[test]
fn code_that_is_included_comes_first_and_a_file_does_not_include_itself() {
    let scratch = project();
    assert_eq!(offered(&scratch, "include!(\""), ["table.rs", "data/", "about.txt", "Zed.md", "../"]);
}

#[test]
fn hidden_files_are_offered_once_a_dot_is_typed() {
    let scratch = project();
    assert!(offered(&scratch, "include_str!(\".").contains(&".secret".to_owned()));
    let controller = TextEditingController::with_text("include_str!(\"");
    controller.select_bytes(14, 14);
    let source = IncludeSource::new(scratch.0.join("src/main.rs"), controller, None);
    assert!(asked(&source).expect("files").incomplete, "so that the dot asks again");
}

#[test]
fn an_item_takes_the_place_of_the_name_and_a_folder_leaves_the_caret_to_go_on() {
    let scratch = project();
    let controller = TextEditingController::with_text("include_str!(\"");
    controller.select_bytes(14, 14);
    let items = asked(&IncludeSource::new(scratch.0.join("src/main.rs"), controller, None)).expect("files").items;
    let of = |label: &str| items.iter().find(|item| item.label == label).expect("offered");
    assert_eq!((of("data/").kind, of("data/").edit.text.as_str(), of("data/").edit.caret), (ItemKind::Folder, "data/", Some(5)));
    assert_eq!((of("about.txt").kind, of("about.txt").edit.caret, of("about.txt").edit.range.clone()), (ItemKind::File, None, None));
}

#[test]
fn elsewhere_the_other_source_is_asked() {
    struct Other(Rc<Cell<u32>>);
    impl Source for Other {
        fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
            self.0.set(self.0.get() + 1);
            done(Some(Answer { items: Vec::new(), incomplete: false }));
        }
    }
    let count = Rc::new(Cell::new(0));
    let controller = TextEditingController::with_text("let a = b.");
    controller.select_bytes(10, 10);
    let other: Rc<dyn Source> = Rc::new(Other(Rc::clone(&count)));
    let source = IncludeSource::new(PathBuf::from("/nowhere/main.rs"), controller.clone(), Some(other));
    assert!(asked(&source).is_some());
    assert_eq!(count.get(), 1);
    // With no other source, nothing is said, and the keywords are shown.
    let alone = IncludeSource::new(PathBuf::from("/nowhere/main.rs"), controller, None);
    assert!(asked(&alone).is_none());
}
