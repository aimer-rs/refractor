//! What each keyword of Rust means, for the card that is shown when the pointer rests on one. The language server has no words for a
//! keyword, and these are written here, short: what it does, and a line or two of it used.

mod standard;

pub use self::standard::StdDocs;

use std::sync::OnceLock;

/// What the standard library says of the keywords, once it is known.
static STD: OnceLock<StdDocs> = OnceLock::new();

/// What a card says before the word, as the standard library's own pages do: the word is a keyword, and not a name.
/// (The cards written here have it as a literal, because `concat!` takes nothing else; a test holds the two the same.)
const HEADING: &str = "Keyword";

/// The keywords of Rust that have a card: the words of the language that are written in code, and not those that are reserved and
/// do nothing, or that are values (`true`, `false`) or a pattern (`_`).
pub const WORDS: [&str; 36] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "type", "union", "unsafe", "use",
    "where", "while",
];

/// Whether `word` is one of the [`WORDS`].
pub fn is_keyword(word: &str) -> bool {
    WORDS.contains(&word)
}

/// The card of the keyword `word`, in Markdown: the word and what the standard library says of it, when its sources are known
/// ([`install_std`]), and else what is written here. `None` where it is not one of the [`WORDS`].
pub fn docs(word: &str) -> Option<&'static str> {
    docs_with(STD.get(), word)
}

/// Takes the words of the standard library for the keywords, which are put before what is written here. `false` where there were some
/// already: the first that is given is the one that is kept.
pub fn install_std(docs: StdDocs) -> bool {
    STD.set(docs).is_ok()
}

