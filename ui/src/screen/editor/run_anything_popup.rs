//! The floating Run Anything dialog (`DoubleCtrl`): command input with real dynamic completions,
//! command category icons, workspace-scoped recent history, fixed anchor + drag matching
//! `SearchPopup`, and full keyboard navigation (`Up`/`Down`/`PageUp`/`PageDown`/`Tab`/`Return`).
//!
//! What is typed is a command, unless it starts with `:`: then it is looked for among the actions of the editor
//! (`:Close Workspace`), and `Return` does the one that is chosen. `Cmd+Shift+:` opens it with the `:` typed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use aimer::decoration::Decoration;
use aimer::events::element::NamedKey;
use aimer::input::button::Button;
use aimer::input::gesture::DragUpdateData;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::input::TextField;
use aimer::input::{ControllerListener, TextEditingController};
use aimer::style::{BorderRadius, FontWeight, LayoutSpacing, TextOverflow, Theme};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Color, Column, Container, Dimension, Expanded, Icons,
    ProviderHandle, RichText, Row, ScrollController, Scrollable, SizedBox, SpanStyle, Stack, State,
    StateUpdater, StateView, StatefulWidget, Text, TextSpan, Vec2d, Venus, Widget, ZeroSizedBox,
};
use aimer::{FocusNode, NumberExt};

use super::run_action;
use crate::components::icon::icon;
use crate::components::mode_icon::ModeIcon;
use crate::components::pad::pad;
use crate::components::popup::Popup;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_base::settings::Settings;
use refractor_search::Match;
use refractor_workspace::actions::{Action, ActionId};
use refractor_workspace::run_anything::{self, CommandEntry, CommandIcon, CommandKind, Hints};
use refractor_workspace::shell_complete::{self, Candidate, Word};
use refractor_workspace::workspace::Workspace;

/// Floating Run Anything card anchored and draggable like `SearchPopup`.
#[derive(Clone, StatefulWidget)]
pub struct RunAnythingPopup {
    root: PathBuf,
    workspace_name: String,
    recent: Vec<String>,
    on_close: Rc<dyn Fn()>,
    /// What is typed when it opens: `:` for it to list the actions.
    initial: String,
}

impl RunAnythingPopup {
    const WIDTH: f32 = 560.0;
    const DRAG_X: f32 = 640.0;
    const DRAG_Y: f32 = 360.0;
    const HEADER_HEIGHT: u32 = 30;
    const FIELD_HEIGHT: u32 = 36;
    const FIELD_TEXT_TOP: u32 = (Self::FIELD_HEIGHT - 18) / 2;
    const ROW_HEIGHT: u32 = 24;
    const MAX_VISIBLE_ROWS: usize = 8;
    /// The most letters of what a row says of its command: the rest is cut, so that the command keeps its room.
    const MAX_DETAIL_CHARS: usize = 32;
    const LIST_PAD: u32 = 4;
    const FOOTER_HEIGHT: u32 = 24;

    pub fn new(
        root: PathBuf,
        workspace_name: String,
        recent: Vec<String>,
        on_close: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            root,
            workspace_name,
            recent,
            on_close,
            initial: String::new(),
        }
    }

    /// Opens with `text` typed, the caret after it.
    pub fn query(mut self, text: &str) -> Self {
        self.initial = text.to_owned();
        self
    }

    const fn list_height() -> f32 {
        (Self::MAX_VISIBLE_ROWS as u32 * Self::ROW_HEIGHT + 2 * Self::LIST_PAD) as f32
    }

    const fn anchor_height() -> f32 {
        Self::HEADER_HEIGHT as f32
            + Self::FIELD_HEIGHT as f32
            + Self::list_height()
            + Self::FOOTER_HEIGHT as f32
            + 3.0
            + 2.0
    }
}

/// Runs a line chosen in Run Anything in a new terminal, as it is written, and remembers it among the recent commands. A `git` line is no
/// different from another: it is the `git` program that answers it.
fn run_in_terminal(store: &ProviderHandle<Workspace>, line: &str) {
    store.update(|space| space.run_command_in_terminal(line));
}

fn dragged(offset: (f32, f32), delta: (f32, f32)) -> (f32, f32) {
    (
        (offset.0 + delta.0).clamp(-RunAnythingPopup::DRAG_X, RunAnythingPopup::DRAG_X),
        (offset.1 + delta.1).clamp(-RunAnythingPopup::DRAG_Y, RunAnythingPopup::DRAG_Y),
    )
}

struct RunAnythingPopupState {
    root: PathBuf,
    workspace_name: String,
    recent: Vec<String>,
    on_close: Rc<dyn Fn()>,
    initial: String,
    controller: TextEditingController,
    focus: FocusNode,
    scroll: ScrollController,
    offset: (f32, f32),
    updater: Option<StateUpdater<Self>>,
    executables: Vec<String>,
    /// What the `--help` of a tool said, for each command (`cargo build`): for where the shell has nothing to say.
    help: HashMap<String, Vec<(String, String)>>,
    /// The commands whose help was asked for.
    probed: HashSet<String>,
    /// What the shell offered, for each text up to the caret that it was asked about.
    shell_cache: HashMap<String, Vec<Candidate>>,
    /// Whether the shell is being asked. One question at a time: when it has answered, the line is looked at again, so that a
    /// question that the typing has passed by is not asked.
    shell_busy: bool,
    /// The text and the caret that the entries were made for: to tell a caret that moved from one that did not.
    shown_for: (String, usize),
    /// Tells when the caret moves with no change of the text, which a shell completes at too.
    caret_listener: Option<ControllerListener>,
    query: String,
    entries: Vec<CommandEntry>,
    /// The actions that fit what is typed after the `:`; empty while what is typed is a command.
    actions: Vec<(Action, Match)>,
    /// Highlighted row (`Some(0)` when input is empty and recent history exists so
    /// `DoubleCtrl -> Enter` re-runs the latest command; cleared to `None` while typing so `Enter`
    /// runs the typed command verbatim unless the user selects a completion with `Up`/`Down`).
    selected: Option<usize>,
}

