use crate::components::badge::{Badge, Glyph};
use crate::components::icon::material;
use crate::components::pad::pad;
use crate::file_icons::file_icon;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::decoration::Decoration;
use aimer::events::pointer::PointerButton;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BorderRadius, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Container, Key, Row, State, StateView, StatefulWidget, Widget,
};
use std::rc::Rc;

/// What a crumb says besides its text: the picture of a file, or the badge of the kind of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    /// The icon of the file with this name.
    File,
    /// The badge of the kind of an item, as the menu of completions draws it.
    Kind(Glyph),
}

/// One step of the breadcrumb: a folder, the file, or an item of the file. It is lit under the pointer, and a click on it goes
/// where it says.
#[derive(Clone, StatefulWidget)]
pub struct Crumb {
    key: Option<Key>,
    text: String,
    mark: Mark,
    /// Whether it is drawn quietly, as the folders above the file are.
    quiet: bool,
    go: Rc<dyn Fn()>,
}

impl Crumb {
    /// How tall the text is, how big the icon of a file is, and how wide the room is round a crumb's content on each side.
    /// [`Crumb::width`] adds up to what [`build`](State::build) draws, so that the breadcrumb can tell how much of it fits.
    pub const TEXT_SIZE: u32 = 12;
    pub const ICON: u32 = 14;
    pub const PAD: f32 = 5.0;
    /// How tall a crumb is: less than the bar, so the light under the pointer is a button and not a column.
    pub const HEIGHT: u32 = 16;
    /// The space between the parts of a crumb.
    pub const GAP: f32 = 4.0;

    pub fn new(
        key: impl Into<Key>,
        text: String,
        mark: Mark,
        quiet: bool,
        go: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            key: Some(key.into()),
            text,
            mark,
            quiet,
            go,
        }
    }

    /// How wide a crumb is, given how wide its `text` is.
    pub fn width(mark: Mark, text: f32) -> f32 {
        let mark = match mark {
            Mark::None => 0.0,
            Mark::File => Self::ICON as f32 + Self::GAP,
            Mark::Kind(_) => Badge::SIZE as f32 + Self::GAP,
        };
        2.0 * Self::PAD + mark + text
    }
}

struct CrumbState {
    text: String,
    mark: Mark,
    quiet: bool,
    go: Rc<dyn Fn()>,
    hovered: bool,
}

impl State<Crumb> for CrumbState {
    fn create(widget: Crumb) -> Self {
        Self {
            text: widget.text,
            mark: widget.mark,
            quiet: widget.quiet,
            go: widget.go,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.text = new.text;
        self.mark = new.mark;
        self.quiet = new.quiet;
        self.go = new.go;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let color = if this.hovered || !this.quiet {
            theme.text
        } else {
            theme.muted
        };
        let background = if this.hovered {
            theme.hover.with_alpha(0.08)
        } else {
            aimer::Color::Transparent
        };
        let mut parts = Vec::new();
        match this.mark {
            Mark::None => {}
            Mark::File => parts.push(material(file_icon(&this.text), Crumb::ICON).boxed()),
            Mark::Kind(glyph) => parts.push(Badge::new(glyph).boxed()),
        }
        parts.push(
            Text::new(this.text.clone())
                .text_style(
                    fonts::ui()
                        .font_size(Crumb::TEXT_SIZE)
                        .color(color),
                )
                .boxed(),
        );
        let (enter, exit, go) = (this.clone(), this.clone(), Rc::clone(&this.go));
        MouseRegion::new()
            .on_hover_enter(move || enter.set_state(|state| state.hovered = true))
            .on_hover_exit(move || exit.set_state(|state| state.hovered = false))
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| {
                        if let GestureEvent::Tap { pointer } = event
                            && pointer.button == PointerButton::Primary
                        {
                            go();
                        }
                    })
                    .child(
                        Container::new()
                            .height(Crumb::HEIGHT)
                            .padding(pad(0, Crumb::PAD as u32, 0, Crumb::PAD as u32))
                            .decoration([BorderRadius::all(4).notype(), background.notype()])
                            .child(
                                Row::new()
                                    .vertical_alignment(BoxAlignment::Center)
                                    .gaps(LayoutSpacing::all(Crumb::GAP as u32))
                                    .children(parts),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_lsp::ItemKind;

    #[test]
    fn a_crumb_is_as_wide_as_its_text_and_what_marks_it_and_the_room_round_it() {
        let room = 2.0 * Crumb::PAD;
        assert_eq!(Crumb::width(Mark::None, 30.0), room + 30.0);
        assert_eq!(
            Crumb::width(Mark::File, 30.0),
            room + 30.0 + Crumb::ICON as f32 + Crumb::GAP
        );
        assert_eq!(
            Crumb::width(Mark::Kind(Glyph::of(ItemKind::Function)), 30.0),
            room + 30.0 + Badge::SIZE as f32 + Crumb::GAP
        );
    }
}
