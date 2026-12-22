//! What is drawn in place of the lines of a macro that is shown expanded: its code, in a text of its own that can be
//! read, selected and copied from, and not edited.

use std::ops::Range;
use std::rc::Rc;

use aimer::events::element::NamedKey;
use aimer::input::input::TextHover;
use aimer::input::{TextArea, TextEditingController};
use aimer::style::{LayoutSpacing, TextStyle};
use aimer::{
    BuildContext, Color, Container, FocusNode, Shortcuts, State, StateView, StatefulWidget, Widget,
    ZeroSizedBox,
};
use refractor_base::settings::ThemeMode;
use refractor_docs::doc_comments::indent_px;
use refractor_text::syntax::{SyntaxHighlighter, SyntaxPalette};

use super::MacroExpander;
use super::menu::BlockHandle;
use crate::editor_menu;
use crate::fonts;
use crate::hover::HoverCell;
use crate::screen::editor::context_menu;
use crate::theme::CodeTheme;

/// How a block is drawn.
#[derive(Clone, Copy)]
pub(super) struct BlockStyle {
    pub mode: ThemeMode,
    /// The size of the code, which is that of the editor.
    pub code_size: u32,
    /// The bytes of indent of the line the block stands for, which it is drawn after.
    pub indent: usize,
}

/// The code a macro expands to, drawn as the editor draws code.
#[derive(Clone, StatefulWidget)]
pub(super) struct ExpansionView {
    /// The comment that says what was expanded, and the code under it.
    shown: Rc<str>,
    handle: BlockHandle,
    style: BlockStyle,
}

impl ExpansionView {
    /// The least room before the code, which keeps it clear of the bar beside the block, in logical pixels.
    const GAP: f32 = 8.0;
    /// How much of the marker color is behind the lines of a block.
    const TINT: f32 = 0.02;

    pub fn new(title: &str, handle: BlockHandle, style: BlockStyle) -> Self {
        Self {
            shown: format!("{title}\n{}", handle.code).into(),
            handle,
            style,
        }
    }
}

pub(super) struct ExpansionViewState {
    widget: ExpansionView,
    /// The text that is shown, which holds the selection.
    controller: TextEditingController,
    focus: FocusNode,
    syntax: SyntaxHighlighter,
}

impl State<ExpansionView> for ExpansionViewState {
    fn create(widget: ExpansionView) -> Self {
        let controller = TextEditingController::with_text(&*widget.shown);
        controller.select(0, 0);
        Self {
            controller,
            focus: FocusNode::new(),
            syntax: SyntaxHighlighter::rust(SyntaxPalette::for_mode(widget.style.mode)),
            widget,
        }
    }

    fn adopt_config_from(&mut self, _new: Self) {
        // The key of the block is made of what it shows: another code is another block.
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let style = this.widget.style;
        let theme = CodeTheme::for_mode(style.mode);
        // Where the macro was written, so that the code lines up with what is round it.
        let left = indent_px(style.indent, style.code_size as f32).max(ExpansionView::GAP);
        let area = TextArea::new()
            .controller(this.controller.clone())
            .focus_node(this.focus.clone())
            .read_only(true)
            .expand(false)
            .wrap(false)
            .min_lines(1)
            // Inside the text and not round it, so that the whole of the block is the text's: the file takes a click
            // that nothing of a block does as a request to edit what the block stands for, and goes to it.
            .padding(LayoutSpacing::new().left(left.round() as u32))
            .decoration(Color::Transparent)
            .text_style(
                TextStyle::new()
                    .font_family(fonts::code_family())
                    .font_size(style.code_size)
                    .color(theme.code),
            )
            // The selection of the editor, so that a block is read as the text round it is.
            .selection_color(theme.selection.with_alpha(0.13))
            .selection_radius(CodeTheme::SELECTION_RADIUS)
            // No caret: nothing can be typed here, so there is no place of insertion to show.
            .caret(|_| ZeroSizedBox)
            .highlighter(this.syntax.highlighter());
        // The names of the code are gone to and rested on as those of the file are.
        let (read, syntax) = (this.controller.clone(), this.syntax.clone());
        let name_at: Rc<dyn Fn(usize) -> Option<Range<usize>>> =
            Rc::new(move |byte| syntax.link_at(&read.snapshot(), byte));
        let go: Rc<dyn Fn(Range<usize>)> = {
            let (read, handle) = (this.controller.clone(), this.widget.handle.clone());
            Rc::new(move |name| {
                if let Some(host) = handle.host.upgrade() {
                    host.go_from(handle.anchor.get(), &read.snapshot(), name);
                }
            })
        };
        let clicked = |names: &Rc<dyn Fn(usize) -> Option<Range<usize>>>,
                       go: &Rc<dyn Fn(Range<usize>)>| {
            let (names, go) = (Rc::clone(names), Rc::clone(go));
            move |byte, _| {
                if let Some(name) = names(byte) {
                    go(name);
                }
            }
        };
        let (rested, resting) = (this.controller.clone(), this.widget.handle.clone());
        let (names, dismissed) = (Rc::clone(&name_at), this.widget.handle.host.clone());
        let hover = TextHover::new(HoverCell::DELAY, move |spot| {
            if let Some(host) = resting.host.upgrade() {
                host.hover_from(resting.anchor.get(), &rested.snapshot(), spot);
            }
        })
        .range_at(move |byte| names(byte))
        .on_dismiss(move || {
            if let Some(host) = dismissed.upgrade() {
                host.dismiss_card();
            }
        });
        let linked = Rc::clone(&name_at);
        let area = area
            .link_range(move |byte| linked(byte))
            .on_command_click_at(clicked(&name_at, &go))
            .on_force_click_at(clicked(&name_at, &go))
            .on_hover(hover);
        let (menu, keys) = (this.widget.handle.clone(), this.widget.handle.clone());
        let area = area
            .context_menu_items(move |request| {
                let name =
                    editor_menu::name_of(&|byte| name_at(byte), request.byte, &request.selection);
                let go = Rc::clone(&go);
                menu.menu(
                    theme,
                    name.map(|name| Box::new(move || go(name.clone())) as Box<dyn Fn()>),
                )
            })
            .context_menu_style(context_menu::style(theme))
            // The field would give the keyboard up to no one: it goes back to the file.
            .on_key(move |key, _| {
                let host = keys.host.upgrade();
                matches!(key, NamedKey::Escape) && host.is_some_and(|host| host.focus_file())
            });
        let collapsed = this.widget.handle.clone();
        // The keys that close a block from the file close it from inside it too.
        let area = Shortcuts::new()
            .bind_str(MacroExpander::SHORTCUT, move || {
                if let Some(host) = collapsed.host.upgrade() {
                    host.collapse_at(collapsed.anchor.get());
                }
            })
            .child(area);
        Container::new()
            .color(theme.marker.with_alpha(ExpansionView::TINT))
            .child(area)
    }
}