/// What Tab does with no row chosen.
enum Common {
    /// The rows share more of the word than is typed: this is the text with it put in, and where the caret goes.
    Extend(String, usize),
    /// One row completes the word: it is put in whole.
    Only(usize),
    /// Nothing is shared: the first row is put in.
    Nothing,
}

impl RunAnythingPopupState {
    /// The most texts that the answers of the shell are kept for: the ones that were typed over are asked again when they come back.
    const SHELL_CACHE_MAX: usize = 64;

    /// Where the caret is in what is typed, at the edge of a letter.
    fn caret(&self) -> usize {
        let mut at = self
            .controller
            .value()
            .selection()
            .focus()
            .min(self.query.len());
        while !self.query.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn recompute_entries(&mut self) {
        if let Some(typed) = Action::query(&self.query) {
            self.actions = Action::list(typed);
            self.entries.clear();
            self.selected = (!self.actions.is_empty()).then_some(0);
            return;
        }
        
        
        self.actions.clear();
        let caret = self.caret();
        let hints = Hints {
            recent: &self.recent,
            executables: &self.executables,
            help: &self.help,
            shell: self
                .shell_cache
                .get(&self.query[..caret])
                .map(Vec::as_slice),
        };
        self.entries = run_anything::complete_at(&self.query, caret, &hints, &self.root);
        self.shown_for = (self.query.clone(), caret);
        self.selected = if self.query.trim().is_empty() && !self.entries.is_empty() {
            Some(0)
        } else {
            None
        };
    }

    /// Makes the entries again for an answer that came while the user was choosing: the row that was chosen stays chosen if it is
    /// still there.
    fn recompute_keeping_choice(&mut self) {
        let chosen = self
            .selected
            .and_then(|at| self.entries.get(at))
            .map(|entry| entry.command.clone());
        self.recompute_entries();
        if let Some(command) = chosen
            && let Some(at) = self
                .entries
                .iter()
                .position(|entry| entry.command == command)
        {
            self.selected = Some(at);
        }
    }

    fn refresh_entries(&mut self, query: String) {
        self.query = query;
        self.recompute_entries();
        self.request_completions();
        self.scroll.jump_to(Vec2d { x: 0.0, y: 0.0 });
    }

    /// The caret moved with no change of the text: the word it is in is another, and so is what completes it.
    fn caret_moved(&mut self) {
        if self.shown_for.1 == self.caret() && self.shown_for.0 == self.query {
            return;
        }
        self.recompute_entries();
        self.request_completions();
        self.scroll.jump_to(Vec2d { x: 0.0, y: 0.0 });
    }

    /// Types `text` in the field, the caret after it, and lists what fits it.
    fn type_text(&mut self, text: &str) {
        self.type_text_at(text, text.len());
    }

    /// Types `text` in the field, the caret at `caret`, and lists what fits the word it is in.
    fn type_text_at(&mut self, text: &str, caret: usize) {
        self.controller.set_text(text);
        self.controller.select_bytes(caret, caret);
        self.refresh_entries(text.to_owned());
    }

    /// Asks for what is not known yet of the word at the caret: the shell is asked what completes the line up to it, and where
    /// there is no shell, or it had nothing to say, the help of the tool is read.
    fn request_completions(&mut self) {
        // What follows a `:` is the title of an action, not a command line.
        if Action::query(&self.query).is_some() {
            return;
        }
        let line = self.query[..self.caret()].to_owned();
        let word = Word::at_end_of(&line);
        // The program is completed from `$PATH`: the shell would list everything it can run.
        if word.index() == 0 {
            return;
        }
        if !shell_complete::shell_available() {
            self.probe_help(&word);
            return;
        }
        match self.shell_cache.get(&line) {
            Some(found) if found.is_empty() => self.probe_help(&word),
            Some(_) => {}
            None => self.ask_shell(line),
        }
    }

    fn ask_shell(&mut self, line: String) {
        if self.shell_busy {
            return;
        }
        let (Some(updater), Some(venus)) = (self.updater.clone(), Venus::current()) else {
            return;
        };
        self.shell_busy = true;
        let root = self.root.clone();
        let blocking = venus.clone();
        venus.spawn(async move {
            let asked = line.clone();
            // A program that is run: off the thread that draws.
            let found = blocking
                .spawn_blocking(move || shell_complete::fish_complete(&asked, &root))
                .await;
            let _ = updater
                .try_set_state(move |state| state.shell_answered(line, found.unwrap_or_default()));
            aimer::events::window::request_animation_frame();
        });
    }

    fn shell_answered(&mut self, line: String, found: Vec<Candidate>) {
        self.shell_busy = false;
        if self.shell_cache.len() >= Self::SHELL_CACHE_MAX {
            self.shell_cache.clear();
        }
        self.shell_cache.insert(line, found);
        self.recompute_keeping_choice();
        // The typing may have gone on while it was asked, and it may have had nothing to say.
        self.request_completions();
    }

    /// Reads the help of the command that the words before `word` make, once.
    fn probe_help(&mut self, word: &Word) {
        let path = shell_complete::help_path(&word.before);
        if path.is_empty() {
            return;
        }
        let key = path.join(" ");
        if !self.probed.insert(key.clone()) {
            return;
        }
        let (Some(updater), Some(venus)) = (self.updater.clone(), Venus::current()) else {
            return;
        };
        let root = self.root.clone();
        let blocking = venus.clone();
        venus.spawn(async move {
            let found = blocking
                .spawn_blocking(move || shell_complete::probe_help(&path, &root))
                .await;
            let _ = updater.try_set_state(move |state| {
                state.help.insert(key, found);
                state.recompute_keeping_choice();
            });
            aimer::events::window::request_animation_frame();
        });
    }

    fn step_selection(&mut self, delta: isize) {
        let len = self.entries.len() + self.actions.len();
        if len == 0 {
            self.selected = None;
            return;
        }
        let next = match self.selected {
            Some(cur) => ((cur as isize + delta).rem_euclid(len as isize)) as usize,
            None if delta >= 0 => 0,
            None => len - 1,
        };
        self.selected = Some(next);
        self.reveal(next);
    }

    /// Completes what is typed the way a shell does on Tab: the row that is chosen is put in, the word at the caret replaced and what
    /// is around it left. With no row chosen, when the rows share more of the word than is typed, that is put in, and no more; and
    /// when it is the only one, it is put in whole.
    fn complete_selected(&mut self) {
        if Action::query(&self.query).is_some() {
            if let Some((action, _)) = self.actions.get(self.selected.unwrap_or(0)) {
                let completed = format!("{}{}", Action::PREFIX, action.title);
                self.type_text(&completed);
            }
            return;
        }
        let idx = match self.selected {
            Some(idx) => idx,
            None => match self.common_completion() {
                Common::Extend(text, caret) => {
                    self.type_text_at(&text, caret);
                    return;
                }
                Common::Only(idx) => idx,
                Common::Nothing => 0,
            },
        };
        let Some(entry) = self.entries.get(idx) else {
            return;
        };
        let (mut text, mut caret) = (entry.command.clone(), entry.caret);
        // A word that is whole is followed by a space, unless one is there already.
        if entry.space && !text[caret..].starts_with(char::is_whitespace) {
            text.insert(caret, ' ');
            caret += 1;
        }
        self.type_text_at(&text, caret);
    }

    /// What Tab does for a word that the rows complete, when none is chosen: see [`Self::complete_selected`].
    fn common_completion(&self) -> Common {
        let words: Vec<(usize, &CommandEntry)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.kind != CommandKind::Recent)
            .collect();
        match words.as_slice() {
            [] => return Common::Nothing,
            [(idx, _)] => return Common::Only(*idx),
            _ => {}
        }
        let caret = self.caret();
        let start = words[0].1.start;
        if start > caret
            || words
                .iter()
                .any(|(_, entry)| entry.start != start)
        {
            return Common::Nothing;
        }
        let typed = &self.query[start..caret];
        let shared = shell_complete::common_extension(
            typed,
            words
                .iter()
                .map(|(_, entry)| &entry.command[entry.start..entry.caret]),
        );
        match shared {
            Some(shared) if shared.len() > typed.len() => {
                let text = format!("{}{}{}", &self.query[..start], shared, &self.query[caret..]);
                Common::Extend(text, start + shared.len())
            }
            _ => Common::Nothing,
        }
    }

