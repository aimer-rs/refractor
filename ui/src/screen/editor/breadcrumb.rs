use super::crumb::{Crumb, Mark};
use crate::components::badge::{Glyph, Hue};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::animation::{ImplicitAnimatedBuilder, curves};
use aimer::input::ControllerListener;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::Theme;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Container, FontStyle, Icons, Key, ProviderHandle, Row,
    SizedBox, State, StateUpdater, StateView, StatefulWidget, Text, Widget,
};
use refractor_lsp::ItemKind;
use refractor_text::document::Document;
use refractor_text::syntax::Symbol;
use refractor_workspace::workspace::{Workspace, notifier};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What the status bar says of where the caret is in the project: the folders from the root, the file, and the items of the file
/// that hold the caret, as `src > main.rs > S AimerApp > fn new()`. A click on a folder or the file shows it in the file tree; a
/// click on an item goes to where it is defined.
///
/// What does not fit in the room it is given is folded into `…` at the start, which shows it again while the pointer is on it.
///
/// It follows the document's controller itself, and is drawn again only when the items change, so typing does not rebuild it.
/// Keyed by the document.
#[derive(Clone, StatefulWidget)]
pub struct Breadcrumb {
    key: Option<Key>,
    document: Rc<Document>,
    /// Where the file is, from the folder.
    path: PathBuf,
    /// How much room the line has, in logical pixels.
    room: f32,
}

impl Breadcrumb {
    pub fn new(document: Rc<Document>, path: PathBuf, room: f32) -> Self {
        Self {
            key: Some(Key::from(("breadcrumb", document.id))),
            document,
            path,
            room,
        }
    }

    /// The room between a crumb and the next, for the chevron.
    const SEPARATOR: f32 = 12.0;
    /// How long what is folded takes to open and to close.
    const UNFOLD: Duration = Duration::from_millis(160);
    /// The text of the crumb that stands for those that do not fit.
    const MORE: &'static str = "\u{2026}";
}

struct BreadcrumbState {
    document: Rc<Document>,
    path: PathBuf,
    room: f32,
    /// What holds the caret, from the outermost. Their places are not kept: the text moves under them as it is typed in, so
    /// a click asks for them again.
    symbols: Vec<Symbol>,
    /// Whether the pointer is on the `…`, which shows what is folded in it.
    unfolded: bool,
    /// Keeps the items following the controller for as long as the line is on screen.
    listener: Option<ControllerListener>,
}

impl BreadcrumbState {
    fn symbols(document: &Document) -> Vec<Symbol> {
        let value = document.controller.value();
        document
            .syntax
            .as_ref()
            .map(|syntax| syntax.symbols_at(&value.snapshot(), value.selection().focus()))
            .unwrap_or_default()
    }
}

impl State<Breadcrumb> for BreadcrumbState {
    fn create(widget: Breadcrumb) -> Self {
        let symbols = Self::symbols(&widget.document);
        Self {
            document: widget.document,
            path: widget.path,
            room: widget.room,
            symbols,
            unfolded: false,
            listener: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        let document = Rc::clone(&self.document);
        self.listener = Some(self.document.controller.listen(move |_| {
            let symbols = Self::symbols(&document);
            updater.try_set_state(move |state| {
                // The places move with each key typed above an item, and the line is not drawn again for that.
                if !same_symbols(&state.symbols, &symbols) {
                    state.symbols = symbols;
                }
            });
        }));
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.path = new.path;
        self.room = new.room;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let items = items(&this.path, &this.symbols);
        let width = |text: &str, size: u32| text_width(ctx, text, size);
        let widths: Vec<f32> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let crumb = Crumb::width(item.mark, width(&item.text, Crumb::TEXT_SIZE));
                if index > 0 {
                    crumb + Breadcrumb::SEPARATOR
                } else {
                    crumb
                }
            })
            .collect();
        let more = Crumb::width(Mark::None, width(Breadcrumb::MORE, Crumb::TEXT_SIZE));
        let folded = first_shown(&widths, more, this.room);

