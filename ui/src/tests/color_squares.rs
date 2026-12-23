use super::*;
use refractor_base::scratch::Scratch;

struct Page {
    squares: Rc<ColorSquares>,
    document: Rc<Document>,
    _scratch: Scratch,
}

impl Page {
    fn new(name: &str, text: &str) -> Self {
        let scratch = Scratch::new("color-squares");
        let file = scratch.file(name, text);
        let document = Document::open(1, &file, Rc::new(|| {})).expect("the file opens");
        let completer = Completer::new(document.language, document.controller.clone(), None);
        let squares = ColorSquares::new(Rc::clone(&document), completer);
        let this = Self { squares, document, _scratch: scratch };
        this.read();
        this
    }

    /// Reads the text now, as the other thread does.
    fn read(&self) {
        let colors = WrittenColor::all_in(self.document.language, &self.text());
        self.squares.show(colors, self.document.controller.snapshot());
    }

    fn text(&self) -> String {
        self.document.controller.value().text().to_string()
    }

    /// The colors that the squares are of: the line of each, where it is in the text, and the color.
    fn drawn(&self) -> Vec<(usize, usize, Color)> {
        let text = self.document.controller.snapshot();
        (0..text.line_count())
            .flat_map(|line| {
                let colors = self.squares.of_line(&text, line);
                assert_eq!(self.squares.square_of(&text, line).is_some(), !colors.is_empty());
                colors.into_iter().map(move |color| (line, color.at, color.color))
            })
            .collect()
    }
}

const SHEET: &str = "a { color: #f00; }\nb { color: blue; }\n";

#[test]
fn a_line_has_a_square_of_the_colors_that_are_written_in_it() {
    let page = Page::new("a.css", SHEET);
    assert_eq!(page.drawn(), [(0, 11, Color::RED), (1, 30, Color::BLUE)]);
    let text = page.document.controller.snapshot();
    assert!(page.squares.square_of(&text, 2).is_none(), "the empty last line");
    assert!(page.squares.square_of(&text, 99).is_none(), "no such line");
    assert!(Page::new("b.css", "a { top: 0 }").drawn().is_empty());
    assert!(Page::new("c.css", "").drawn().is_empty());
}

#[test]
fn the_squares_stay_with_their_lines_while_the_text_is_edited_and_not_read_again() {
    let page = Page::new("a.css", "a { color: #f00; }\r\nb { color: blue; }\r\nc { color: lime; }");
    let edit = |range, text: &str| page.document.controller.replace_range(range, text);
    edit(0..0, "/* é */\n\n");
    assert_eq!(page.drawn(), [(2, 21, Color::RED), (3, 41, Color::BLUE), (4, 61, Color::Rgb(0, 255, 0))]);
    let blue = page.text().find("blue").unwrap();
    edit(blue..blue + 4, "none");
    let lines: Vec<usize> = page.drawn().iter().map(|drawn| drawn.0).collect();
    assert!(lines.contains(&4) && !lines.contains(&3), "what was typed over has no square: {lines:?}");
}

#[test]
fn a_press_offers_each_color_of_its_line_as_it_is_written() {
    let page = Page::new("a.css", "a { top: 0; }\nb { background: linear-gradient(#f00, blue, #f00); }\n");
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&opened);
    page.squares.on_open(Rc::new(move |colors, _| *seen.borrow_mut() = colors));
    let spot = FieldSpot { x: 0.0, y: 0.0, width: 10.0, height: 10.0, extent: None };
    page.squares.press(0, spot);
    assert!(opened.borrow().is_empty(), "a line without colors opens nothing");
    page.squares.press(1, spot);
    let colors = opened.borrow().clone();
    let texts: Vec<&str> = colors.iter().map(|color| color.text.as_str()).collect();
    assert_eq!(texts, ["#f00", "blue", "#f00"]);
    colors[2].pick().expect("the last of them").set(Color::GREEN);
    assert!(page.text().contains("(#f00, blue, #"), "only the one that was chosen: {}", page.text());
    assert!(!page.text().contains("blue, #f00"));
}

#[test]
fn what_is_picked_is_written_at_once_and_all_of_it_is_one_undo() {
    let page = Page::new("a.css", SHEET);
    page.document.controller.replace_range(0..0, "/**/");
    let picked = page.squares.pick(15).expect("the red, moved by what was typed");
    assert_eq!(picked.color(), Color::RED);
    for blue in 0..5 {
        picked.set(Color::Rgb(255, 0, blue));
    }
    picked.set(Color::Rgba(1, 2, 3, 128));
    assert_eq!(page.text(), format!("/**/{}", SHEET.replace("#f00", "#01020380")));
    assert_eq!(page.drawn(), [(0, 15, Color::Rgba(1, 2, 3, 128)), (1, 39, Color::BLUE)], "the squares follow without a reading");
    drop(picked);
    page.document.controller.replace_range(0..0, " ");
    assert!(page.document.controller.undo());
    assert!(page.document.controller.undo());
    assert_eq!(page.text(), format!("/**/{SHEET}"), "what was typed before and after is not in it");
}

#[test]
fn escape_takes_back_what_was_picked_and_nothing_where_nothing_was() {
    let page = Page::new("a.css", SHEET);
    page.document.controller.replace_range(0..0, " ");
    page.squares.pick(12).unwrap().take_back();
    assert_eq!(page.text(), format!(" {SHEET}"));
    let picked = page.squares.pick(12).unwrap();
    picked.set(Color::GREEN);
    picked.set(Color::BLUE);
    picked.take_back();
    assert_eq!(page.text(), format!(" {SHEET}"));
}

#[test]
fn a_text_that_was_changed_by_something_else_meanwhile_is_left_alone() {
    let page = Page::new("a.css", SHEET);
    let picked = page.squares.pick(11).unwrap();
    page.document.controller.replace_range(0..19, "");
    let text = page.text();
    picked.set(Color::GREEN);
    picked.take_back();
    assert_eq!(page.text(), text);
}

#[test]
fn a_file_that_is_only_read_is_not_written_in() {
    let page = Page::new("a.css", SHEET);
    page.document.set_read_only(true);
    page.squares.pick(11).unwrap().set(Color::GREEN);
    assert_eq!(page.text(), SHEET);
}

#[test]
fn the_colors_of_the_file_are_offered_once_each() {
    let page = Page::new("a.rs", "let a = (Color::RED, Color::Rgb(255, 0, 0), Color::BLUE);\n");
    assert_eq!(page.squares.colors(), [Color::RED, Color::BLUE]);
    let picked = page.squares.pick(9).unwrap();
    picked.set(Color::Rgb(1, 2, 3));
    assert_eq!(page.text(), "let a = (Color::Rgb(1, 2, 3), Color::Rgb(255, 0, 0), Color::BLUE);\n");
}