    /// The action that `Return` does: the one that is chosen, when what is typed asks for the actions.
    fn chosen_action(&self) -> Option<ActionId> {
        Action::query(&self.query)?;
        let (action, _) = self.actions.get(self.selected?)?;
        Some(action.id)
    }

    fn chosen_command(&self) -> Option<String> {
        // What starts with the prefix is never run: it is looked for among the actions.
        if Action::query(&self.query).is_some() {
            return None;
        }
        if let Some(idx) = self.selected
            && let Some(entry) = self.entries.get(idx)
        {
            return Some(entry.command.clone());
        }
        let trimmed = self.query.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
        self.entries.first().map(|e| e.command.clone())
    }

    fn reveal(&self, index: usize) {
        let row = RunAnythingPopup::ROW_HEIGHT as f32;
        let pad = RunAnythingPopup::LIST_PAD as f32;
        let viewport = RunAnythingPopup::list_height();
        let top = index as f32 * row;
        let bottom = pad + top + row + pad;
        let current = self.scroll.offset().y;
        if top < current {
            self.scroll.jump_to(Vec2d { x: 0.0, y: top });
        } else if bottom > current + viewport {
            self.scroll.jump_to(Vec2d {
                x: 0.0,
                y: (bottom - viewport).max(0.0),
            });
        }
    }
}