        let trail = Rc::new(Trail {
            theme,
            store,
            document: Rc::clone(&this.document),
            steps: this.path.iter().count(),
            items,
        });
        let mut parts = Vec::with_capacity(2 * trail.items.len() + 1);
        if folded > 0 {
            // What is folded is as wide as the crumbs in it. The `…` gives its room to them as they come, and takes it back
            // as they go, so that the line is the same width at each end and what is between is the animation.
            let hidden: f32 = widths[..folded].iter().sum();
            let (enter, exit) = (this.clone(), this.clone());
            let shown = Rc::clone(&trail);
            parts.push(
                MouseRegion::new()
                    .on_hover_enter(move || enter.set_state(|state| state.unfolded = true))
                    .on_hover_exit(move || {
                        if exit.unfolded {
                            exit.set_state(|state| state.unfolded = false);
                        }
                    })
                    .child(ImplicitAnimatedBuilder::new(
                        if this.unfolded { 1.0_f32 } else { 0.0 },
                        Breadcrumb::UNFOLD,
                        curves::EASE_OUT,
                        move |unfolded| shown.fold(*unfolded, hidden, more, folded),
                    ))
                    .boxed(),
            );
        }
        parts.extend(trail.crumbs(folded..trail.items.len()));

        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children(parts)
    }
}

/// What the crumbs are made of: shared by the ones that are shown, and the ones that are folded and drawn as they come.
struct Trail {
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    document: Rc<Document>,
    /// How many steps the path of the file has, which is how a crumb of it is found among the folders above the file.
    steps: usize,
    items: Vec<Item>,
}

impl Trail {
    /// The crumbs of `range`, each after the chevron that follows the crumb before it.
    fn crumbs(&self, range: std::ops::Range<usize>) -> Vec<AnyWidget> {
        let mut parts = Vec::with_capacity(2 * range.len());
        for index in range {
            if index > 0 {
                parts.push(icon(Icons::CHEVRON_RIGHT, 12, self.theme.muted).boxed());
            }
            parts.push(self.crumb(index));
        }
        parts
    }

    fn crumb(&self, index: usize) -> AnyWidget {
        let item = &self.items[index];
        let go = match item.step {
            Step::Path(at) => {
                // The folder or file that is `at` of the way down the path, which is `steps` long.
                let target = self
                    .document
                    .path
                    .ancestors()
                    .nth(self.steps - 1 - at)
                    .map(Path::to_path_buf);
                go_to_path(self.store.clone(), target)
            }
            Step::Symbol(at) => go_to_symbol(
                self.store.clone(),
                Rc::clone(&self.document),
                at,
                item.symbol_key.clone(),
            ),
        };
        Crumb::new(
            ("crumb", index as i32),
            item.text.clone(),
            item.mark,
            item.quiet,
            go,
        )
        .boxed()
    }

    /// The part of the line that is folded, `unfolded` of the way open (`0.0` is the `…` alone, `1.0` is the crumbs before
    /// `folded`, which are `hidden` wide, alone): it is cut to the room it has, so that what does not fit is not drawn.
    fn fold(&self, unfolded: f32, hidden: f32, more: f32, folded: usize) -> impl Widget + use<> {
        let unfolded = unfolded.clamp(0.0, 1.0);
        let theme = self.theme;
        Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children([
                SizedBox::new()
                    .width(more * (1.0 - unfolded))
                    .box_child(
                        Row::new().children([Container::new()
                            .padding(pad(0, Crumb::PAD as u32, 0, Crumb::PAD as u32))
                            .child(
                                Text::new(Breadcrumb::MORE).text_style(
                                    fonts::ui()
                                        .font_size(Crumb::TEXT_SIZE)
                                        .color(theme.muted),
                                ),
                            )
                            .boxed()]),
                    )
                    .boxed(),
                SizedBox::new()
                    .width(hidden * unfolded)
                    .box_child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .children(self.crumbs(0..folded)),
                    )
                    .boxed(),
            ])
    }
}

/// What a click on a crumb goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The folder or the file that many steps down the path from the folder.
    Path(usize),
    /// The item that many steps down the items that hold the caret.
    Symbol(usize),
}

/// One crumb, as what is known of it before it is measured and drawn.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    step: Step,
    text: String,
    mark: Mark,
    quiet: bool,
    /// The kind and the name of the item the crumb is for, so that a click can tell that it is still the one that is there.
    symbol_key: Option<(&'static str, String)>,
}

