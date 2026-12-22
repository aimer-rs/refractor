//! Confirmation modal shown when closing a terminal tab with an active foreground process,
//! styled to match Refractor's native prompt dialogs (`TreePromptCard`).

use std::cell::RefCell;

use aimer::input::button::Button;
use aimer::modal::{Modal, ModalHandle, ModalScope};
use aimer::style::{BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    Alignment, BoxAlignment, BuildContext, Center, Color, Column, Container, Expanded, FontWeight,
    Icons, ProviderContext, ProviderHandle, Row, Shortcuts, State, StateUpdater, StateView,
    StatefulWidget, Widget, ZeroSizedBox,
};

use crate::components::icon::icon;
use crate::components::popup::Popup;
use crate::fonts;
use crate::theme::CodeTheme;
use refractor_workspace::workspace::{PendingTerminalClose, Workspace};

/// Zero-sized host widget mounted in `EditorScreen` that presents or dismisses the terminal
/// close-confirmation modal in sync with `Workspace::pending_terminal_close()`.
#[derive(Clone, StatefulWidget)]
pub struct TerminalCloseCard;

impl TerminalCloseCard {
    const WIDTH: u32 = 360;
    const PADDING: u32 = 14;
}

struct ActiveModal {
    request_id: u64,
    handle: ModalHandle,
}

struct TerminalCloseCardState {
    active: RefCell<Option<ActiveModal>>,
}

impl TerminalCloseCardState {
    fn dismiss(&self) {
        if let Some(active) = self.active.borrow_mut().take() {
            active.handle.dismiss();
        }
    }
}

impl Drop for TerminalCloseCardState {
    fn drop(&mut self) {
        self.dismiss();
    }
}

impl State<TerminalCloseCard> for TerminalCloseCardState {
    fn create(_widget: TerminalCloseCard) -> Self {
        Self {
            active: RefCell::new(None),
        }
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let pending = ctx.select::<Workspace, Option<PendingTerminalClose>>(|space| {
            space.pending_terminal_close()
        });

        let Some(pending) = pending else {
            this.dismiss();
            return ZeroSizedBox;
        };

        let already_showing = this
            .active
            .borrow()
            .as_ref()
            .is_some_and(|shown| {
                shown.request_id == pending.request_id && shown.handle.is_showing()
            });
        if !already_showing {
            this.dismiss();
            let scope = ModalScope::capture(ctx);
            let handle = Modal::new()
                .alignment(Alignment::MidCenter)
                .barrier_dismissible(true)
                .escape_dismissible(true)
                .animation(Popup::modal_animation())
                .scope(scope)
                .child(TerminalCloseDialog::new(pending.clone()))
                .show();
            *this.active.borrow_mut() = Some(ActiveModal {
                request_id: pending.request_id,
                handle,
            });
        }

        ZeroSizedBox
    }
}

/// The card content presented inside the [`Modal`] overlay, matching `TreePromptCard`.
#[derive(Clone, StatefulWidget)]
struct TerminalCloseDialog {
    pending: PendingTerminalClose,
}

impl TerminalCloseDialog {
    fn new(pending: PendingTerminalClose) -> Self {
        Self { pending }
    }
}

struct TerminalCloseDialogState {
    pending: PendingTerminalClose,
    store: Option<ProviderHandle<Workspace>>,
    /// True once mounted in the modal host; temporary states created for `adopt_config_from` stay false.
    mounted: bool,
}

impl Drop for TerminalCloseDialogState {
    fn drop(&mut self) {
        if self.mounted
            && let Some(store) = &self.store
        {
            let req_id = self.pending.request_id;
            if store
                .read()
                .pending_terminal_close()
                .is_some_and(|cur| cur.request_id == req_id)
            {
                store.update(|space| space.cancel_close_terminal());
            }
        }
    }
}

impl State<TerminalCloseDialog> for TerminalCloseDialogState {
    fn create(widget: TerminalCloseDialog) -> Self {
        Self {
            pending: widget.pending,
            store: None,
            mounted: false,
        }
    }

