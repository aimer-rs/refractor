//! What the menu of a right click in a block offers beyond the clipboard verbs of its text.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use aimer::input::input::ContextMenuExtras;
use aimer::svg::StaticSvg;
use aimer::{ContextMenuItem, Icons};

use super::MacroExpander;
use crate::components::marker::tinted;
use crate::editor_menu::Action;
use crate::theme::CodeTheme;

/// The block that a menu is of.
#[derive(Clone)]
pub(super) struct BlockHandle {
    pub host: Weak<MacroExpander>,
    /// The byte where its macro starts, which moves as the text before it is edited.
    pub anchor: Rc<Cell<usize>>,
    /// What the macro expands to, without the comment above it.
    pub code: Rc<str>,
    /// Whether the code may be written in place of the macro.
    pub replaceable: bool,
}

impl BlockHandle {
    /// The rows of the menu, for `theme`. `go` goes to where the name that was clicked is defined, if one was.
    pub fn menu(&self, theme: CodeTheme, go: Option<Box<dyn Fn()>>) -> ContextMenuExtras {
        let item =
            |label: &'static str, icon: &'static StaticSvg, enabled: bool, run: Box<dyn Fn()>| {
                let color = if enabled { theme.text } else { theme.muted };
                ContextMenuItem::new(label)
                    .enabled(enabled)
                    .icon(tinted(icon, color).scene().clone())
                    .on_select(move || run())
            };
        let code = Rc::clone(&self.code);
        let (replaced, replaced_at) = (self.host.clone(), Rc::clone(&self.anchor));
        let (collapsed, collapsed_at) = (self.host.clone(), Rc::clone(&self.anchor));
        let action = Action::GoToDefinition;
        let named = go.is_some();
        let mut definition = item(
            action.label(),
            action.icon(),
            named,
            go.unwrap_or_else(|| Box::new(|| {})),
        );
        if let Some(hint) = action.hint(cfg!(any(target_os = "macos", target_os = "ios"))) {
            definition = definition.hint(hint);
        }
        ContextMenuExtras {
            before: Vec::new(),
            after: vec![
                definition,
                item(
                    "Copy All",
                    Icons::COPY,
                    true,
                    Box::new(move || MacroExpander::copy(&code)),
                )
                .separated(),
                item(
                    "Replace Macro with Expansion",
                    Icons::REPLACE,
                    self.replaceable,
                    Box::new(move || {
                        if let Some(host) = replaced.upgrade() {
                            host.replace_at(replaced_at.get());
                        }
                    }),
                )
                .separated(),
                item(
                    "Collapse Macro",
                    Icons::BOOK_ALERT,
                    true,
                    Box::new(move || {
                        if let Some(host) = collapsed.upgrade() {
                            host.collapse_at(collapsed_at.get());
                        }
                    }),
                ),
            ],
        }
    }
}
