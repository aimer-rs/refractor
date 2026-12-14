use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::decoration::Decoration;
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BorderRadius, LayoutSpacing, Theme};
use aimer::{
    BoxAlignment, BuildContext, Color, Container, Icons, Key, ProviderContext, ProviderHandle, Row, State, StateView,
    StatefulWidget, Widget,
};
use aimer::text::Text;
use refractor_workspace::workspace::Workspace;

/// The button in the status bar for an SVG file that shows the picture beside the text, or takes it away. It is lit while the picture
/// is shown. Keyed by the document.
#[derive(Clone, StatefulWidget)]
pub struct SvgToggle {
    key: Option<Key>,
    id: u64,
    open: bool,
}

impl SvgToggle {
    pub fn new(id: u64, open: bool) -> Self {
        Self {
            key: Some(Key::from(("svg-toggle", id))),
            id,
            open,
        }
    }
}

struct SvgToggleState {
    id: u64,
    open: bool,
    hovered: bool,
}

impl State<SvgToggle> for SvgToggleState {
    fn create(widget: SvgToggle) -> Self {
        Self {
            id: widget.id,
            open: widget.open,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.open = new.open;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let id = this.id;
        let (fg, bg) = if this.open {
            (theme.marker, theme.marker.with_alpha(0.16))
        } else if this.hovered {
            (theme.muted, theme.hover.with_alpha(0.05))
        } else {
            (theme.muted, Color::Transparent)
        };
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
                            store.update(|space| space.toggle_svg_preview(id));
                        }
                    })
                    .child(
                        Container::new()
                            .padding(pad(1, 6, 1, 6))
                            .decoration([BorderRadius::all(4).notype(), bg.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(4))
                                    .children([
                                        icon(Icons::COLUMNS_2, 12, fg).boxed(),
                                        Text::new("Preview")
                                            .text_style(fonts::ui().font_size(11).color(fg))
                                            .boxed(),
                                    ]),
                            ),
                    ),
            )
    }
}
