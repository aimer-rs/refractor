use refractor_base::scratch::Scratch;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn names(of: &BTreeSet<String>) -> Vec<&str> {
    of.iter().map(String::as_str).collect()
}

#[test]
fn a_sheet_has_the_names_of_its_selectors_and_not_colors_numbers_or_pseudo_classes() {
    let sheet = WebFile::of_sheet(
        "/* .no */ .a.b:hover, #top > .c-d_1 { color: #fff; margin: .5em; background: url(x.png) }\r\n@media print { .md\\:flex { } .caf\u{e9} {} }",
    );
    assert_eq!(names(&sheet.defined.classes), ["a", "b", "c-d_1", "caf\u{e9}", "md:flex"]);
    assert_eq!(names(&sheet.defined.ids), ["top"]);
    assert_eq!(WebFile::of_sheet(""), WebFile::default());
}

#[test]
fn a_page_has_the_names_it_uses_the_sheets_it_links_and_the_names_of_its_styles() {
    let page = WebFile::of_page(
        "<link rel=\"stylesheet\" href=\"a.css\"><LINK HREF='b.css' REL='preload stylesheet'><link rel=icon href=i.png>\n<style>.own {} #x {}</style><p CLASS=\"a  b\n c\" id=top>class=\"no\"</p><i class=''></i><!-- <b class=\"no\"> -->",
    );
    assert_eq!(page.sheets, ["a.css", "b.css"]);
    assert_eq!(names(&page.used.classes), ["a", "b", "c"]);
    assert_eq!(names(&page.used.ids), ["top"]);
    assert_eq!(names(&page.defined.classes), ["own"]);
    assert_eq!(names(&page.defined.ids), ["x"]);
    assert_eq!(WebFile::of_page(""), WebFile::default());
}

#[test]
fn an_address_is_from_the_page_or_from_the_root_and_another_site_has_no_file() {
    let of = |address| resolved(address, Path::new("/site/docs/a.html"), Path::new("/site"));
    let file = |path: &str| Some(PathBuf::from(path));
    assert_eq!(of("a.css"), file("/site/docs/a.css"));
    assert_eq!(of("./../css/a.css?v=2#x"), file("/site/css/a.css"));
    assert_eq!(of("/css/a.css"), file("/site/css/a.css"));
    for address in ["https://a.b/c.css", "//a.b/c.css", "data:text/css,a", "", "#x"] {
        assert_eq!(of(address), None, "{address}");
    }
}

#[test]
fn the_names_go_over_the_link_both_ways_and_a_file_that_is_changed_is_read_again() {
    let site = Scratch::new("web-names");
    let root = site.0.clone();
    std::fs::create_dir_all(root.join("css")).unwrap();
    let (page, other, sheet) = (root.join("a.html"), root.join("b.html"), root.join("css/s.css"));
    let text = "<link rel=stylesheet href=css/s.css><link rel=stylesheet href=gone.css><style>.own{}</style><p class=used id=me>";
    std::fs::write(&page, text).unwrap();
    std::fs::write(&other, "<p class=unlinked>").unwrap();
    std::fs::write(&sheet, ".rule {} #it {}").unwrap();
    let listed = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&listed);
    let pages = vec![page.clone(), other];
    let mut index = WebIndex::new(
        root,
        Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            pages.clone()
        }),
    );
    let defined = index.defined_for(&page, text);
    assert_eq!(names(&defined.classes), ["own", "rule"]);
    assert_eq!(names(&defined.ids), ["it"]);
    let used = index.used_with(&sheet);
    assert_eq!(names(&used.classes), ["used"]);
    assert_eq!(names(&used.ids), ["me"]);

    std::fs::write(&sheet, ".another-rule {}").unwrap();
    assert_eq!(names(&index.defined_for(&page, text).classes), ["another-rule", "own"]);
    index.used_with(&sheet);
    assert_eq!(listed.load(Ordering::Relaxed), 1, "the folder is not gone through for each letter");
}

#[test]
fn a_name_is_written_in_a_sheet_with_its_marks_escaped() {
    assert_eq!(escaped("md:w-1/2").as_deref(), Some("md\\:w-1\\/2"));
    assert_eq!(escaped("caf\u{e9}_x").as_deref(), Some("caf\u{e9}_x"));
    assert_eq!(escaped("2col"), None);
}