    fn on_mount(&mut self, _updater: StateUpdater<Self>) {
        self.mounted = true;
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.pending = new.pending.clone();
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        if this.store.is_none() {
            this.set_state(move |state| state.store = Some(store));
        }

        let detail = confirmation_detail(this.pending.process_name.as_deref());
        let cancel_store = store;
        let close_btn_store = store;
        let confirm_store = store;
        let enter_store = store;

        let header = Row::new()
            .vertical_alignment(BoxAlignment::Center)
            .children([
                Text::new("Close Terminal")
                    .text_style(
                        fonts::ui()
                            .font_size(13)
                            .color(theme.text)
                            .font_weight(FontWeight::Bold),
                    )
                    .boxed(),
                Expanded::new().child(ZeroSizedBox).boxed(),
                close_button(theme, move || {
                    close_btn_store.update(|space| space.cancel_close_terminal());
                })
                .boxed(),
            ]);

        let cancel_btn = action_button(
            "Cancel",
            Color::Transparent,
            theme.hover,
            Some(theme.divider),
            theme.text,
            FontWeight::Normal,
            move || cancel_store.update(|space| space.cancel_close_terminal()),
        );
        let confirm_btn = action_button(
            "Close Tab",
            theme.marker,
            theme.marker.darken(0.1),
            None,
            Color::WHITE,
            FontWeight::Bold,
            move || confirm_store.update(|space| space.confirm_close_terminal()),
        );

        let card = Container::new()
            .width(TerminalCloseCard::WIDTH)
            .fit_content()
            .decoration(Popup::frame(theme))
            .padding(LayoutSpacing::all(TerminalCloseCard::PADDING))
            .child(
                Column::new()
                    .gaps(LayoutSpacing::all(10))
                    .children([
                        header.boxed(),
                        Text::new(detail)
                            .text_style(fonts::ui().font_size(12).color(theme.muted))
                            .boxed(),
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(8))
                            .children([
                                Expanded::new().child(ZeroSizedBox).boxed(),
                                cancel_btn.boxed(),
                                confirm_btn.boxed(),
                            ])
                            .boxed(),
                    ]),
            );

        // Return confirms; Escape and backdrop clicks are handled by the Modal itself.
        Shortcuts::new()
            .window(true)
            .bind_str("Enter", move || {
                enter_store.update(|space| space.confirm_close_terminal());
            })
            .child(card)
    }
}

/// Formats the confirmation detail line naming the active foreground process when known.
fn confirmation_detail(process_name: Option<&str>) -> String {
    match process_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("“{name}” is still running in this tab and will be terminated."),
        None => "A process is still running in this tab and will be terminated.".to_owned(),
    }
}

fn close_button(theme: CodeTheme, on_press: impl Fn() + 'static) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let fg = if state.is_hovered {
                theme.text
            } else {
                theme.muted
            };
            Container::new()
                .padding(LayoutSpacing::all(3))
                .decoration(
                    BoxDecoration::new()
                        .background_color(bg)
                        .border_radius(4),
                )
                .child(icon(Icons::X, 14, fg))
        })
}

fn action_button(
    label: &'static str,
    fill: Color,
    hover_fill: Color,
    border: Option<Color>,
    text_color: Color,
    weight: FontWeight,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered { hover_fill } else { fill };
            let mut decoration = BoxDecoration::new()
                .background_color(bg)
                .border_radius(5);
            if let Some(border_color) = border {
                let edge = || {
                    BorderSlice::new()
                        .color(border_color)
                        .style(BorderStyle::Solid)
                        .stroke(1.0)
                };
                decoration = decoration.border(
                    BoxBorder::new()
                        .top(edge())
                        .bottom(edge())
                        .left(edge())
                        .right(edge()),
                );
            }
            Container::new()
                .padding(
                    LayoutSpacing::new()
                        .left(12)
                        .right(12)
                        .top(5)
                        .bottom(5),
                )
                .decoration(decoration)
                .child(
                    Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(12)
                                .color(text_color)
                                .font_weight(weight),
                        ),
                    ),
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_detail_names_process_or_falls_back() {
        assert_eq!(
            confirmation_detail(Some("cargo")),
            "“cargo” is still running in this tab and will be terminated."
        );
        assert_eq!(
            confirmation_detail(Some("   ")),
            "A process is still running in this tab and will be terminated."
        );
        assert_eq!(
            confirmation_detail(None),
            "A process is still running in this tab and will be terminated."
        );
    }
}
