use super::color_picker_popup;
use super::completion_caret::CompletionCaret;
use super::context_menu::{EditorMenu, show_target_menu};
use super::definition::{find_definition, go_to_definition_or_usages};
use super::feature_marker::FeatureMarkers;
use super::gutter_cache::{GutterCache, LineMark};
use super::hover_card::HoverCard;
use super::linked_error;
use super::macro_marker::MacroMarkers;
use super::pointer_track::PointerTrack;
use super::rename_card::RenameCard;
use super::test_menu;
use super::usages_card::UsagesCard;
use crate::components::marker::tinted;
use crate::components::popup::Popup;
use crate::fonts;
use crate::color_squares::ColorSquares;
use crate::hints::{HintColors, Hints};
use crate::hover::{self, HoverCell};
use crate::indent_guides::{Block, GuideStyle, IndentGuides};
use crate::macro_expand::{Links, MacroExpander};
use crate::pane_answers::PaneAnswers;
use crate::problem_lines::{LineColors, ProblemLines};
use crate::rename::RenamePrompt;
use crate::semantic::Semantic;
use crate::theme::CodeTheme;
use crate::usages::{LinkColors, Taken, Usages};
use aimer::events::element::NamedKey;
use aimer::input::input::{
    CaretMark, CaretMarks, GutterMarker, GutterMarkers, HighlightContext, LineBar, LineBars,
    LineLabels, LineNumberAlign, LineNumbers, TextHighlighter, TextHover,
};
use aimer::input::input::{FieldSpot, HoverSpot, TextSnapshot};
use aimer::input::{ControllerListener, TextArea, TextEditingController};
use aimer::style::{LayoutSpacing, TextStyle, Theme};
use aimer::time::Duration;
use aimer::{
    BuildContext, Color, Container, Icons, Key, NumberExt, ProviderContext, ProviderHandle,
    Shortcuts, Stack, State, StateUpdater, StateView, StatefulWidget, Vec2d, Widget,
};
use refractor_base::language::Language;
use refractor_base::settings::{LinkedErrorVisual, Settings, ThemeMode};
use refractor_cargo::highlight::TomlHighlighter;
use refractor_text::auto_indent::AutoIndent;
use refractor_text::auto_pair::AutoPair;
use refractor_text::auto_tag::AutoTag;
use refractor_text::block_comment::BlockComment;
use refractor_text::completion::Completer;
use refractor_text::document::Document;
use refractor_text::find::{highlight_occurrences, occurrence_query};
use refractor_text::indent_unit::IndentUnit;
use refractor_text::line_comment::LineComment;
use refractor_text::param_hint::ParamHintCell;
use refractor_text::syntax::{SyntaxHighlighter, SyntaxPalette};
use refractor_workspace::notifications::Level;
use refractor_workspace::test_run::{TestSpot, run_test};
use refractor_workspace::workspace::{Workspace, notifier};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How wide the column of buttons before the line numbers is.
const MARKER_SIZE: u32 = 10;
/// How wide the bar beside a rendered doc comment is.
const BAR_WIDTH: u32 = 2;

/// One document's code, as a text area. It is keyed by the document, so showing another document
/// makes a text area of its own, and one document keeps its text, caret and undo history in the
/// document for as long as it is open.
#[derive(Clone, StatefulWidget)]
pub struct EditorPane {
    key: Option<Key>,
    document: Rc<Document>,
}

impl EditorPane {
    pub fn new(document: Rc<Document>) -> Self {
        Self {
            key: Some(Key::from(("document", document.id))),
            document,
        }
    }
}

struct EditorPaneState {
    document: Rc<Document>,
    /// Asks for the pane to be built again, which a button in the margin does after it changes how a
    /// doc comment is shown: the highlighter is made again, and so is what it styled.
    updater: Rc<RefCell<Option<StateUpdater<Self>>>>,
    /// How many times a doc comment was toggled: what makes a build differ from the one before.
    toggles: u32,
    /// Watches the caret, for as long as the pane is on screen: asks for the pane to be built again when
    /// the area has to become read-only or editable, and shows a rendered doc comment that an edit
    /// got into as written.
    listener: Option<ControllerListener>,
    /// Whether the last build made the area read-only, for the listener to compare the caret with.
    guarded: Rc<Cell<bool>>,
    /// The text as one snapshot, shared by everything here that reads it line by line.
    snapshots: Rc<SnapshotCache>,
    /// What the margin has beside each line of the text.
    gutter: Rc<GutterCache>,
    /// Offers the keywords of the language as the text is typed. Made with the pane, so each
    /// document has its own menu, and none outlives its pane.
    completer: Rc<Completer>,
    /// Keeps the completer following the controller for as long as the pane is on screen.
    completion_listener: Option<ControllerListener>,
    /// Keeps Shift+Tab the editor's while there is a selection to outdent, for as long as the pane is on screen.
    tab_listener: Option<ControllerListener>,
    /// Watches the caret for the problem about several places to show.
    linked_listener: Option<ControllerListener>,
    /// The card of documentation for the name the pointer rests on. Made with the pane, as the menu is.
    hover: Rc<HoverCell>,
    /// The counts after the definitions, and the list of who uses a name. Made with the pane too.
    usages: Rc<Usages>,
    /// Asks the language server for the counts again when the text has settled, for as long as the pane is on screen.
    usages_listener: Option<ControllerListener>,
    /// The inferred types and the other notes the server has for the lines, drawn in them. Made with the pane too.
    hints: Rc<Hints>,
    /// The squares of the colors that are written in the text, in the margin. Made with the pane too, for a language that has them.
    squares: Option<Rc<ColorSquares>>,
    /// Reads the colors again when the text has settled, for as long as the pane is on screen.
    squares_listener: Option<ControllerListener>,
    /// The colors of names that only the server knows, drawn over the grammar's. Made with the pane too.
    semantic: Rc<Semantic>,
    /// The macros that are shown expanded. Made with the pane; which are open is kept in the document.
    expander: Rc<MacroExpander>,
    /// The lines under what the server says is wrong. Made with the pane too.
    problem_lines: Rc<ProblemLines>,
    /// The question that a rename asks, which is over the text while it is open. Made with the pane too.
    rename: Rc<RenamePrompt>,
    /// The parameter hint bubble shown above the caret while inside a call's arguments.
    param_hint: Rc<ParamHintCell>,
    /// The latest pointer window coordinates over the pane, used to anchor gutter marker menus.
    pointer: Rc<Cell<Vec2d>>,
    /// Where the pane is in the window, as of the latest pointer event over it.
    frame: Rc<Cell<(Vec2d, Vec2d)>>,
    /// Whether this pane has registered its redraw hook with `Workspace`'s shared `FindState`.
    find_watching: Cell<bool>,
    /// Keeps in-editor find matches synced when the document is edited while Find is open.
    find_listener: RefCell<Option<ControllerListener>>,
    /// Semantic TOML color overlay (table headers, crate names, features, versions, booleans).
    toml_hl: Rc<TomlHighlighter>,
    /// Cached `Cargo.toml` version inlays keyed by `(snapshot, fg, bg)` so `Inlays::id()` stays
    /// stable across `EditorPane` rebuilds and never invalidates `TextArea`'s geometry cache.
    cargo_inlays: RefCell<
        Option<(
            TextSnapshot,
            Color,
            Color,
            Option<aimer::input::input::Inlays>,
        )>,
    >,
}