impl State<RunAnythingPopup> for RunAnythingPopupState {
    fn create(widget: RunAnythingPopup) -> Self {
        let executables = Vec::new();
        let help = HashMap::new();
        let entries =
            run_anything::complete_command("", &widget.recent, &executables, &help, &widget.root);
        let selected = (!entries.is_empty()).then_some(0);
        let mut state = Self {
            root: widget.root,
            workspace_name: widget.workspace_name,
            recent: widget.recent,
            on_close: widget.on_close,
            initial: widget.initial,
            controller: TextEditingController::new(),
            focus: FocusNode::new(),
            scroll: ScrollController::new(),
            offset: (0.0, 0.0),
            updater: None,
            executables,
            help,
            probed: HashSet::new(),
            shell_cache: HashMap::new(),
            shell_busy: false,
            shown_for: (String::new(), 0),
            caret_listener: None,
            query: String::new(),
            entries,
            actions: Vec::new(),
            selected,
        };
        if !state.initial.is_empty() {
            let initial = state.initial.clone();
            state.type_text(&initial);
        }
        state
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater.clone());
        // A shell completes at the caret, wherever it was moved to: the arrows and a click move it with no change of the text.
        {
            let seen = std::cell::Cell::new((
                self.controller.value().selection().focus(),
                self.controller.value().len(),
            ));
            let caret_updater = updater.clone();
            self.caret_listener = Some(self.controller.listen(move |value| {
                let now = (value.selection().focus(), value.len());
                let before = seen.replace(now);
                // A change of the text is told by the field, and is not one of the caret.
                if before.1 != now.1 || before.0 == now.0 {
                    return;
                }
                let updater = caret_updater.clone();
                // Not inside what changed the caret: it may be an update of this state.
                if let Some(venus) = Venus::current() {
                    venus.spawn(async move {
                        let _ = updater.try_set_state(|state| state.caret_moved());
                    });
                }
            }));
        }
        // Grab focus from the editor/terminal and hold Tab so Tab inserts completions instead of
        // moving keyboard focus out of the popup (matching SearchPopup).
        self.focus.request_focus();
        self.focus.set_holds_tab(true);
        let Some(venus) = Venus::current() else {
            return;
        };
        // Scan $PATH executables off the UI thread once per popup open.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(run_anything::scan_path_executables());
        });
        let sleeper = venus.clone();
        venus.spawn(async move {
            loop {
                match rx.try_recv() {
                    Ok(executables) => {
                        let _ = updater.try_set_state(move |state| {
                            state.executables = executables;
                            if !state.query.trim().is_empty() {
                                state.recompute_entries();
                            }
                        });
                        aimer::events::window::request_animation_frame();
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let _ = sleeper
                            .sleep(aimer::time::Duration::from_millis(16))
                            .await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
        });
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.on_close = new.on_close;
        // Asked to open again, but for the other start (`:` after the shortcut of the commands, or the other way
        // round): what is typed goes to it.
        if new.initial != self.initial {
            let text = new.initial.clone();
            self.initial = new.initial;
            self.type_text(&text);
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let on_close = Rc::clone(&this.on_close);
        let updater = this.updater();

        let on_changed = {
            let updater = updater.clone();
            move |text: String| {
                updater.set_state(move |state| state.refresh_entries(text));
            }
        };

        let settings = ProviderHandle::<Settings>::of(ctx);
        let on_key = {
            let updater = updater.clone();
            let store = store.clone();
            let settings = settings.clone();
            let on_close = Rc::clone(&on_close);
            move |key: &NamedKey, _: &aimer::events::element::Modifiers| match key {
                NamedKey::ArrowDown => {
                    updater.set_state(|state| state.step_selection(1));
                    true
                }
                NamedKey::ArrowUp => {
                    updater.set_state(|state| state.step_selection(-1));
                    true
                }
                NamedKey::PageDown => {
                    updater.set_state(|state| {
                        state.step_selection(RunAnythingPopup::MAX_VISIBLE_ROWS as isize)
                    });
                    true
                }
                NamedKey::PageUp => {
                    updater.set_state(|state| {
                        state.step_selection(-(RunAnythingPopup::MAX_VISIBLE_ROWS as isize))
                    });
                    true
                }
                NamedKey::Tab => {
                    updater.set_state(|state| state.complete_selected());
                    true
                }
                NamedKey::Enter => {
                    let store = store.clone();
                    let settings = settings.clone();
                    let on_close = Rc::clone(&on_close);
                    updater.set_state(move |state| {
                        if let Some(action) = state.chosen_action() {
                            // Shut first: what an action does can rebuild what the popup is part of.
                            on_close();
                            run_action::run(&store, &settings, action);
                        } else if let Some(cmd) = state.chosen_command() {
                            run_in_terminal(&store, &cmd);
                            on_close();
                        }
                    });
                    true
                }
                NamedKey::Escape => {
                    on_close();
                    true
                }
                _ => false,
            }
        };

        let drag_updater = updater.clone();
        let header = GestureDetector::new()
            .on_drag_update(move |data: DragUpdateData| {
                drag_updater.set_state(move |state| {
                    state.offset = dragged(state.offset, (data.delta_x, data.delta_y));
                });
            })
            .child(
                SizedBox::new()
                    .width(Dimension::Percent(100.0))
                    .height(RunAnythingPopup::HEADER_HEIGHT)
                    .box_child(
                        Container::new()
                            .padding(pad(0, 12, 0, 12))
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(6))
                                    .children([
                                        // icon(Icons::TERMINAL, 13, theme.marker).boxed(),
                                        Text::new("Run Anything")
                                            .text_style(
                                                fonts::ui()
                                                    .font_size(12)
                                                    .font_weight(FontWeight::Bold)
                                                    .color(theme.text),
                                            )
                                            .boxed(),
                                        Expanded::new().child(ZeroSizedBox).boxed(),
                                        Text::new(this.workspace_name.clone())
                                            .text_style(
                                                fonts::ui().font_size(11).color(theme.muted),
                                            )
                                            .boxed(),
                                    ]),
                            ),
                    ),
            );

        let field = TextField::new()
            .controller(this.controller.clone())
            .focus_node(this.focus.clone())
            .auto_focus(true)
            .hint("Type anything to run...")
            .hint_style(fonts::ui().font_size(14).color(theme.muted))
            .text_style(fonts::ui().font_size(14).color(theme.text))
            .decoration(Color::Transparent)
            .padding(
                LayoutSpacing::new()
                    .left(4)
                    .right(4)
                    .top(RunAnythingPopup::FIELD_TEXT_TOP),
            )
            .on_changed(on_changed)
            .on_key(on_key);

        let input_row = Container::new()
            .width(Dimension::Percent(100.0))
            .height(RunAnythingPopup::FIELD_HEIGHT)
            .padding(pad(0, 12, 0, 12))
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(6))
                    .children([
                        // SizedBox::new().width(6).notype(),
                        // The terminal for a command, and the fast-forward while what is typed is for an action.
                        ModeIcon::new(
                            Icons::TERMINAL,
                            Icons::FAST_FORWARD,
                            13,
                            theme.marker,
                            Action::query(&this.query).is_some(),
                        )
                        .boxed(),
                        Expanded::new()
                            .child(
                                SizedBox::new()
                                    .height(RunAnythingPopup::FIELD_HEIGHT)
                                    .box_child(field),
                            )
                            .boxed(),
                    ]),
            );

        let list_content: AnyWidget = if let Some(typed) = Action::query(&this.query) {
            if this.actions.is_empty() {
                Container::new()
                    .padding(pad(12, 14, 12, 14))
                    .child(
                        Text::new(format!("No action fits “{}”", typed.trim()))
                            .text_style(fonts::ui().font_size(12).color(theme.muted)),
                    )
                    .boxed()
            } else {
                let rows: Vec<AnyWidget> = this
                    .actions
                    .iter()
                    .enumerate()
                    .map(|(idx, (action, found))| {
                        let run_store = store.clone();
                        let run_settings = settings.clone();
                        let run_close = Rc::clone(&on_close);
                        let id = action.id;
                        command_row_widget(
                            CommandIcon::Action,
                            action.title.to_owned(),
                            found.ranges.clone(),
                            action.group.to_owned(),
                            false,
                            this.selected == Some(idx),
                            theme,
                            move || {
                                run_close();
                                run_action::run(&run_store, &run_settings, id);
                            },
                        )
                        .boxed()
                    })
                    .collect();
                Scrollable::new()
                    .controller(this.scroll.clone())
                    .vertical_scroll_bar(None)
                    .child(
                        Container::new()
                            .padding(pad(
                                RunAnythingPopup::LIST_PAD,
                                4,
                                RunAnythingPopup::LIST_PAD,
                                4,
                            ))
                            .child(
                                Column::new()
                                    .gaps(LayoutSpacing::vertical(1))
                                    .children(rows),
                            ),
                    )
                    .boxed()
            }
        } else if this.entries.is_empty() {
            let trimmed = this.query.trim().to_owned();
            if trimmed.is_empty() {
                Container::new()
                    .padding(pad(12, 14, 12, 14))
                    .child(
                        Text::new("No recent commands yet — type any command to run")
                            .text_style(fonts::ui().font_size(12).color(theme.muted)),
                    )
                    .boxed()
            } else {
                let run_store = store.clone();
                let run_close = Rc::clone(&on_close);
                let cmd = trimmed.clone();
                Container::new()
                    .padding(pad(
                        RunAnythingPopup::LIST_PAD,
                        4,
                        RunAnythingPopup::LIST_PAD,
                        4,
                    ))
                    .child(command_row_widget(
                        CommandIcon::Run,
                        format!("Run “{trimmed}”"),
                        Vec::new(),
                        "Run command".to_owned(),
                        false,
                        true,
                        theme,
                        move || {
                            run_in_terminal(&run_store, &cmd);
                            run_close();
                        },
                    ))
                    .boxed()
            }
        } else {
            let rows: Vec<AnyWidget> = this
                .entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    let run_store = store.clone();
                    let run_close = Rc::clone(&on_close);
                    let cmd = entry.command.clone();
                    command_row_widget(
                        entry.icon,
                        entry.command.clone(),
                        entry.matched.clone(),
                        entry.detail.clone(),
                        entry.kind == CommandKind::Recent,
                        this.selected == Some(idx),
                        theme,
                        move || {
                            run_in_terminal(&run_store, &cmd);
                            run_close();
                        },
                    )
                    .boxed()
                })
                .collect();
            Scrollable::new()
                .controller(this.scroll.clone())
                .vertical_scroll_bar(None)
                .child(
                    Container::new()
                        .padding(pad(
                            RunAnythingPopup::LIST_PAD,
                            4,
                            RunAnythingPopup::LIST_PAD,
                            4,
                        ))
                        .child(
                            Column::new()
                                .gaps(LayoutSpacing::vertical(1))
                                .children(rows),
                        ),
                )
                .boxed()
        };

        // Fixed list height matching SearchPopup so the top edge stays anchored while typing.
        let list_box = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(RunAnythingPopup::list_height())
            .box_child(list_content);

        let footer = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(RunAnythingPopup::FOOTER_HEIGHT)
            .box_child(
                Container::new()
                    .padding(pad(0, 12, 0, 12))
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .children([Text::new(if Action::query(&this.query).is_some() {
                                "↑↓ select | Tab complete | Return do action | Esc close"
                            } else {
                                "↑↓ select | Tab complete · Return run | : actions | Esc close"
                            })
                            .text_style(fonts::ui().font_size(11).color(theme.muted))
                            .boxed()]),
                    ),
            );

        let card = Container::new()
            .width(RunAnythingPopup::WIDTH)
            .fit_content()
            .decoration(Popup::frame(theme))
            .child(Column::new().children([
                header.notype(),
                rule::horizontal(theme.divider).notype(),
                input_row.notype(),
                rule::horizontal(theme.divider).notype(),
                list_box.notype(),
                rule::horizontal(theme.divider).notype(),
                footer.notype(),
            ]));

        // Full-window barrier matching SearchPopup: clicking outside the card closes it.
        let barrier = {
            let close = Rc::clone(&on_close);
            Button::new()
                .no_decor()
                .on_press(move || close())
                .build(|_state| {
                    SizedBox::new()
                        .width(Dimension::Percent(100.0))
                        .height(Dimension::Percent(100.0))
                })
        };

        let above = Popup::vertical_above(Popup::watch_fullscreen(ctx));

        Stack::new().children([
            barrier.boxed(),
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0))
                .box_child(
                    Column::new()
                        .horizontal_alignment(BoxAlignment::Center)
                        .children([
                            Expanded::new()
                                .flex(above)
                                .box_child(ZeroSizedBox),
                            Container::new()
                                .padding(Popup::centering_padding(this.offset, above))
                                .fit_content()
                                .box_child(
                                    SizedBox::new()
                                        .height(RunAnythingPopup::anchor_height())
                                        .child(card),
                                ),
                            Expanded::new()
                                .flex(1.0 - above)
                                .box_child(ZeroSizedBox),
                        ]),
                ),
        ])
    }
}