/// The crumbs of the line: the folders of `path`, its file, and `symbols`.
fn items(path: &Path, symbols: &[Symbol]) -> Vec<Item> {
    let names: Vec<String> = path
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let last = names.len().saturating_sub(1);
    let mut items: Vec<Item> = names
        .into_iter()
        .enumerate()
        .map(|(at, text)| Item {
            step: Step::Path(at),
            mark: if at == last { Mark::File } else { Mark::None },
            quiet: at != last,
            text,
            symbol_key: None,
        })
        .collect();
    items.extend(
        symbols
            .iter()
            .enumerate()
            .map(|(at, symbol)| Item {
                step: Step::Symbol(at),
                text: if symbol.kind == "fn" {
                    format!("{}()", symbol.name)
                } else {
                    symbol.name.clone()
                },
                mark: Mark::Kind(glyph(symbol.kind)),
                quiet: false,
                symbol_key: Some((symbol.kind, symbol.name.clone())),
            }),
    );
    items
}

/// The badge a kind of item is marked by: the one the menu of completions gives the same thing, as the server says kinds, so that a
/// function is the same green mark here as there. An `impl` is not a thing the server completes, and has a mark of its own.
fn glyph(kind: &str) -> Glyph {
    match kind {
        "fn" => Glyph::of(ItemKind::Function),
        "struct" | "type" => Glyph::of(ItemKind::Struct),
        "enum" => Glyph::of(ItemKind::Enum),
        "trait" => Glyph::of(ItemKind::Interface),
        "mod" => Glyph::of(ItemKind::Module),
        "const" | "static" => Glyph::of(ItemKind::Constant),
        "macro" => Glyph::new("#", Hue::Orange, "macro"),
        "impl" => Glyph::new("I", Hue::Purple, "impl"),
        _ => Glyph::of(ItemKind::Other),
    }
}

/// Whether two lists of items are the same ones, whatever bytes they are at.
fn same_symbols(a: &[Symbol], b: &[Symbol]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.kind == b.kind && a.name == b.name)
}

/// The index of the first crumb that is shown, when `room` is all there is. Crumbs before it are folded into a crumb `more` wide.
/// It is `0` when every crumb fits; the last crumb is always shown, even where it alone is too wide.
///
/// `widths` has the width of each crumb, with the chevron before it for all but the first.
fn first_shown(widths: &[f32], more: f32, room: f32) -> usize {
    let Some(last) = widths.len().checked_sub(1) else {
        return 0;
    };
    if widths.iter().sum::<f32>() <= room {
        return 0;
    }
    let mut shown = more + widths[last];
    let mut first = last;
    while first > 1 && shown + widths[first - 1] <= room {
        first -= 1;
        shown += widths[first];
    }
    first
}

/// How wide `text` is, set in the window's font at `size`, in logical pixels.
pub(super) fn text_width(ctx: &BuildContext, text: &str, size: u32) -> f32 {
    ctx.canvas.measure_text_styled(
        text,
        size as f32 * ctx.scale,
        fonts::ui_family(),
        FontStyle::Normal,
        400,
    ) / ctx.scale
}

/// What a click on a folder or the file does: shows it in the file tree.
fn go_to_path(store: ProviderHandle<Workspace>, target: Option<PathBuf>) -> Rc<dyn Fn()> {
    Rc::new(move || {
        if let Some(target) = &target {
            store.update(|space| {
                space.reveal_in_tree(target);
            });
        }
    })
}