impl State<EditorPane> for EditorPaneState {
    fn create(widget: EditorPane) -> Self {
        let completer = Completer::new(
            widget.document.language,
            widget.document.controller.clone(),
            widget.document.completions(),
        );
        if let Some(syntax) = &widget.document.syntax {
            completer.set_syntax(syntax.clone());
        }
        // What the server said when the document was last shown is drawn until it says otherwise.
        let answers = widget.document.kept_by_view::<PaneAnswers>();
        let squares = ColorSquares::is_for(&widget.document)
            .then(|| ColorSquares::new(Rc::clone(&widget.document), Rc::clone(&completer)));
        Self {
            completer,
            document: widget.document,
            squares,
            squares_listener: None,
            updater: Rc::default(),
            toggles: 0,
            listener: None,
            guarded: Rc::default(),
            snapshots: Rc::default(),
            gutter: Rc::default(),
            completion_listener: None,
            tab_listener: None,
            linked_listener: None,
            hover: Rc::default(),
            usages: Rc::new(Usages::resume(Rc::clone(&answers.usages))),
            usages_listener: None,
            hints: Rc::new(Hints::resume(Rc::clone(&answers.hints))),
            semantic: Rc::new(Semantic::resume(Rc::clone(&answers.semantic))),
            expander: Rc::default(),
            problem_lines: Rc::new(ProblemLines::resume(Rc::clone(&answers.problems))),
            rename: Rc::default(),
            param_hint: Rc::default(),
            pointer: Rc::default(),
            frame: Rc::default(),
            find_watching: Cell::new(false),
            find_listener: RefCell::new(None),
            toml_hl: Rc::default(),
            cargo_inlays: RefCell::new(None),
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        // A rendered doc comment cannot be edited, and only the button in the margin shows it as written.
        // The area is read-only while the caret or the selection is where an edit would change one,
        // which is worked out again when the caret moves, and the pane is built again when that changes.
        if self.document.language == Language::Rust
            && let Some(syntax) = self.document.syntax.clone()
        {
            let controller = self.document.controller.clone();
            let rebuild = updater.clone();
            let guarded = Rc::clone(&self.guarded);
            let snapshots = Rc::clone(&self.snapshots);
            let document = Rc::clone(&self.document);
            self.listener = Some(controller.clone().listen(move |_| {
                if guard_of(&document, &syntax, &snapshots) != guarded.get() {
                    rebuild.try_set_state(|state| state.toggles += 1);
                }
            }));
        }
        self.tab_listener = Some(AutoIndent::hold_tab_while_selected(
            self.document.focus.clone(),
            self.document.controller.clone(),
        ));
        let has_lsp = self.document.completions().is_some()
            && refractor_cargo::schema::ManifestKind::of_document(&self.document).is_none();
        let completer = Rc::clone(&self.completer);
        let completed = Rc::downgrade(&self.document);
        let param_hint = has_lsp.then(|| Rc::clone(&self.param_hint));
        self.completion_listener = Some(
            self.document
                .controller
                .clone()
                .listen(move |_| {
                    // Nothing is offered where nothing can be put in: a read-only file changes when the disk does.
                    if completed
                        .upgrade()
                        .is_some_and(|document| !document.is_read_only())
                    {
                        completer.refresh();
                    }
                    if let Some(param_hint) = &param_hint {
                        param_hint.refresh();
                    }
                }),
        );
        if has_lsp {
            // The pane is built again when the counts come, as what the area draws is made by the build, and the text is
            // asked about again a moment after it stops changing.
            let rebuild = updater.clone();
            self.usages
                .on_labels_change(Popup::redraw_watcher(rebuild, |state| state.toggles += 1));
            // The same for the notes in the lines: the pane is built again when they come, and they are asked for again as the counts are.
            self.hints
                .on_change(Popup::redraw_watcher(updater.clone(), |state| {
                    state.toggles += 1
                }));
            let hints = Rc::clone(&self.hints);
            // And for the colors of the names: the pane is built again, so that the highlight is made again, when they come.
            self.semantic
                .on_change(Popup::redraw_watcher(updater.clone(), |state| {
                    state.toggles += 1
                }));
            let semantic = Rc::clone(&self.semantic);
            // And for the macros that are shown expanded, which are asked about again when the text has settled.
            self.expander
                .on_change(Popup::redraw_watcher(updater.clone(), |state| {
                    state.toggles += 1
                }));
            let expander = Rc::clone(&self.expander);
            // And for the lines under the problems: the pane is built again, which draws them, when what the server says changes.
            self.problem_lines
                .on_change(Popup::redraw_watcher(updater.clone(), |state| {
                    state.toggles += 1
                }));
            if self.document.language == Language::Rust {
                self.linked_listener = Some(linked_error::watch(
                    &self.problem_lines,
                    &self.hover,
                    &self.document.controller,
                    Popup::redraw_watcher(updater.clone(), |state| state.toggles += 1),
                ));
            }
            let (usages, watched) = (Rc::clone(&self.usages), self.document.controller.clone());
            let last = RefCell::new(watched.value());
            self.usages_listener = Some(watched.clone().listen(move |_| {
                // Only a change of the text is one: a move of the caret changes what the controller holds too.
                let now = watched.value();
                if now.same_text(&last.borrow()) {
                    return;
                }
                *last.borrow_mut() = now;
                usages.schedule(Usages::EDIT_DELAY);
                hints.schedule(Hints::EDIT_DELAY);
                semantic.schedule(Semantic::EDIT_DELAY);
                expander.schedule(MacroExpander::EDIT_DELAY);
            }));
            self.usages.schedule(Usages::SHOWN_DELAY);
            self.hints.schedule(Hints::SHOWN_DELAY);
            self.semantic.schedule(Semantic::SHOWN_DELAY);
        } else if refractor_cargo::schema::ManifestKind::of_document(&self.document).is_some() {
            // The lines under what the schema finds wrong: the pane is built again, which draws them, when they change.
            self.problem_lines
                .on_change(Popup::redraw_watcher(updater.clone(), |state| {
                    state.toggles += 1
                }));
        }
        if let Some(squares) = &self.squares {
            squares.on_change(Popup::redraw_watcher(updater.clone(), |state| {
                state.toggles += 1
            }));
            let (squares, watched) = (Rc::clone(squares), self.document.controller.clone());
            squares.schedule(aimer::time::Duration::ZERO);
            let last = RefCell::new(watched.value());
            self.squares_listener = Some(watched.clone().listen(move |_| {
                let now = watched.value();
                if !now.same_text(&last.borrow()) {
                    *last.borrow_mut() = now;
                    squares.schedule(ColorSquares::EDIT_DELAY);
                }
            }));
        }
        // Closures made by the first build hold this cell, which is empty until now.
        *self.updater.borrow_mut() = Some(updater);
    }

    fn adopt_config_from(&mut self, _new: Self) {
        // The same document, shown again: nothing here changes.
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let (font_size, tab_spaces, mode, linked_visual) =
            ctx.select::<Settings, (u32, usize, ThemeMode, LinkedErrorVisual)>(|settings| {
                (
                    settings.font_size(),
                    settings.tab_spaces(),
                    settings.theme(),
                    settings.linked_error_visual(),
                )
            });
        // A page goes on with the indent it has.
        let unit = Rc::new(IndentUnit::new(this.document.language, tab_spaces));
        // Said before anything of the problems is asked for: the lines, the notes and the margin all go by it.
        this.problem_lines.set_visual(
            if this.document.language == Language::Rust {
                linked_visual
            } else {
                LinkedErrorVisual::Off
            },
            theme.marker,
        );
        // The colors of the syntax follow the theme: nothing to do when they already do.
        this.document.set_theme(mode);
        let find = ProviderHandle::<Workspace>::of(ctx)
            .read()
            .find_state();
        if !this.find_watching.replace(true) {
            let weak_updater = Rc::downgrade(&this.updater);
            find.on_change(Rc::new(move || match weak_updater.upgrade() {
                Some(cell) => {
                    if let Some(updater) = cell.borrow().as_ref() {
                        updater.try_set_state(|state| state.toggles += 1);
                    }
                    true
                }
                None => false,
            }));
            let find_sync = Rc::clone(&find);
            let doc = Rc::clone(&this.document);
            let last = RefCell::new(doc.controller.value());
            *this.find_listener.borrow_mut() = Some(this.document.controller.listen(move |_| {
                if !find_sync.is_open() {
                    return;
                }
                let now = doc.controller.value();
                if now.same_text(&last.borrow()) {
                    return;
                }
                *last.borrow_mut() = now;
                find_sync.sync_document(&doc);
            }));
        }
        find.sync_document(&this.document);
        let match_outline = theme.marker.with_alpha(0.45);
        let current_bg = theme.marker.with_alpha(0.32);
        let current_border = theme.marker.with_alpha(0.85);
        let occ_fill = theme.code.with_alpha(0.04);
        let occ_border = theme.code.with_alpha(0.22);
        let doc_id = this.document.id;
        // Rebuild when the file is unlocked. A file that is not to be edited is held so by the area, and by everything
        // here that changes the text without asking the area: the keys it is given first, the shortcuts and the menus.
        let locked = ctx.select::<Workspace, bool>({
            let document = Rc::clone(&this.document);
            move |_| document.is_read_only()
        });
        this.guarded.set(locked);
        // Rebuild when doc-comment rendering is toggled from workspace-level commands (e.g. menu bar).
        let _doc_render_epoch = ctx.select::<Workspace, u64>(|space| space.doc_render_epoch());
        if let Some(syntax) = &this.document.syntax {
            syntax.set_code_size(font_size as f32);
            // A long line of a doc comment wraps to a column that reads well, not to the whole window.
            syntax.set_doc_max_width(Some(
                refractor_docs::doc_comments::DocRenderer::READABLE_WIDTH,
            ));
        }
        let mut area = TextArea::new()
            // The mark of the language server floats over the top-right of the text: the pointer is an arrow there.
            .pointer_holes(Rc::new(|width, _| super::lsp_badge::covered(width))as aimer::input::input::PointerHoles)
            .controller(this.document.controller.clone())
            .focus_node(this.document.focus.clone())
            .read_only(locked)
            .expand(true)
            .min_lines(1)
            .wrap(this.document.language == Language::Markdown)   /* Code scrolls sideways; prose wraps.*/
            .decoration(Color::Transparent)
            .text_style(
                TextStyle::new()
                    .font_family(fonts::code_family())
                    .font_size(font_size)
                    .color(theme.code),
            )
            .selection_color(theme.selection.with_alpha(0.13))
            .selection_radius(CodeTheme::SELECTION_RADIUS)
            .locate_color(theme.marker)     /*The mark that shows where a jump landed is in the color of the theme that marks what is current.*/
            .line_numbers(
                LineNumbers::new()
                    .color(theme.line_number)
                    .active_color(theme.line_number_active)
                    .align(LineNumberAlign::Center) // Numbers are centered in their column, so one and three digit numbers sit on the same axis.
                    .gaps(16, 16),
            )
            .current_line(theme.current_line)
            .tab_spaces(unit.of(&this.snapshots.of(&this.document.controller)))
            .padding([8, 0])
            // The room above the first line and under the last is a margin of the text, which scrolls through it: clipped at the
            // padding it was a dead band of the view, and a rendered block was cut off a few pixels short of the bar below.
            .clip_to_padding(false)
            .context_menu_items(|_| aimer::input::input::ContextMenuExtras::default())
            .context_menu_style(super::context_menu::style(theme));
        // The text loses the focus when the user goes to something else: the files may be saved for that, as the settings say.
        {
            let workspace = ProviderHandle::<Workspace>::of(ctx);
            let focus_workspace = workspace;
            area = area
                .on_focus(move |_: String| {
                    if !focus_workspace
                        .read()
                        .selected_entries
                        .is_empty()
                    {
                        focus_workspace.update(|space| space.clear_selection());
                    }
                })
                .on_blur(move |_: String| {
                    let (auto_save, documents) = {
                        let space = workspace.read();
                        (space.auto_save(), space.documents.clone())
                    };
                    auto_save.focus_lost(&documents);
                });
        }
        if let Some(syntax) = &this.document.syntax {
            let controller = this.document.controller.clone();
            // The build is what the listener compares the caret with, so it is made from the same
            // answer: read-only where an edit would change a rendered comment.
            let guarded = guard_of(&this.document, syntax, &this.snapshots);
            this.guarded.set(guarded);
            area = area.read_only(guarded);
            // Prose is not code: a bracket or a quote typed in markdown is typed as it is, and so is a line made in it.
            let pairs = this.document.language != Language::Markdown;
            // In a page `<` and `>` are the brackets of a tag, which closes itself with another tag.
            let tags = this.document.language == Language::Html;
            let (paired, tag_syntax) = (controller.clone(), syntax.clone());
            let (guard, controller, snapshots) =
                (syntax.clone(), controller, Rc::clone(&this.snapshots));
            let completer = Rc::clone(&this.completer);
            let param_hint_keys = Rc::clone(&this.param_hint);
            // The list of who uses a name takes the arrows, Return and Escape while it is open, and goes to the place that Return chooses.
            let (list_keys, list_store) = (
                Rc::clone(&this.usages),
                ProviderHandle::<Workspace>::of(ctx),
            );
            let fix_card = Rc::clone(&this.hover);
            let expanded = Rc::clone(&this.document);
            let (key_unit, line_unit, line_snapshots, line_controller) = (
                Rc::clone(&unit),
                Rc::clone(&unit),
                Rc::clone(&this.snapshots),
                controller.clone(),
            );
            let page_syntax = syntax.clone();
            area = area.on_key(move |key, modifiers| {
                if modifiers.command() && !modifiers.shift && !modifiers.alt {
                    match key {
                        NamedKey::ArrowLeft => {
                            list_store.update(|space| space.step_tab(-1));
                            return true;
                        }
                        NamedKey::ArrowRight => {
                            list_store.update(|space| space.step_tab(1));
                            return true;
                        }
                        _ => {}
                    }
                }
                if matches!(key, NamedKey::Escape) && !list_store.read().selected_entries.is_empty()
                {
                    list_store.update(|space| space.clear_selection());
                } else if list_store.read().selected_entries.len() > 1 {
                    list_store.update(|space| space.clear_selection());
                }
                // With a card open for a problem, Alt+Shift+Return does its first fix and Alt+Return lists the others.
                if modifiers.alt
                    && !modifiers.ctrl
                    && !modifiers.meta
                    && matches!(key, NamedKey::Enter)
                {
                    if modifiers.shift {
                        if let Some(fix) = fix_card.first_fix() {
                            fix_card.hide();
                            fix.run();
                            return true;
                        }
                    } else if fix_card.has_more_fixes() {
                        fix_card.toggle_expanded();
                        return true;
                    }
                }
                if !(modifiers.alt || modifiers.ctrl || modifiers.meta) {
                    match list_keys.take_key(key) {
                        Taken::No => {}
                        Taken::Yes => return true,
                        Taken::Go(place) => {
                            let notify = notifier(&list_store);
                            list_store.update(|space| {
                                let _ = space.go_to_place(&place, notify);
                            });
                            return true;
                        }
                    }
                }
                // An open menu takes the arrows, Return, Tab and Escape before the text does, and nothing leaves
                // the editor with Escape. When no menu is open, Escape dismisses any active parameter hint.
                if completer.handle_key(key) {
                    return true;
                }
                if matches!(key, NamedKey::Escape) {
                    if list_store.read().find_state().is_open() {
                        list_store.read().close_find();
                        return true;
                    }
                    param_hint_keys.dismiss();
                    return true;
                }
                // Alt, Control and Command make Return and Backspace something else: a word or a line is deleted,
                // and Return is submitted. The edits below are for the plain keys, and for text that may be edited.
                let edits =
                    pairs && !guarded && !(modifiers.alt || modifiers.ctrl || modifiers.meta);
                // Tab over a selection puts a level in front of each line it touches, and Shift+Tab takes one from each. With a caret
                // and no selection the key is the field's. A rendered comment is not edited, and prose is indented too.
                if matches!(key, NamedKey::Tab)
                    && !guarded
                    && !(modifiers.alt || modifiers.ctrl || modifiers.meta)
                {
                    let spaces = key_unit.of(&snapshots.of(&controller));
                    return AutoIndent::apply_shift(&controller, spaces, modifiers.shift);
                }
                let backwards = match key {
                    // Return between an opener and its closer puts the closer on a line of its own.
                    NamedKey::Enter => {
                        let spaces = key_unit.of(&snapshots.of(&controller));
                        return edits
                            && (tags && AutoTag::apply_return(&controller, &page_syntax, spaces)
                                || AutoIndent::apply_return(&controller, spaces));
                    }
                    NamedKey::Backspace => true,
                    NamedKey::Delete => false,
                    _ => return false,
                };
                // Backspace and Delete at the edge of a comment join the code beside it to the comment,
                // which the caret there does not say.
                let (text, selection) = (
                    snapshots.of(&controller),
                    controller.value().selection().range(),
                );
                if guard.refuses_deletion(&text, selection.clone(), backwards)
                    || expanded
                        .expansions
                        .refuses_deletion(&text, &guard, selection, backwards)
                {
                    return true;
                }
                // Backspace between an opener and the closer typed with it takes both, and in a line of only blanks
                // it takes the line.
                edits
                    && backwards
                    && (AutoPair::apply_backspace(&controller)
                        || AutoIndent::apply_backspace(&controller))
            });
            if pairs {
                // A bracket or a quote that is typed closes itself, and is stepped over when it is typed again.
                area = area.on_text_input(move |typed| {
                    if tags && AutoTag::owns(typed) {
                        AutoTag::apply_typed(&paired, &tag_syntax, typed)
                    } else {
                        AutoPair::apply_typed(&paired, typed)
                    }
                });
            }
            // What the grammar colors, with semantic tokens overlaid, unused code grayed out,
            // and find matches (or caret/selection occurrences) highlighted in place without
            // rebuilding the pane so the smooth caret keeps gliding.
            let layer = Rc::clone(&this.semantic);
            let unused = Rc::clone(&this.problem_lines);
            let find_hl = Rc::clone(&find);
            let is_toml = this.document.language == Language::Toml;
            let toml_hl = Rc::clone(&this.toml_hl);
            let unused_color = theme.code.with_alpha(0.07);
            area = area.highlighter(syntax.highlighter_over_with_context(
                move |runs, text, range, context| {
                    let runs = if is_toml {
                        toml_hl.overlay(runs, text, range.clone(), mode)
                    } else {
                        layer.overlay(runs, text, range.clone())
                    };
                    let runs = unused.dim_unused(runs, text, range.clone(), unused_color);
                    if find_hl.is_open() {
                        find_hl.highlight(
                            doc_id,
                            runs,
                            range,
                            match_outline,
                            current_bg,
                            current_border,
                        )
                    } else if let Some(query) = context
                        .selection()
                        .and_then(|sel| occurrence_query(text, sel))
                    {
                        highlight_occurrences(runs, text, &query, range, occ_fill, occ_border)
                    } else {
                        runs
                    }
                },
            ));
            // The caret carries the menu and parameter hint bubble, so both stay with the insertion point.
            let menu = Rc::clone(this.completer.menu());
            let param_hint = Rc::clone(&this.param_hint);
            area = area.caret(move |context| {
                CompletionCaret::new(
                    context,
                    Rc::clone(&menu),
                    Rc::clone(&param_hint),
                    theme.code,
                    mode,
                )
            });
            area = area.gutter_markers(gutter_markers(
                &this,
                theme,
                ProviderHandle::<Workspace>::of(ctx),
                ProviderHandle::<Settings>::of(ctx),
            ));

            // Return in a Rust doc comment goes on with `///`: in a rendered block the marker is out of
            // sight, and a plain new line would end the comment without anyone seeing it.
            // Anywhere else a new line is as deep as the one before it, and a level deeper in a block.
            let is_rust = this.document.language == Language::Rust;
            area = area.line_break_prefix(move |before| {
                is_rust
                    .then(|| refractor_docs::doc_comments::continuation(before))
                    .flatten()
                    .or_else(|| {
                        let spaces = line_unit.of(&line_snapshots.of(&line_controller));
                        pairs.then(|| AutoIndent::continuation(before, spaces))
                    })
            });
            area = area.line_bars(line_bars(&this, mode, font_size, unit));
            if pairs {
                // The bracket the caret is beside is boxed with the one it matches, and a tag with the one that
                // closes it, in the color of how deep they are, and the two are marked for a moment when the caret comes to them.
                let (marked, palette) = (syntax.clone(), SyntaxPalette::for_mode(mode));
                area = area.caret_marks(CaretMarks::new(move |text, selection| {
                    if !selection.is_empty() {
                        return Vec::new();
                    }
                    marked
                        .pair_beside(text, selection.start)
                        .map_or_else(Vec::new, |pair| {
                            let color = palette.rainbow(pair.depth);
                            vec![
                                CaretMark::new(pair.open, color),
                                CaretMark::new(pair.close, color),
                            ]
                        })
                }));
            }
            // A rendered doc comment is its markdown, as the viewer draws it, in place of its lines, and an expanded
            // macro is what it expands to.
            area = area.embedder(this.expander.embedder(
                Rc::clone(&this.document),
                syntax.clone(),
                mode,
                font_size,
            ));
        }
        let has_lsp = ProviderHandle::<Workspace>::of(ctx)
            .read()
            .lsp()
            .supports(&this.document.path);
        if this.document.syntax.is_none() && has_lsp {
            // Attach the completion caret even for languages without a local syntax highlighter yet.
            let menu = Rc::clone(this.completer.menu());
            let param_hint = Rc::clone(&this.param_hint);
            area = area.caret(move |context| {
                CompletionCaret::new(
                    context,
                    Rc::clone(&menu),
                    Rc::clone(&param_hint),
                    theme.code,
                    mode,
                )
            });
        }
        if has_lsp {
            let toasts = ProviderHandle::<Workspace>::of(ctx);
            this.expander.attach(
                Rc::clone(&this.document),
                store_lsp(ctx),
                Rc::new(move |message| toasts.update(|space| space.notify(Level::Info, message))),
            );
            let places = ProviderHandle::<Workspace>::of(ctx);
            let (pointer, frame) = (Rc::clone(&this.pointer), Rc::clone(&this.frame));
            this.expander.link(Links {
                go: Rc::new(move |place| {
                    let notify = notifier(&places);
                    places.update(|space| {
                        let _ = space.go_to_place(&place, notify);
                    });
                }),
                card: Rc::clone(&this.hover),
                place: Rc::new(move |spot| PointerTrack::beside(pointer.get(), frame.get(), spot)),
            });
            // A force click or a command click on a name goes to where it is defined. The server is asked, and the answer is gone to when it
            // comes, which is not inside this: the workspace is only changed from an update of it.
            let store = ProviderHandle::<Workspace>::of(ctx);
            let path = this.document.path.clone();
            let hover_store = store;
            let force_store = store;
            let go = move |offset: usize| {
                let lsp = store.read().lsp();
                let store = store;
                find_definition(&lsp, &path, offset, move |place| {
                    let notify = notifier(&store);
                    store.update(|space| {
                        let _ = space.go_to_place(&place, notify);
                    });
                });
            };
            // The force click of a trackpad, and Command-click (Control-click off a Mac), do the same: on a name that is defined where it
            // is, they say who uses it, as a click on its count does; on any other name they go to where that is defined.
            let open_link = go.clone();
            let (force_path, force_usages, force_controller) = (
                this.document.path.clone(),
                Rc::clone(&this.usages),
                this.document.controller.clone(),
            );
            let usages_or_definition: Rc<dyn Fn(usize, FieldSpot)> =
                Rc::new(move |offset, spot| {
                    let lsp = force_store.read().lsp();
                    let store = force_store;
                    go_to_definition_or_usages(
                        &lsp,
                        &force_usages,
                        force_controller.snapshot(),
                        &force_path,
                        offset,
                        spot,
                        move |place| {
                            let notify = notifier(&store);
                            store.update(|space| {
                                let _ = space.go_to_place(&place, notify);
                            });
                        },
                    );
                });
            let menu_go = Rc::clone(&usages_or_definition);
            let on_command = Rc::clone(&usages_or_definition);
            area = area.on_command_click_at(move |offset, spot| on_command(offset, spot));
            area = area.on_force_click_at(move |offset, spot| usages_or_definition(offset, spot));
            // Only a name is something to jump from: a word of a comment, a string or a raw string is not, and neither
            // is a keyword or a number. The syntax says which, from the parse the highlighting already keeps.
            if let Some(syntax) = &this.document.syntax {
                // The words of a keyword are those of Rust, and are for a file of Rust only: another language has other keywords, and
                // some of them are written as these are.
                let rust = this.document.language == Language::Rust;
                if rust {
                    // What the standard library says of them is read from the sources of the toolchain, off this thread, once.
                    refractor_workspace::keyword_docs::load_in_background(
                        hover_store.read().root.clone(),
                    );
                    // And which items of it are unstable, so that the menu of completions does not offer what cannot be used.
                    refractor_text::completion::unstable::load_in_background(
                        hover_store.read().root.clone(),
                    );
                }
                let (syntax, controller, snapshots) = (
                    syntax.clone(),
                    this.document.controller.clone(),
                    Rc::clone(&this.snapshots),
                );
                let named = syntax.clone();
                let menu_syntax = syntax.clone();
                let (named_controller, named_snapshots) =
                    (controller.clone(), Rc::clone(&snapshots));
                // A click on a link of a rendered doc comment, ``[`Name`]``, goes to what the name is of, as a click on the name
                // written would. The link has the line and the byte of the line, and the text is read when it is clicked.
                let (link_controller, link_snapshots) = (controller.clone(), Rc::clone(&snapshots));
                syntax.set_doc_on_link(move |link| {
                    let text = link_snapshots.of(&link_controller);
                    open_link(
                        refractor_docs::doc_comments::line_bytes(&text, link.line).start
                            + link.column,
                    );
                });
                area =
                    area.link_range(move |byte| syntax.link_at(&snapshots.of(&controller), byte));
                // What is written of a name, which the server says, is shown in a card when the pointer rests on one. Only a name
                // that can be jumped from, or a keyword, has anything to say: not a comment, a string or a number.
                let (ask_store, cancel_store, hover_path) =
                    (hover_store, hover_store, this.document.path.clone());
                let (dismissed, shut) = (Rc::clone(&this.hover), Rc::clone(&this.usages));
                // What is shown of a place is what is wrong there, with what can be done about it, and the words of the name.
                let source = Rc::new(
                    hover::CardSource::new(
                        Rc::clone(&this.problem_lines),
                        Rc::new(move || ask_store.read().lsp()),
                        hover_path,
                        this.document.controller.clone(),
                    )
                    .keywords({
                        let (syntax, controller, snapshots) = (
                            named.clone(),
                            named_controller.clone(),
                            named_snapshots.clone(),
                        );
                        Rc::new(move |byte| {
                            if !rust {
                                return None;
                            }
                            let text = snapshots.of(&controller);
                            let word = text.slice(syntax.keyword_at(&text, byte)?);
                            refractor_docs::keywords::docs(&word)
                        })
                    })
                    .read_only(locked),
                );
                let menu_source = Rc::clone(&source);
                let asking = Rc::clone(&source);
                let follow = hover::follow_with(
                    Rc::clone(&this.hover),
                    move |spot, publish| asking.ask(spot, publish),
                    move || {
                        let _ = &cancel_store;
                        source.cancel();
                    },
                );
                // A problem is what is rested on where there is one, and not the name: the card is for the whole of what is under the line.
                let (problem_lines, line_controller, line_snapshots) = (
                    Rc::clone(&this.problem_lines),
                    this.document.controller.clone(),
                    Rc::clone(&this.snapshots),
                );
                // The card is let stay a moment when the pointer leaves the name, to be got to; a press, a key or a wheel in the text is
                // not on its way anywhere, and takes it at once.
                area = area.on_hover(
                    TextHover::new(HoverCell::DELAY, follow)
                        .range_at(move |byte| {
                            if let Some(found) = problem_lines.at(byte).first() {
                                // On the line the pointer is on: a problem that is on many lines has a card at each, and not one as tall
                                // as all of them.
                                let text = line_snapshots.of(&line_controller);
                                let line = text.line_range(text.byte_to_line(byte));
                                let range = found.range.start.max(line.start)
                                    ..found.range.end.min(line.end);
                                if range.start <= byte && byte < range.end {
                                    return Some(range);
                                }
                            }
                            let text = named_snapshots.of(&named_controller);
                            // A keyword has words too, which the server has from the standard library.
                            named.link_at(&text, byte).or_else(|| {
                                rust.then(|| named.keyword_at(&text, byte))
                                    .flatten()
                            })
                        })
                        .on_dismiss(move || {
                            dismissed.hide();
                            shut.close();
                        }),
                );
                // The right click adds to the clipboard verbs what is about the name it is on: the actions of a problem, the usages, going to where
                // the name is defined, and renaming it.
                let menu = Rc::new(EditorMenu {
                    theme,
                    syntax: menu_syntax,
                    controller: this.document.controller.clone(),
                    problems: Rc::clone(&this.problem_lines),
                    hover: Rc::clone(&this.hover),
                    source: menu_source,
                    usages: Rc::clone(&this.usages),
                    prompt: Rc::clone(&this.rename),
                    rust: this.document.language == Language::Rust,
                    read_only: locked,
                    expander: Rc::clone(&this.expander),
                    semantic: Rc::clone(&this.semantic),
                    go: menu_go,
                });

                area = area.context_menu_items(move |request| menu.extras(request));
            }
            // The count of who uses a name, after the line it is defined on, which the server finds and says when it is ready.
            let (root, lsp) = {
                let space = ProviderHandle::<Workspace>::of(ctx);
                let space = space.read();
                (space.root.clone(), space.lsp())
            };
            this.usages.attach(
                lsp,
                this.document.path.clone(),
                root,
                this.document.controller.clone(),
                LinkColors {
                    rest: theme.link,
                    hover: theme.link_hover,
                },
                mode,
                {
                    let buffers = ProviderHandle::<Workspace>::of(ctx);
                    Rc::new(move |path: &std::path::Path| buffers.read().buffer_of(path))
                },
            );
            if let Some(syntax) = &this.document.syntax {
                this.param_hint.attach(
                    store_lsp(ctx),
                    this.document.path.clone(),
                    this.document.controller.clone(),
                    syntax.clone(),
                );
            }
            // Rebuild once on busy<->idle transitions and target changes so usages, hints, and
            // semantic tokens re-fetch after the language server reloads for a new cargo target.
            let _lsp_watch = ctx.select::<Workspace, (bool, Option<String>)>(|space| {
                (space.lsp_idle(), space.lsp_target())
            });
            this.usages.watch_server();
            this.hints.attach(
                store_lsp(ctx),
                this.document.path.clone(),
                this.document.controller.clone(),
                HintColors {
                    text: theme.hint_text,
                    pill: theme.hint_background,
                },
            );
            this.hints.watch_server();
            this.semantic.attach(
                store_lsp(ctx),
                this.document.path.clone(),
                this.document.controller.clone(),
                mode,
            );
            this.semantic.watch_server();
            this.problem_lines.attach(
                store_lsp(ctx),
                this.document.path.clone(),
                this.document.controller.clone(),
                LineColors {
                    error: theme.error_line,
                    warning: theme.warning_line,
                    weak: theme.weak_line,
                },
            );
            // The lines under what is wrong are drawn under the text: a line moves over what is typed, until the server says it again.
            area = area.underlines(this.problem_lines.underlines());
            // The notes of the server are drawn in the lines: what the text is typed in moves them, and the server is asked again.
            // The notes of a problem that is looked at are in place of the counts of the lines they are on.
            let labels = Rc::clone(&this.usages);
            let notes = linked_error::Notes::of(&this.problem_lines, theme);
            area = area.line_labels(LineLabels::new(Usages::GAP, move |line| {
                notes
                    .of_line(line)
                    .or_else(|| labels.label_of(line))
            }));
        }
        if let Some(squares) = &this.squares {
            // The square of the colors of a line is in the margin (see `gutter_markers`); a press on one opens the picker under it.
            let frame = Rc::clone(&this.frame);
            squares.on_open(Rc::new(move |colors, spot| {
                let (origin, _) = frame.get();
                let square = aimer::modal::Bounds::new(origin.x + spot.x, origin.y + spot.y, spot.width, spot.height);
                color_picker_popup::open_for(theme, colors, square);
            }));
        }
        area = area.inlays(this.hints.inlays());
        if let Some(manifest_kind) =
            refractor_cargo::schema::ManifestKind::of_document(&this.document)
        {
            // A Cargo/Aimer/Rust config manifest has no server: the schema says what is wrong and what each key is, and the lines and the card are made of that.
            this.problem_lines.attach_manifest_kind(
                manifest_kind,
                this.document.path.clone(),
                this.document.controller.clone(),
                LineColors {
                    error: theme.error_line,
                    warning: theme.warning_line,
                    weak: theme.weak_line,
                },
            );
            area = area.underlines(this.problem_lines.underlines());
            if manifest_kind == refractor_cargo::schema::ManifestKind::Cargo {
                let snap = this.snapshots.of(&this.document.controller);
                let fg = theme.hint_text.with_alpha(0.65);
                let bg = theme.hint_background.with_alpha(0.14);
                let cached_inlays = {
                    let mut slot = this.cargo_inlays.borrow_mut();
                    let hit = slot
                        .as_ref()
                        .is_some_and(|(kept, kfg, kbg, _)| {
                            kept.ptr_eq(&snap) && *kfg == fg && *kbg == bg
                        });
                    if !hit {
                        let items: Vec<aimer::input::input::Inlay> = this
                            .problem_lines
                            .manifest()
                            .inlays(&snap)
                            .iter()
                            .map(|(at, label)| {
                                aimer::input::input::Inlay::new(*at, label.clone(), fg)
                                    .background(bg)
                                    .padded(true, false)
                            })
                            .collect();
                        let built = (!items.is_empty()).then(|| {
                            aimer::input::input::Inlays::new(items)
                                .of_text(snap.clone())
                                .family(fonts::ui_family())
                        });
                        *slot = Some((snap, fg, bg, built));
                    }
                    slot.as_ref()
                        .and_then(|(_, _, _, inlays)| inlays.clone())
                };
                if let Some(inlays) = cached_inlays {
                    area = area.inlays(Some(inlays));
                }
            }
            let (lines, controller, snapshots) = (
                Rc::clone(&this.problem_lines),
                this.document.controller.clone(),
                Rc::clone(&this.snapshots),
            );
            let ask = {
                let (lines, controller, snapshots) =
                    (Rc::clone(&lines), controller.clone(), Rc::clone(&snapshots));
                move |spot: HoverSpot, publish: Rc<dyn Fn(Option<hover::Card>)>| {
                    let at = spot.range.start;
                    let words = lines
                        .manifest()
                        .hover(&snapshots.of(&controller), at)
                        .map(|hover| hover.markdown)
                        .unwrap_or_default();
                    let problems: Vec<hover::Problem> = lines
                        .at(at)
                        .into_iter()
                        .map(|found| hover::Problem {
                            weight: found.weight,
                            message: found.message,
                            code: found.code,
                        })
                        .collect();
                    if words.is_empty() && problems.is_empty() {
                        publish(None);
                        return;
                    }
                    publish(Some(hover::Card {
                        spot,
                        markdown: words,
                        problems,
                        fixes: Vec::new(),
                    }));
                }
            };
            let follow = hover::follow_with(Rc::clone(&this.hover), ask, || {});
            let dismissed = Rc::clone(&this.hover);
            // A command click or a force click on a path, a member or a feature goes to where it is; the place is underlined as a link
            // while the key is held.
            let manifest_dir = this
                .document
                .path
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let jump_at = {
                let (lines, controller, snapshots) =
                    (Rc::clone(&lines), controller.clone(), Rc::clone(&snapshots));
                move |byte: usize| {
                    let scan = lines
                        .manifest()
                        .scan(&snapshots.of(&controller))?;
                    refractor_cargo::navigate::jump_at_for_kind(
                        manifest_kind,
                        &scan.entries,
                        byte,
                        &manifest_dir,
                    )
                }
            };
            let jump_at = Rc::new(jump_at);
            let (store, path) = (
                ProviderHandle::<Workspace>::of(ctx),
                this.document.path.clone(),
            );
            let go = {
                let jump_at = Rc::clone(&jump_at);
                Rc::new(move |byte: usize, _spot: FieldSpot| {
                    let Some(jump) = jump_at(byte) else {
                        return;
                    };
                    let notify = notifier(&store);
                    store.update(|space| {
                        let _ = match &jump.target {
                            refractor_cargo::navigate::Target::File(file) => {
                                space.open(file, notify)
                            }
                            refractor_cargo::navigate::Target::Here(at) => {
                                space.go_to_bytes(&path, *at..*at, notify)
                            }
                        };
                    });
                })
            };
            let on_command = Rc::clone(&go);
            area = area
                .link_range({
                    let jump_at = Rc::clone(&jump_at);
                    move |byte| jump_at(byte).map(|jump| jump.span)
                })
                .on_command_click_at(move |byte, spot| on_command(byte, spot))
                .on_force_click_at(move |byte, spot| go(byte, spot));
            area = area.on_hover(
                TextHover::new(HoverCell::DELAY, follow)
                    .range_at(move |byte| {
                        let text = snapshots.of(&controller);
                        if let Some(found) = lines.at(byte).first() {
                            // On the line the pointer is on: a problem on many lines has a card at each.
                            let line = text.line_range(text.byte_to_line(byte));
                            let range =
                                found.range.start.max(line.start)..found.range.end.min(line.end);
                            if range.start <= byte && byte < range.end {
                                return Some(range);
                            }
                        }
                        lines
                            .manifest()
                            .hover(&text, byte)
                            .map(|hover| hover.span)
                    })
                    .on_dismiss(move || dismissed.hide()),
            );
        }
        if this.document.syntax.is_none() {
            // A document that has no syntax has no menu, and its Escape is not the field's either. Tab and Shift+Tab over a selection
            // indent its lines as they do in code.
            let controller = this.document.controller.clone();
            let key_store = ProviderHandle::<Workspace>::of(ctx);
            area = area.on_key(move |key, modifiers| {
                if modifiers.command() && !modifiers.shift && !modifiers.alt {
                    match key {
                        NamedKey::ArrowLeft => {
                            key_store.update(|space| space.step_tab(-1));
                            return true;
                        }
                        NamedKey::ArrowRight => {
                            key_store.update(|space| space.step_tab(1));
                            return true;
                        }
                        _ => {}
                    }
                }
                if matches!(key, NamedKey::Escape) && !key_store.read().selected_entries.is_empty()
                {
                    key_store.update(|space| space.clear_selection());
                } else if key_store.read().selected_entries.len() > 1 {
                    key_store.update(|space| space.clear_selection());
                }
                match key {
                    NamedKey::Escape => {
                        if key_store.read().find_state().is_open() {
                            key_store.read().close_find();
                        }
                        true
                    }
                    NamedKey::Tab
                        if !locked && !(modifiers.alt || modifiers.ctrl || modifiers.meta) =>
                    {
                        AutoIndent::apply_shift(&controller, tab_spaces, modifiers.shift)
                    }
                    _ => false,
                }
            });
            if this.document.markdown().is_none() {
                let find_hl = Rc::clone(&find);
                area = area.highlighter(
                    TextHighlighter::windowed(move |text, range, context| {
                        if find_hl.is_open() {
                            find_hl.highlight(
                                doc_id,
                                Vec::new(),
                                range,
                                match_outline,
                                current_bg,
                                current_border,
                            )
                        } else if let Some(query) = context
                            .selection()
                            .and_then(|sel| occurrence_query(text, sel))
                        {
                            highlight_occurrences(
                                Vec::new(),
                                text,
                                &query,
                                range,
                                occ_fill,
                                occ_border,
                            )
                        } else {
                            Vec::new()
                        }
                    })
                    .track_selection(),
                );
            }
        }
        if let Some(markdown) = this.document.markdown() {
            // Rendered wherever the caret is not; the tables and code blocks it is not in are the
            // viewer's widgets.
            area = area
                .highlighter(markdown.highlighter())
                .embedder(markdown.embedder());
        }

        let docs_completer = Rc::clone(&this.completer);
        let stack = || {
            Stack::new()
                .add_child(area)
                .add_child(HoverCard::new(Rc::clone(&this.hover), mode))
                .add_child(UsagesCard::new(Rc::clone(&this.usages)))
                .add_child(RenameCard::new(
                    Rc::clone(&this.rename),
                    this.document.path.clone(),
                    this.document.focus.clone(),
                ))
                .add_child(
                    PointerTrack::new(Rc::clone(&this.pointer))
                        .frame(Rc::clone(&this.frame))
                        .on_modifiers(Rc::new(move |mods| {
                            docs_completer.set_show_docs(mods.alt);
                        })),
                )
                .boxed()
        };

        // Cmd+/ (Ctrl+/ elsewhere) comments the lines that are selected, or takes the comment away, where the language has one. A
        // rendered doc comment is not edited, as it is not by any other key.
        // CmdOrCtrl+Alt+Q toggles rendered view for the doc comment block at the caret, and CmdOrCtrl+Alt+Shift+Q toggles all
        // doc comments in the document.
        let language = this.document.language;
        let comments = BlockComment::has_comment(language);
        let syntax = this.document.syntax.clone();
        if comments || syntax.is_some() {
            let mut shortcuts = Shortcuts::new();
            if comments {
                let (controller, guarded, syntax) = (
                    this.document.controller.clone(),
                    Rc::clone(&this.guarded),
                    syntax.clone(),
                );
                shortcuts = shortcuts.bind_str(LineComment::SHORTCUT, move || {
                    if !guarded.get() {
                        BlockComment::apply_in(&controller, language, syntax.as_ref());
                    }
                });
            }
            if let Some(syntax) = syntax {
                if this.document.language == Language::Rust {
                    // Expands the macro at the caret, or shows it as written again.
                    let (expander, controller) =
                        (Rc::clone(&this.expander), this.document.controller.clone());
                    shortcuts = shortcuts.bind_str(MacroExpander::SHORTCUT, move || {
                        expander.toggle_at(controller.value().selection().range().end);
                    });
                }
                let (controller, snapshots, updater, single_syntax) = (
                    this.document.controller.clone(),
                    Rc::clone(&this.snapshots),
                    Rc::clone(&this.updater),
                    syntax.clone(),
                );
                shortcuts = shortcuts.bind_str(
                    refractor_docs::doc_comments::DocRenderer::TOGGLE_SHORTCUT,
                    move || {
                        let text = snapshots.of(&controller);
                        let caret_byte = controller.value().selection().range().end;
                        let line = text.byte_to_line(caret_byte.min(text.len()));
                        if single_syntax.toggle_doc_block_at(&text, line) {
                            if let Some(updater) = updater.borrow().as_ref() {
                                updater.try_set_state(|state| state.toggles += 1);
                            }
                        }
                    },
                );
                let updater = Rc::clone(&this.updater);
                shortcuts = shortcuts.bind_str(
                    refractor_docs::doc_comments::DocRenderer::TOGGLE_ALL_SHORTCUT,
                    move || {
                        if syntax.toggle_all_doc_blocks() {
                            if let Some(updater) = updater.borrow().as_ref() {
                                updater.try_set_state(|state| state.toggles += 1);
                            }
                        }
                    },
                );
            }
            shortcuts.box_child(stack())
        } else {
            stack()
        }
    }
}

/// The language server of the workspace.
fn store_lsp(ctx: &BuildContext) -> refractor_lsp::Lsp {
    ProviderHandle::<Workspace>::of(ctx)
        .read()
        .lsp()
}

/// Whether the editor takes `key` before the text does: an open menu takes the arrows, Return, Tab and Escape, and
/// Escape is taken when there is none. Left to the text field, Escape makes it give up the focus, and the caret goes with
/// it: a press meant for a menu that is not there, because the server has not answered yet, is not to cost the caret.
fn takes_key(completer: &Completer, key: &NamedKey) -> bool {
    completer.handle_key(key) || matches!(key, NamedKey::Escape)
}

/// The snapshot of a document's text, made again only when the text or the caret changed. For a short
/// text `controller.snapshot()` builds a new one on every call, which costs the whole text, and the
/// margin asks for one on every visible line of every frame: with this it costs the lines on screen.
#[derive(Default)]
struct SnapshotCache {
    cached: RefCell<Option<(u64, TextSnapshot)>>,
}

impl SnapshotCache {
    /// The snapshot of the text `controller` holds now.
    fn of(&self, controller: &TextEditingController) -> TextSnapshot {
        // A revision is counted for each change of the value, the caret's too, so it never stands for
        // another text than the one it was made for.
        let revision = controller.revision();
        if let Some((cached, snapshot)) = &*self.cached.borrow() {
            if *cached == revision {
                return snapshot.clone();
            }
        }
        let snapshot = controller.snapshot();
        *self.cached.borrow_mut() = Some((revision, snapshot.clone()));
        snapshot
    }
}

/// Whether an edit made now would change a rendered doc comment or an expanded macro, which cannot be edited while it
/// is shown so: the caret or the selection is on one, or next to it where a line break would be deleted.
fn guard_of(document: &Document, syntax: &SyntaxHighlighter, snapshots: &SnapshotCache) -> bool {
    if document.is_read_only() {
        return true;
    }
    let text = snapshots.of(&document.controller);
    let selection = document.controller.value().selection().range();
    syntax.protects(&text, selection.clone())
        || document
            .expansions
            .protects(&text, syntax, selection)
}

/// The buttons before the line numbers: a book/pen on the first line of each doc comment to toggle
/// rendering, a tickbox on `#[cfg(feature = "...")]` lines in Rust files to check the code with that feature, a play
/// button on the name of a test or of a module of tests, and a
/// CPU icon on other `#[cfg(...)]` lines to switch the active rustup target. After the numbers are the squares of the colors.
fn gutter_markers(
    this: &StateView<EditorPaneState>,
    theme: CodeTheme,
    store: ProviderHandle<Workspace>,
    settings: ProviderHandle<Settings>,
) -> Option<GutterMarkers> {
    let syntax = this.document.syntax.clone()?;
    let is_rust = this.document.language == Language::Rust;
    let document = Rc::clone(&this.document);
    let updater = Rc::clone(&this.updater);
    let snapshots = Rc::clone(&this.snapshots);
    let cache = Rc::clone(&this.gutter);
    let pointer = Rc::clone(&this.pointer);
    let book_scene = tinted(Icons::EYE, theme.marker).scene().clone();
    let pen_scene = tinted(Icons::PEN_LINE, theme.marker)
        .scene()
        .clone();
    let cpu_scene = is_rust.then(|| tinted(Icons::CPU, theme.marker).scene().clone());
    // A `return` or a `?` that leaves before the end: a press points it out on its line, as a jump points out where it
    // landed. It is quiet, as what only says something is.
    let exit_scene = is_rust.then(|| {
        tinted(Icons::CORNER_LEFT_UP, theme.muted)
            .scene()
            .clone()
    });
    let test_scene = is_rust.then(|| {
        tinted(Icons::PLAY, theme.marker)
            .scene()
            .clone()
    });
    let macros = is_rust.then(|| {
        MacroMarkers::new(
            Rc::clone(&this.document),
            syntax.clone(),
            Rc::clone(&this.expander),
            Rc::clone(&this.semantic),
            theme,
        )
    });
    let features = is_rust.then(|| {
        FeatureMarkers::new(
            theme,
            store,
            this.document.path.clone(),
            Rc::clone(&this.updater),
            |state: &mut EditorPaneState| state.toggles += 1,
        )
    });
    let problems = Rc::clone(&this.problem_lines);
    let joined = Rc::clone(&this.problem_lines);
    let markers = GutterMarkers::new(MARKER_SIZE, move |line| {
        // A mark of the problem that is looked at takes the place of the button of its line.
        if let Some(mark) = linked_error::mark(&problems, line, theme) {
            return Some(mark);
        }
        let text = snapshots.of(&document.controller);
        // The first line of an expanded macro has the way back to it as written.
        if let Some(button) = macros
            .as_ref()
            .and_then(|macros| macros.expanded(&text, line))
        {
            return Some(button);
        }
        let mark = cache.mark_of(&text, line, || {
            LineMark::find(&syntax, is_rust, &text, line)
        })?;
        // The button that opens the menu of targets.
        let target_marker = || {
            let pointer = Rc::clone(&pointer);
            Some(GutterMarker::new(cpu_scene.clone()?, move || {
                show_target_menu(theme, pointer.get(), store);
            }))
        };
        match mark {
            LineMark::DocComment => {
                let scene = if syntax.is_doc_block_rendered(line) {
                    book_scene.clone()
                } else {
                    pen_scene.clone()
                };
                let (syntax, updater) = (syntax.clone(), Rc::clone(&updater));
                Some(GutterMarker::new(scene, move || {
                    syntax.toggle_doc_block(line);
                    if let Some(updater) = updater.borrow().as_ref() {
                        updater.try_set_state(|state| state.toggles += 1);
                    }
                }))
            }
            LineMark::Attribute { start, end } => macros.as_ref()?.unexpanded(&text, start..end),
            LineMark::EarlyReturn => {
                let (syntax, document, snapshots) =
                    (syntax.clone(), Rc::clone(&document), Rc::clone(&snapshots));
                Some(GutterMarker::new(exit_scene.clone()?, move || {
                    let text = snapshots.of(&document.controller);
                    if let Some(range) = syntax.early_return_at(&text, line) {
                        document.controller.pulse(range);
                        aimer::events::window::request_animation_frame();
                    }
                }))
            }
            LineMark::FeatureCfg { names, target } => features
                .as_ref()?
                .mark(&names, Rc::clone(&pointer))
                // A line of a target whose features the package does not have keeps the button of the target.
                .or_else(|| target.then(target_marker).flatten()),
            LineMark::TargetCfg => target_marker(),
            LineMark::Test { module, name } => {
                let (document, pointer) = (Rc::clone(&document), Rc::clone(&pointer));
                Some(GutterMarker::new(test_scene.clone()?, move || {
                    let (path, name) = (document.path.clone(), Rc::clone(&name));
                    let run = Rc::new(move |runner| {
                        let spot = TestSpot {
                            line,
                            module,
                            name: name.to_string(),
                        };
                        run_test(&store, runner, &path, spot);
                    });
                    // The runner of the settings is read at the press, so a change of it needs nothing drawn again.
                    let default = settings.read().test_runner();
                    test_menu::press(theme, pointer.get(), default, run);
                }))
            }
        }
    });
    let markers = markers.rules(move |line| linked_error::rule(&joined, line, theme));
    // The other side of the numbers has the colors of the lines, so that a line has room for both its button and its square.
    let Some(squares) = this.squares.clone() else {
        return Some(markers);
    };
    let (document, snapshots) = (Rc::clone(&this.document), Rc::clone(&this.snapshots));
    Some(markers.swatches(move |line| squares.square_of(&snapshots.of(&document.controller), line)))
}

/// The bars beside the lines: the one beside a rendered doc comment, down its whole height, at the comment's indent, and the
/// guides down the indents of code, in which the block that holds the caret is bright.
fn line_bars(
    this: &StateView<EditorPaneState>,
    mode: ThemeMode,
    font_size: u32,
    unit: Rc<IndentUnit>,
) -> Option<LineBars> {
    let syntax = this.document.syntax.clone()?;
    let document = Rc::clone(&this.document);
    let snapshots = Rc::clone(&this.snapshots);
    let doc_color = refractor_docs::markdown::doc_color(mode).with_alpha(0.7);
    let macro_color = CodeTheme::for_mode(mode).marker.with_alpha(0.7);
    // Prose has no indents to guide.
    let guided = this.document.language != Language::Markdown;
    let palette = SyntaxPalette::for_mode(mode);
    // The block the caret is in, found again only when the text or the caret is not what it was found for.
    let held: RefCell<Option<(u64, Option<Block>)>> = RefCell::new(None);
    let guides = {
        let (syntax, document, snapshots) =
            (syntax.clone(), Rc::clone(&document), Rc::clone(&snapshots));
        // The text and the caret are all that the guides follow, so they are kept while the text is scrolled.
        move |line: usize, context: &HighlightContext, bars: &mut Vec<LineBar>| {
            if !guided {
                return;
            }
            let text = snapshots.of(&document.controller);
            let style = GuideStyle {
                palette,
                unit: unit.of(&text),
                code_size: font_size as f32,
            };
            // A field that has no focus has no caret, and so no block that holds it.
            let block = context.selection().and_then(|_| {
                let revision = document.controller.revision();
                let mut held = held.borrow_mut();
                if held
                    .as_ref()
                    .is_none_or(|(known, _)| *known != revision)
                {
                    let caret = document
                        .controller
                        .value()
                        .selection()
                        .range()
                        .end;
                    let pair = syntax
                        .pair_beside(&text, caret)
                        .or_else(|| syntax.pair_around(&text, caret));
                    let block = pair.and_then(|pair| {
                        IndentGuides::block(&text, &pair.open, &pair.close, style.unit)
                    });
                    *held = Some((revision, block));
                }
                held.as_ref()
                    .and_then(|(_, block)| block.clone())
            });
            IndentGuides::bars(&text, line, block.as_ref(), &style, bars);
        }
    };
    // These follow which macros are expanded and which comments are rendered, which change with the text as it is.
    let bars = LineBars::many(BAR_WIDTH, move |line, _context, bars| {
        let text = snapshots.of(&document.controller);
        // Beside the line numbers, whatever the indent of the macro is.
        if document
            .expansions
            .starting_on(&text, &syntax, line)
            .is_some()
        {
            bars.push(LineBar::new(macro_color, 0));
        }
        if let Some(indent) = syntax.doc_bar(&text, line) {
            bars.push(LineBar::new(
                doc_color,
                refractor_docs::doc_comments::indent_px(indent, font_size as f32).round() as u32,
            ));
        }
    });
    Some(bars.steady(guides))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_is_never_the_fields_so_that_the_editor_does_not_lose_its_caret() {
        let controller = TextEditingController::with_text("");
        let completer = Completer::new(Language::Rust, controller.clone(), None);
        let listener = {
            let completer = Rc::clone(&completer);
            controller
                .clone()
                .listen(move |_| completer.refresh())
        };
        // Without a menu, Escape is taken all the same: left to the field it would give up the focus, and the caret with it.
        assert!(takes_key(&completer, &NamedKey::Escape), "no menu");
        // With one, it closes it, and that is the whole of what it does.
        controller.replace_range(0..0, "pu");
        assert!(completer.menu().is_open());
        assert!(takes_key(&completer, &NamedKey::Escape));
        assert!(!completer.menu().is_open());
        assert!(takes_key(&completer, &NamedKey::Escape), "and again");
        // Other keys are the field's when there is no menu.
        assert!(!takes_key(&completer, &NamedKey::ArrowLeft));
        assert!(!takes_key(&completer, &NamedKey::Backspace));
        drop(listener);
    }

    #[test]
    fn the_snapshot_is_made_once_for_a_text_and_again_for_an_edit() {
        let controller = TextEditingController::with_text("/// doc\nfn x() {}\n");
        let cache = SnapshotCache::default();
        let first = cache.of(&controller);
        assert!(
            first.ptr_eq(&cache.of(&controller)),
            "the same text is the same snapshot: this is what the margin asks for on each line"
        );
        controller.select(3, 3);
        assert_eq!(
            cache.of(&controller).slice(0..7),
            "/// doc",
            "a move of the caret leaves the text as it was"
        );
        controller.set_text("/// docs\nfn x() {}\n");
        let edited = cache.of(&controller);
        assert!(!first.ptr_eq(&edited), "an edit makes a new one");
        assert_eq!(edited.slice(0..8), "/// docs");
        assert!(edited.ptr_eq(&cache.of(&controller)));
    }
}
