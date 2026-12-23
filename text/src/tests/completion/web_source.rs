use refractor_base::scratch::Scratch;
use std::cell::RefCell;

use super::*;
use crate::syntax::SyntaxPalette;

/// A server that has `.one` and `div`.
struct Server;

impl Source for Server {
    fn request(&self, done: Box<dyn FnOnce(Option<Answer>)>) {
        let item = |label: &str| {
            let wanted = Wanted { ids: false, selector: false, start: 0 };
            let names = WebNames { classes: [label.to_owned()].into(), ids: Default::default() };
            Item { kind: ItemKind::Keyword, ..wanted.items(&names, 0).remove(0) }
        };
        done(Some(Answer { items: vec![item(".one"), item("div")], incomplete: false }));
    }
}

/// The labels that are offered at the `|` of `text`, the file `name` of the folder `site`.
fn offered(site: &Scratch, name: &str, text: &str, server: bool) -> Option<Vec<String>> {
    let caret = text.find('|').expect("the caret");
    let controller = TextEditingController::with_text(&text.replacen('|', "", 1));
    controller.select_bytes(caret, caret);
    let path = site.0.join(name);
    let language = Language::of_path(&path);
    let page = site.0.join("index.html");
    let source = WebSource::new(
        site.0.clone(),
        path,
        language,
        controller,
        SyntaxHighlighter::for_language(language, SyntaxPalette::dark()),
        Arc::new(move || vec![page.clone()]),
        server.then(|| Rc::new(Server) as Rc<dyn Source>),
    );
    let said = Rc::new(RefCell::new(None));
    let into = Rc::clone(&said);
    source.request(Box::new(move |answer| *into.borrow_mut() = answer));
    said.take()
        .map(|answer: Answer| answer.items.into_iter().map(|item| item.label).collect())
}

fn site(name: &str) -> Scratch {
    let site = Scratch::new(name);
    std::fs::write(
        site.0.join("index.html"),
        "<link rel=stylesheet href=style.css><p class='one two' id=top>",
    )
    .unwrap();
    std::fs::write(site.0.join("style.css"), ".rule {} #it {}").unwrap();
    site
}

#[test]
fn a_class_and_an_id_of_a_page_are_those_of_its_own_styles_and_of_the_sheets_it_links() {
    let site = site("web-source-0");
    let page = |markup: &str| {
        let text = format!("<link rel=stylesheet href=style.css><style>.own {{}}</style>\n{markup}");
        offered(&site, "index.html", &text, false)
    };
    assert_eq!(page("<p class=\"|\">").unwrap(), ["own", "rule"]);
    assert_eq!(page("<p title='x' class = 'a ru|'>").unwrap(), ["own", "rule"]);
    assert_eq!(page("<p id=\"|\">").unwrap(), ["it"]);
    assert_eq!(page("<p title=\"|\">"), None);
    assert_eq!(page("<p class=\"a\" |>"), None);
    assert_eq!(page("<script>x = 'class=\"|\"'</script>"), None);
}

#[test]
fn a_selector_of_a_sheet_has_the_names_of_the_pages_that_link_it() {
    let site = site("web-source-1");
    let sheet = |text: &str| offered(&site, "style.css", text, false);
    assert_eq!(sheet(".|").unwrap(), [".one", ".two"]);
    assert_eq!(sheet("a:hover .o|").unwrap(), [".one", ".two"]);
    assert_eq!(sheet("@media print {\n  b, #t|").unwrap(), ["#top"]);
    assert_eq!(sheet("p:not(.|)").unwrap(), [".one", ".two"]);
    for text in [
        "a { color: #|",
        "a { color:#f|",
        "a { margin: 0 .|",
        "a { background: url(x.|",
        "/* .|",
        "@import 'x.|",
        "a|",
        "|",
    ] {
        assert_eq!(sheet(text), None, "{text}");
    }
    assert_eq!(offered(&site, "other.css", ".|", false), None, "a sheet that no page links");
}

#[test]
fn a_selector_in_a_page_has_the_names_of_the_page_as_it_is_typed() {
    let site = site("web-source-2");
    let page = "<style>\n.|\n</style><p class=\"new\" id=\"n\">";
    assert_eq!(offered(&site, "index.html", page, false).unwrap(), [".new"]);
}

#[test]
fn what_the_server_says_is_kept_and_a_name_that_both_have_is_there_once() {
    let site = site("web-source-3");
    assert_eq!(offered(&site, "style.css", ".|", true).unwrap(), [".one", ".two", "div"]);
    assert_eq!(offered(&site, "style.css", "a|", true).unwrap(), [".one", "div"]);
}