/// What a click on an item does: goes to where the item is defined. An item that is defined by its name goes to its name; an
/// `impl` goes to where the server says its type is, and to the type in the `impl` if it says none.
fn go_to_symbol(
    store: ProviderHandle<Workspace>,
    document: Rc<Document>,
    at: usize,
    key: Option<(&'static str, String)>,
) -> Rc<dyn Fn()> {
    Rc::new(move || {
        // The places are asked for now: the text has moved since the line was drawn, and the item that was at `at` may be gone.
        let symbols = BreadcrumbState::symbols(&document);
        let Some(symbol) = symbols.get(at).filter(|symbol| {
            Some((symbol.kind, symbol.name.as_str()))
                == key
                    .as_ref()
                    .map(|(kind, name)| (*kind, name.as_str()))
        }) else {
            return;
        };
        let (path, target) = (document.path.clone(), symbol.target.clone());
        let show = {
            let (store, path, target) = (store.clone(), path.clone(), target.clone());
            move || {
                let notify = notifier(&store);
                store.update(|space| {
                    let _ = space.go_to_bytes(&path, target, notify);
                });
            }
        };
        if symbol.is_definition {
            show();
            return;
        }
        let lsp = store.read().lsp();
        let go = store.clone();
        lsp.definition(&path, target.start, move |places| {
            match places.and_then(|places| places.into_iter().next()) {
                Some(place) => {
                    let notify = notifier(&go);
                    go.update(|space| {
                        let _ = space.go_to_place(&place, notify);
                    });
                }
                None => show(),
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(kind: &'static str, name: &str, at: usize) -> Symbol {
        Symbol {
            kind,
            name: name.to_owned(),
            target: at..at + name.len(),
            is_definition: kind != "impl",
        }
    }

    #[test]
    fn everything_is_shown_when_it_fits() {
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 14.0, 150.0), 0);
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 14.0, 200.0), 0);
        assert_eq!(first_shown(&[], 14.0, 0.0), 0);
        assert_eq!(
            first_shown(&[500.0], 14.0, 10.0),
            0,
            "one crumb is never folded"
        );
    }

    #[test]
    fn what_does_not_fit_is_folded_from_the_start_and_the_most_that_fits_is_kept() {
        let widths = [40.0, 50.0, 60.0, 70.0];
        // 14 for the fold, and the last two: 14 + 60 + 70.
        assert_eq!(first_shown(&widths, 14.0, 144.0), 2);
        assert_eq!(first_shown(&widths, 14.0, 143.9), 3);
        // One more crumb is kept when its width is there as well: 14 + 50 + 60 + 70.
        assert_eq!(first_shown(&widths, 14.0, 193.9), 2);
        assert_eq!(first_shown(&widths, 14.0, 194.0), 1);
        // With all four it fits as it is, and no fold is needed.
        assert_eq!(first_shown(&widths, 14.0, 219.9), 1);
        assert_eq!(first_shown(&widths, 14.0, 220.0), 0);
    }

    #[test]
    fn the_last_crumb_is_kept_where_there_is_no_room_for_it() {
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 14.0, 0.0), 2);
        assert_eq!(first_shown(&[40.0, 50.0, 60.0], 14.0, -5.0), 2);
    }

    #[test]
    fn the_crumbs_are_the_folders_the_file_and_the_items_that_hold_the_caret() {
        let symbols = [symbol("impl", "AimerApp", 10), symbol("fn", "new", 40)];
        let items = items(Path::new("src/main.rs"), &symbols);
        let shown: Vec<(&str, Mark, bool)> = items
            .iter()
            .map(|item| (item.text.as_str(), item.mark, item.quiet))
            .collect();
        assert_eq!(
            shown,
            [
                ("src", Mark::None, true),
                ("main.rs", Mark::File, false),
                ("AimerApp", Mark::Kind(glyph("impl")), false),
                ("new()", Mark::Kind(glyph("fn")), false),
            ]
        );
        assert_eq!(items[0].step, Step::Path(0));
        assert_eq!(items[1].step, Step::Path(1));
        assert_eq!(items[2].step, Step::Symbol(0));
        assert_eq!(items[3].step, Step::Symbol(1));
        assert_eq!(items[3].symbol_key, Some(("fn", "new".to_owned())));
    }

    #[test]
    fn a_file_outside_any_item_has_only_its_path() {
        let items = items(Path::new("main.rs"), &[]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].mark, Mark::File);
        assert!(super::items(Path::new(""), &[]).is_empty());
    }

    #[test]
    fn the_items_are_the_same_where_only_their_places_differ() {
        let before = [symbol("fn", "new", 40)];
        assert!(same_symbols(&before, &[symbol("fn", "new", 55)]));
        assert!(!same_symbols(&before, &[symbol("fn", "old", 40)]));
        assert!(!same_symbols(&before, &[symbol("struct", "new", 40)]));
        assert!(!same_symbols(&before, &[]));
    }

    #[test]
    fn a_kind_of_item_has_the_badge_the_completions_give_it() {
        assert_eq!(glyph("fn"), Glyph::of(ItemKind::Function));
        assert_eq!(glyph("struct"), Glyph::of(ItemKind::Struct));
        assert_eq!(
            glyph("type"),
            Glyph::of(ItemKind::Struct),
            "as the server says an alias"
        );
        assert_eq!(glyph("trait"), Glyph::of(ItemKind::Interface));
        assert_eq!(glyph("mod"), Glyph::of(ItemKind::Module));
        assert_eq!(glyph("enum"), Glyph::of(ItemKind::Enum));
        assert_eq!(glyph("const"), Glyph::of(ItemKind::Constant));
        assert_eq!(glyph("static"), Glyph::of(ItemKind::Constant));
        assert_eq!(glyph("macro").text, "#");
        assert_eq!(glyph("impl").text, "I");
    }
}
