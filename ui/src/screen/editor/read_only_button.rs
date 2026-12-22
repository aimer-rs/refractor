//! The status bar's lock, shown for a file that may not be edited.

use std::rc::Rc;

use aimer::decoration::Decoration;
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BorderRadius, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Container, Icons, Key, ProviderHandle, Row, State, StateView,
    StatefulWidget, Widget,
};
use refractor_text::document::Document;
use refractor_workspace::workspace::Workspace;

use super::status_bar::target_button_colors;
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// Says that the file shown is read-only, and unlocks it when pressed. Keyed by the document.
#[derive(Clone, StatefulWidget)]
pub(super) struct ReadOnlyButton {
    key: Option<Key>,
    document: Rc<Document>,
}

impl ReadOnlyButton {
    pub(super) const LABEL: &'static str = "Read-only";

    pub(super) fn new(document: Rc<Document>) -> Self {
        Self {
            key: Some(Key::from(("read-only", document.id))),
            document,
        }
    }
}

pub(super) struct ReadOnlyButtonState {
    document: Rc<Document>,
    hovered: bool,
}

impl State<ReadOnlyButton> for ReadOnlyButtonState {
    fn create(widget: ReadOnlyButton) -> Self {
        Self {
            document: widget.document,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.document = new.document;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let (_, bg) = target_button_colors(theme, this.hovered);
        let document = Rc::clone(&this.document);
        let enter = this.clone();
        let exit = this.clone();
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            store.update(|space| space.unlock(document.id));
                            // The press was for the file, which is what is typed in next.
                            document.focus.request_focus();
                        }
                    })
                    .child(
                        Container::new()
                            .margin(pad(4, 0, 4, 0))
                            .padding(pad(2, 5, 2, 5))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children([
                                        icon(Icons::LOCK, 12, theme.marker).boxed(),
                                        Text::new(ReadOnlyButton::LABEL)
                                            .text_style(
                                                fonts::ui().font_size(12).color(theme.marker),
                                            )
                                            .boxed(),
                                    ]),
                            ),
                    ),
            )
    }
}