/// Maps a [`CommandIcon`] to its Lucide glyph and semantic color in `CodeTheme`.
fn icon_for(kind: CommandIcon, theme: &CodeTheme) -> (&'static aimer::StaticSvg, Color) {
    match kind {
        CommandIcon::Run => (Icons::PLAY, theme.marker),
        CommandIcon::Test => (Icons::FLASK_CONICAL, theme.success),
        CommandIcon::Build => (Icons::HAMMER, theme.caution),
        CommandIcon::Cargo => (Icons::PACKAGE, theme.marker),
        CommandIcon::Git => (Icons::GIT_BRANCH, theme.accent),
        CommandIcon::Aimer => (Icons::SPARKLES, theme.marker),
        CommandIcon::Rust => (Icons::WRENCH, theme.muted),
        CommandIcon::Folder => (Icons::FOLDER, theme.muted),
        CommandIcon::File => (Icons::FILE, theme.muted),
        CommandIcon::Shell => (Icons::TERMINAL, theme.muted),
        CommandIcon::Action => (Icons::ZAP, theme.marker),
    }
}

/// Builds a `TextSpan` highlighting fuzzy-matched byte ranges in bold `theme.marker`.
fn highlighted_command_span(text: &str, ranges: &[Range<usize>], theme: &CodeTheme) -> TextSpan {
    if ranges.is_empty() {
        return TextSpan::root([TextSpan::new(text)]);
    }
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    for range in ranges {
        let start = range.start.min(text.len());
        let end = range.end.min(text.len());
        if start > cursor && text.is_char_boundary(cursor) && text.is_char_boundary(start) {
            spans.push(TextSpan::new(&text[cursor..start]));
        }
        if end > start && text.is_char_boundary(start) && text.is_char_boundary(end) {
            spans.push(
                TextSpan::new(&text[start..end]).style(
                    SpanStyle::new()
                        .font_weight(FontWeight::Bold)
                        .color(theme.marker),
                ),
            );
        }
        cursor = end;
    }
    if cursor < text.len() && text.is_char_boundary(cursor) {
        spans.push(TextSpan::new(&text[cursor..]));
    }
    TextSpan::root(spans)
}