/// [`docs`], told what the standard library says.
fn docs_with(std: Option<&'static StdDocs>, word: &str) -> Option<&'static str> {
    if !is_keyword(word) {
        return None;
    }
    std.and_then(|std| std.get(word))
        .or_else(|| builtin(word))
}

/// The card of `word` as it is written here, which is short, for where the sources of the standard library are not to be had.
pub fn builtin(word: &str) -> Option<&'static str> {
    macro_rules! card {
        ($word:literal, $said:literal, $example:literal) => {
            Some(concat!(
                "```rust\nKeyword ",
                $word,
                "\n```\n\n",
                $said,
                "\n\n```rust\n",
                $example,
                "\n```"
            ))
        };
    }
    match word {
        "as" => card!(
            "as",
            "Converts a value to another primitive type, cutting it short when it does not fit. In a `use`, it gives the name another name.",
            "let byte = 300_i32 as u8; // 44\nuse std::io::Result as IoResult;"
        ),
        "async" => card!(
            "async",
            "Marks a function or a block that is a future: its body does not run until the future is awaited or polled.",
            "async fn load() -> u32 { 1 }\nlet later = async { load().await + 1 };"
        ),
        "await" => card!(
            "await",
            "Waits for a future to finish, inside an `async` function or block, and gives its value. Other tasks run while it waits.",
            "let value = load().await;"
        ),
        "break" => card!(
            "break",
            "Leaves the innermost loop, or the loop that a label names. In a `loop` it can give the value of the loop.",
            "let found = loop {\n    if ready() { break 42; }\n};\n'outer: for a in 0..3 {\n    for b in 0..3 {\n        if a * b == 2 { break 'outer; }\n    }\n}"
        ),
        "const" => card!(
            "const",
            "Declares a constant, whose value is worked out when the program is built. On a function it says the function can be called in a constant.",
            "const LIMIT: u32 = 3;\nconst fn double(n: u32) -> u32 { n * 2 }"
        ),
        "continue" => card!(
            "continue",
            "Skips the rest of this turn of the innermost loop, or of the loop that a label names, and begins the next.",
            "for n in 0..10 {\n    if n % 2 == 0 { continue; }\n    println!(\"{n}\");\n}"
        ),
        "crate" => card!(
            "crate",
            "The root of the current crate in a path, so that `crate::a::b` starts from the top wherever it is written. In `pub(crate)`, it limits what is visible to this crate.",
            "use crate::config::Settings;\npub(crate) fn helper() {}"
        ),
        "dyn" => card!(
            "dyn",
            "Marks a trait object: a value of any type that implements the trait, whose methods are found when the program runs.",
            "fn draw(shape: &dyn Shape) { shape.draw(); }\nlet shapes: Vec<Box<dyn Shape>> = Vec::new();"
        ),
        "else" => card!(
            "else",
            "The part of an `if` that runs when its condition is false. In `let … else`, it is the block that must leave when the pattern does not match.",
            "let size = if big { 10 } else { 1 };\nlet Some(first) = list.first() else { return };"
        ),
        "enum" => card!(
            "enum",
            "Declares a type that is exactly one of several variants, each of which can hold data.",
            "enum Shape {\n    Dot,\n    Circle(f32),\n    Rect { w: f32, h: f32 },\n}"
        ),
        "extern" => card!(
            "extern",
            "Says that code follows a foreign calling convention, such as C, or is defined in another language. `extern crate` names a crate that is linked.",
            "extern \"C\" fn on_event(code: i32) {}\nunsafe extern \"C\" {\n    fn abs(n: i32) -> i32;\n}"
        ),
        "fn" => card!(
            "fn",
            "Declares a function. In a type, it is the type of a pointer to a function.",
            "fn add(a: i32, b: i32) -> i32 { a + b }\nlet op: fn(i32, i32) -> i32 = add;"
        ),
        "for" => card!(
            "for",
            "Loops over each item of anything that can be iterated. In `impl Trait for Type`, it says which type gets the implementation.",
            "for item in &items {\n    println!(\"{item}\");\n}\nimpl Display for Point { /* … */ }"
        ),
        "if" => card!(
            "if",
            "Runs a block only when its condition is true, and is an expression that gives the value of the block it ran. `if let` runs it when a pattern matches.",
            "if count > 0 { run(); }\nif let Some(name) = user.name() { greet(name); }"
        ),
        "impl" => card!(
            "impl",
            "Gives a type its methods, or implements a trait for it. In a type position, `impl Trait` means some type that implements the trait.",
            "impl Point {\n    fn origin() -> Self { Point { x: 0.0, y: 0.0 } }\n}\nfn shapes() -> impl Iterator<Item = Shape> { /* … */ }"
        ),
        "in" => card!(
            "in",
            "Separates the pattern from what is iterated over, in a `for` loop.",
            "for index in 0..3 {\n    println!(\"{index}\");\n}"
        ),
        "let" => card!(
            "let",
            "Binds a value to a name. The binding cannot be assigned to again unless it is `mut`. With a pattern that can fail, it is used in `if let` and `let … else`.",
            "let total = 3;\nlet mut count = 0;\nlet (x, y) = point;"
        ),
        "loop" => card!(
            "loop",
            "Repeats its block until a `break`. It is an expression, and the value that `break` is given is the value of the loop.",
            "let first = loop {\n    if let Some(n) = next() { break n; }\n};"
        ),
        "match" => card!(
            "match",
            "Compares a value with patterns in order and runs the arm of the first that matches. The arms must cover every possible value.",
            "let area = match shape {\n    Shape::Dot => 0.0,\n    Shape::Circle(r) => 3.14 * r * r,\n    Shape::Rect { w, h } => w * h,\n};"
        ),
        "mod" => card!(
            "mod",
            "Declares a module: a namespace for items, written inline or in a file of the same name.",
            "mod config; // config.rs\nmod tests {\n    use super::*;\n}"
        ),
        "move" => card!(
            "move",
            "Makes a closure or an async block take ownership of the variables it uses, and not borrow them. It is needed when the closure outlives them, as one given to a thread does.",
            "let name = String::from(\"Ada\");\nstd::thread::spawn(move || println!(\"{name}\"));"
        ),
        "mut" => card!(
            "mut",
            "Allows change. A `mut` binding can be assigned to again, and a `&mut` reference gives exclusive access to change what it points to.",
            "let mut count = 0;\ncount += 1;\nfn clear(list: &mut Vec<u32>) { list.clear(); }"
        ),
        "pub" => card!(
            "pub",
            "Makes an item visible outside the module it is in. `pub(crate)`, `pub(super)` and `pub(in path)` limit how far.",
            "pub struct Point { pub x: f32 }\npub(crate) fn helper() {}"
        ),
        "ref" => card!(
            "ref",
            "In a pattern, borrows the part that matches and does not move it out of the value.",
            "if let Some(ref name) = user.name {\n    println!(\"{name}\");\n}"
        ),
        "return" => card!(
            "return",
            "Leaves the function now, with a value. The last expression of a function, with no `;`, is returned without it.",
            "fn sign(n: i32) -> i32 {\n    if n < 0 { return -1; }\n    1\n}"
        ),
        "self" => card!(
            "self",
            "The value a method is called on: `self` takes it, `&self` borrows it and `&mut self` borrows it to change it. In a path, `self::item` is in the current module.",
            "impl Point {\n    fn length(&self) -> f32 { self.x.abs() }\n}\nuse self::shapes::Circle;"
        ),
        "static" => card!(
            "static",
            "Declares an item that lives for the whole run of the program, in one place in memory. A `static mut` can be used only in `unsafe` code.",
            "static GREETING: &str = \"hello\";\nstatic mut COUNTER: u32 = 0;"
        ),
        "struct" => card!(
            "struct",
            "Declares a type that groups values: named fields, a tuple of them, or none.",
            "struct Point { x: f32, y: f32 }\nstruct Meters(f32);\nstruct Marker;"
        ),
        "super" => card!(
            "super",
            "The parent module in a path: `super::item` starts from the module that holds this one. Tests use it to reach what they test.",
            "mod tests {\n    use super::*;\n}"
        ),
        "trait" => card!(
            "trait",
            "Declares a set of methods that types can implement, some with a body that is the default. As a bound, it says what a type must be able to do.",
            "trait Shape {\n    fn area(&self) -> f32;\n}\nfn show(shape: &impl Shape) { println!(\"{}\", shape.area()); }"
        ),
        "type" => card!(
            "type",
            "Gives a type another name, or declares a type that a trait leaves to its implementations.",
            "type Result<T> = std::result::Result<T, Error>;\ntrait Container {\n    type Item;\n}"
        ),
        "union" => card!(
            "union",
            "Declares a type whose fields share the same memory, as in C. Reading a field is `unsafe`, because the compiler cannot know which one was written last.",
            "union Bits {\n    int: u32,\n    float: f32,\n}"
        ),
        "unsafe" => card!(
            "unsafe",
            "Marks code that the compiler cannot check for memory safety: a block, a function that its caller must use with care, or a trait with rules to keep. The writer promises that the rules hold.",
            "let first = unsafe { *ptr };\nunsafe fn read(ptr: *const u8) -> u8 {\n    unsafe { *ptr }\n}"
        ),
        "use" => card!(
            "use",
            "Brings names into scope from a path, so they can be written short. `{a, b}` takes several, `as` renames, and `*` takes all.",
            "use std::collections::{HashMap, HashSet};\nuse std::io::Result as IoResult;"
        ),
        "where" => card!(
            "where",
            "Writes the bounds of generic types after the signature, where a long list is easier to read than inside the angle brackets.",
            "fn show<T>(items: &[T])\nwhere\n    T: Display,\n{\n    /* … */\n}"
        ),
        "while" => card!(
            "while",
            "Repeats its block as long as its condition is true. `while let` repeats it as long as a pattern matches.",
            "while count < 10 { count += 1; }\nwhile let Some(next) = stack.pop() {\n    visit(next);\n}"
        ),
        _ => None,
    }
}

#[cfg(test)]
#[path = "tests/keywords.rs"]
mod tests;