/// `text` cut to `max` letters, with an ellipsis where it was cut: a long description of a command (`cargo test` has one of
/// seventy letters) is not to leave the command no room.
fn shortened(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}\u{2026}", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

#[allow(clippy::too_many_arguments)]
fn command_row_widget(
    icon_kind: CommandIcon,
    command: String,
    matched: Vec<Range<usize>>,
    detail: String,
    recent: bool,
    selected: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    let (glyph, icon_color) = icon_for(icon_kind, &theme);
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if selected {
                theme.marker.with_alpha(Popup::ROW_HIGHLIGHT)
            } else if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let span = highlighted_command_span(&command, &matched, &theme);
            let mut right_cells: Vec<AnyWidget> = Vec::new();
            if recent {
                right_cells.push(icon(Icons::CLOCK, 11, theme.muted).boxed());
            }
            right_cells.push(
                Text::new(shortened(&detail, RunAnythingPopup::MAX_DETAIL_CHARS))
                    .text_style(fonts::ui().font_size(12).color(theme.muted))
                    .boxed(),
            );
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(RunAnythingPopup::ROW_HEIGHT)
                .box_child(
                    Container::new()
                        .width(Dimension::Percent(100.0))
                        .padding(pad(0, 10, 0, 10))
                        .decoration([BorderRadius::all(6).notype(), bg.notype()])
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .gaps(LayoutSpacing::all(8))
                                .children([
                                    icon(glyph, 13, icon_color).boxed(),
                                    Expanded::new()
                                        .child(
                                            RichText::new(span).text_style(
                                                fonts::ui()
                                                    .font_size(13)
                                                    .color(theme.text)
                                                    .text_overflow(TextOverflow::Ellipsis),
                                            ),
                                        )
                                        .boxed(),
                                    Row::new()
                                        .vertical_alignment(BoxAlignment::Center)
                                        .gaps(LayoutSpacing::all(4))
                                        .children(right_cells)
                                        .boxed(),
                                ]),
                        ),
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    #[test]
    fn keyboard_navigation_and_tab_completion_work_on_history_and_completions() {
        let scratch = Scratch::new("run-anything-nav");
        let recent = vec!["git status".to_owned(), "cargo test".to_owned()];
        let mut state = RunAnythingPopupState::create(RunAnythingPopup::new(
            scratch.0.clone(),
            "demo".to_owned(),
            recent,
            Rc::new(|| {}),
        ));
        state.executables = vec!["cargo".to_owned(), "cat".to_owned()];

        // Initial selection on empty input is the first recent command.
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.chosen_command().as_deref(), Some("git status"));

        // Down / Up cycle through history.
        state.step_selection(1);
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.chosen_command().as_deref(), Some("cargo test"));

        // Tab on a history item inserts the full command into the input field.
        state.complete_selected();
        assert_eq!(state.controller.value().text(), "cargo test");
        assert_eq!(state.query, "cargo test");

        // Typing a prefix filters executables; Tab inserts executable with trailing space.
        state.refresh_entries("ca".to_owned());
        state.step_selection(0); // select index 0 ("cargo test" or "cargo")
        let cargo_idx = state
            .entries
            .iter()
            .position(|e| e.command == "cargo" && e.kind == CommandKind::Executable)
            .expect("cargo executable in completions");
        state.selected = Some(cargo_idx);
        state.complete_selected();
        assert_eq!(state.controller.value().text(), "cargo ");
        assert_eq!(state.query, "cargo ");
    }

    fn opened(initial: &str) -> RunAnythingPopupState {
        let scratch = Scratch::new("run-anything-actions");
        RunAnythingPopupState::create(
            RunAnythingPopup::new(
                scratch.0.clone(),
                "demo".to_owned(),
                vec!["git status".to_owned()],
                Rc::new(|| {}),
            )
            .query(initial),
        )
    }

    fn titles(state: &RunAnythingPopupState) -> Vec<&'static str> {
        state
            .actions
            .iter()
            .map(|(action, _)| action.title)
            .collect()
    }

    #[test]
    fn the_actions_are_listed_only_when_what_is_typed_starts_with_the_prefix() {
        let mut state = opened("");
        assert!(state.actions.is_empty(), "the history is listed, no action");
        state.refresh_entries("close".to_owned());
        assert!(state.actions.is_empty(), "no prefix, no action");
        assert_eq!(state.chosen_action(), None);

        state.refresh_entries(":".to_owned());
        assert_eq!(
            state.actions.len(),
            Action::ALL.len(),
            "the prefix alone lists them all"
        );
        assert!(state.entries.is_empty(), "no command beside the actions");
        assert_eq!(state.selected, Some(0));
        assert_eq!(state.chosen_action(), Some(ActionId::OpenSettings));

        state.refresh_entries(":Close Workspace".to_owned());
        assert_eq!(titles(&state)[0], "Close Workspace");
        assert_eq!(state.chosen_action(), Some(ActionId::CloseWorkspace));
        assert_eq!(
            state.chosen_command(),
            None,
            "an action is never run as a command"
        );

        state.refresh_entries(":zzzz".to_owned());
        assert!(state.actions.is_empty());
        assert_eq!(
            state.chosen_action(),
            None,
            "nothing fits, so Return does nothing"
        );

        state.refresh_entries("git".to_owned());
        assert!(
            state.actions.is_empty(),
            "back to the commands once the prefix is gone"
        );
        assert!(!state.entries.is_empty());
    }

    #[test]
    fn the_arrows_and_tab_work_on_the_actions() {
        let mut state = opened(":");
        state.step_selection(1);
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.chosen_action(), Some(Action::ALL[1].id));
        state.step_selection(-2);
        assert_eq!(
            state.selected,
            Some(Action::ALL.len() - 1),
            "going up from the first goes round"
        );

        state.refresh_entries(":problems".to_owned());
        state.complete_selected();
        assert_eq!(state.controller.value().text(), ":Toggle Problems Panel");
        assert_eq!(state.query, ":Toggle Problems Panel");
        assert_eq!(state.chosen_action(), Some(ActionId::ToggleProblems));
    }

    #[test]
    fn it_opens_with_what_it_was_asked_to_start_with() {
        let state = opened(":");
        assert_eq!(state.controller.value().text(), ":");
        assert_eq!(state.actions.len(), Action::ALL.len());
        assert_eq!(state.selected, Some(0));

        let state = opened("");
        assert_eq!(state.controller.value().text(), "");
        assert_eq!(state.selected, Some(0), "the latest command, as before");
    }

    /// A popup that has been told what the shell offered for `line`, with `text` typed and the caret at `caret`.
    fn typed_with_shell(
        text: &str,
        caret: usize,
        line: &str,
        offered: &[(&str, &str)],
    ) -> RunAnythingPopupState {
        let mut state = opened("");
        state.shell_cache.insert(
            line.to_owned(),
            offered
                .iter()
                .map(|(value, description)| Candidate {
                    value: (*value).into(),
                    description: (*description).into(),
                })
                .collect(),
        );
        state.controller.set_text(text);
        state.controller.select_bytes(caret, caret);
        state.refresh_entries(text.to_owned());
        state
    }

    fn caret_of(state: &RunAnythingPopupState) -> usize {
        state.controller.value().selection().focus()
    }

    #[test]
    fn tab_completes_the_word_at_the_caret_and_leaves_what_follows_it() {
        let mut state = typed_with_shell(
            "cargo build --rel --verbose",
            17,
            "cargo build --rel",
            &[("--release", "Build in release mode")],
        );
        assert_eq!(state.entries[0].command, "cargo build --release --verbose");
        state.complete_selected();
        assert_eq!(
            state.controller.value().text(),
            "cargo build --release --verbose",
            "a space follows already, so none is added"
        );
        assert_eq!(
            caret_of(&state),
            "cargo build --release".len(),
            "the caret is after the word that was put in"
        );
    }

    #[test]
    fn a_word_that_is_whole_is_followed_by_a_space_and_a_folder_or_a_flag_that_takes_a_value_is_not()
     {
        let mut state = typed_with_shell(
            "cargo build --rel",
            17,
            "cargo build --rel",
            &[("--release", "")],
        );
        state.complete_selected();
        assert_eq!(state.controller.value().text(), "cargo build --release ");
        assert_eq!(caret_of(&state), 22);
        let mut state = typed_with_shell("ls my", 5, "ls my", &[("my dir/", "")]);
        state.complete_selected();
        assert_eq!(state.controller.value().text(), r"ls my\ dir/");
        assert_eq!(
            caret_of(&state),
            r"ls my\ dir/".len(),
            "no space after a folder: the path goes on"
        );
        let mut state = typed_with_shell(
            "cargo build --man",
            17,
            "cargo build --man",
            &[("--manifest-path=", "")],
        );
        state.complete_selected();
        assert_eq!(
            state.controller.value().text(),
            "cargo build --manifest-path="
        );
    }

    #[test]
    fn with_no_row_chosen_tab_puts_in_what_the_rows_share_and_then_the_first() {
        let mut state = typed_with_shell(
            "cargo build --rel",
            17,
            "cargo build --rel",
            &[
                ("--release", "a"),
                ("--release-x", "b"),
                ("--release-y", "c"),
            ],
        );
        assert_eq!(state.selected, None);
        state.complete_selected();
        assert_eq!(
            state.controller.value().text(),
            "cargo build --release",
            "what is shared, and no space: more may follow"
        );
        assert_eq!(caret_of(&state), 21);
        // The new line was not asked of the shell: it is told that it has the same rows.
        state.shell_cache.insert(
            "cargo build --release".to_owned(),
            vec![
                Candidate {
                    value: "--release".into(),
                    description: String::new(),
                },
                Candidate {
                    value: "--release-x".into(),
                    description: String::new(),
                },
            ],
        );
        state.refresh_entries("cargo build --release".to_owned());
        state.complete_selected();
        assert_eq!(
            state.controller.value().text(),
            "cargo build --release ",
            "nothing more is shared: the first is put in"
        );
    }

    #[test]
    fn a_row_that_is_chosen_is_put_in_even_when_the_rows_share_more() {
        let mut state = typed_with_shell(
            "git checkout ma",
            15,
            "git checkout ma",
            &[("main", ""), ("master", "")],
        );
        state.step_selection(1);
        state.step_selection(1);
        state.complete_selected();
        assert_eq!(state.controller.value().text(), "git checkout master ");
    }

    #[test]
    fn moving_the_caret_to_another_word_lists_what_completes_that_word() {
        let mut state =
            typed_with_shell("cargo bu --verbose", 8, "cargo bu", &[("build", "Compile")]);
        assert_eq!(state.entries[0].command, "cargo build --verbose");
        // The caret goes to the end of the line, where nothing was asked of the shell: the word there is a flag.
        state.controller.select_bytes(18, 18);
        state.shell_cache.insert(
            "cargo bu --verbose".to_owned(),
            vec![Candidate {
                value: "--verbose".into(),
                description: String::new(),
            }],
        );
        state.caret_moved();
        assert_eq!(state.shown_for.1, 18);
        assert_eq!(state.entries[0].command, "cargo bu --verbose");
        // A caret that did not move is not looked at again.
        let before = state.entries.clone();
        state.caret_moved();
        assert_eq!(state.entries, before);
    }

    #[test]
    fn a_caret_past_the_end_or_inside_a_letter_is_brought_to_a_letter() {
        let mut state = opened("");
        state.controller.set_text("echo 日本");
        state.query = "echo 日本".to_owned();
        state.controller.select_bytes(6, 6);
        assert_eq!(state.caret(), 5, "inside 日: back to where it starts");
        state.query = "echo".to_owned();
        assert_eq!(state.caret(), 4, "past the end of what is typed");
    }

    #[test]
    fn an_answer_that_comes_while_choosing_keeps_the_row_that_is_chosen() {
        let mut state = typed_with_shell(
            "git checkout ",
            13,
            "git checkout ",
            &[("main", ""), ("dev", "")],
        );
        state.step_selection(1);
        state.step_selection(1);
        assert_eq!(state.chosen_command().as_deref(), Some("git checkout dev"));
        state.shell_answered(
            "git checkout ".to_owned(),
            vec![
                Candidate {
                    value: "feature".into(),
                    description: String::new(),
                },
                Candidate {
                    value: "dev".into(),
                    description: String::new(),
                },
            ],
        );
        assert_eq!(
            state.chosen_command().as_deref(),
            Some("git checkout dev"),
            "it moved to where it is now"
        );
        assert_eq!(state.selected, Some(1));
    }

    #[test]
    fn a_long_description_is_cut_to_leave_the_command_its_room() {
        assert_eq!(shortened("Recent", 32), "Recent");
        assert_eq!(
            shortened(
                "Execute all unit and integration tests and build examples of a local package",
                32
            ),
            "Execute all unit and integration\u{2026}"
        );
        assert_eq!(
            shortened("abc", 3),
            "abc",
            "as long as it may be is not cut"
        );
        assert_eq!(
            shortened("日本語日本語", 3),
            "日本語\u{2026}",
            "it is cut at a letter"
        );
        assert_eq!(shortened("", 3), "");
    }

    #[test]
    fn asking_again_for_the_other_start_switches_what_is_typed() {
        let mut state = opened("");
        state.adopt_config_from(RunAnythingPopupState::create(
            RunAnythingPopup::new(PathBuf::new(), String::new(), Vec::new(), Rc::new(|| {}))
                .query(":"),
        ));
        assert_eq!(state.controller.value().text(), ":");
        assert_eq!(state.actions.len(), Action::ALL.len());
    }
}
