//! The header of a section of the Git panel (Conflicts, Changes, Stashes): a chevron that opens and
//! closes it, its name and count, and for Changes the box that selects all of them.

use std::rc::Rc;

use aimer::input::button::Button;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{BoxDecoration, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Color, Container, Dimension, Expanded, FontWeight,
    Icons, Key, Row, State, StateView, StatefulWidget, Widget,
};

use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// What the select-all box of a header shows, and what pressing it does.
#[derive(Clone)]
pub(super) struct HeaderCheck {
    pub all: bool,
    pub on_press: Rc<dyn Fn()>,
}

/// A section's header, which opens and closes the section when pressed.
#[derive(Clone, StatefulWidget)]
pub(super) struct GitSectionHeader {
    key: Option<Key>,
    title: String,
    open: bool,
    on_toggle: Rc<dyn Fn()>,
    check: Option<HeaderCheck>,
}

impl GitSectionHeader {
    /// `title` is shown as it is, its count included; `key` tells the sections apart.
    pub(super) fn new(
        key: &'static str,
        title: String,
        open: bool,
        on_toggle: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            key: Some(Key::from(key)),
            title,
            open,
            on_toggle,
            check: None,
        }
    }

    /// Gives the header the box that selects all of its section.
    pub(super) fn check(mut self, check: HeaderCheck) -> Self {
        self.check = Some(check);
        self
    }
}

struct GitSectionHeaderState {
    title: String,
    open: bool,
    on_toggle: Rc<dyn Fn()>,
    check: Option<HeaderCheck>,
    hovered: bool,
}

impl State<GitSectionHeader> for GitSectionHeaderState {
    fn create(widget: GitSectionHeader) -> Self {
        Self {
            title: widget.title,
            open: widget.open,
            on_toggle: widget.on_toggle,
            check: widget.check,
            hovered: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.title = new.title;
        self.open = new.open;
        self.on_toggle = new.on_toggle;
        self.check = new.check;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let label_style = fonts::ui()
            .font_size(11)
            .color(theme.muted)
            .font_weight(FontWeight::Bold);

        let toggle = Rc::clone(&this.on_toggle);
        let chevron = if this.open {
            Icons::CHEVRON_DOWN
        } else {
            Icons::CHEVRON_RIGHT
        };
        let mut items: Vec<AnyWidget> = Vec::with_capacity(3);
        // The box comes first: it heads the column of those of the rows.
        if let Some(check) = &this.check {
            let (all, on_press) = (check.all, Rc::clone(&check.on_press));
            items.push(
                Button::new()
                    .no_decor()
                    .on_press(move || on_press())
                    .build(move |_| {
                        icon(
                            if all {
                                Icons::SQUARE_CHECK
                            } else {
                                Icons::SQUARE
                            },
                            15,
                            if all { theme.marker } else { theme.muted },
                        )
                    })
                    .boxed(),
            );
        }
        items.push(
            Button::new()
                .no_decor()
                .on_press(move || toggle())
                .build(move |_| icon(chevron, 14, theme.muted))
                .boxed(),
        );
        let toggle = Rc::clone(&this.on_toggle);
        let title = this.title.clone();
        items.push(
            Expanded::new()
                .child(
                    Button::new()
                        .no_decor()
                        .on_press(move || toggle())
                        .build(move |_| {
                            Container::new()
                                .width(Dimension::Percent(100.0))
                                .child(Text::new(title.clone()).text_style(label_style.clone()))
                        }),
                )
                .boxed(),
        );

        let background = if this.hovered {
            theme.hover
        } else {
            Color::Transparent
        };
        MouseRegion::new()
            .on_hover_enter(move || this.set_state(|state| state.hovered = true))
            .on_hover_exit(move || this.set_state(|state| state.hovered = false))
            .child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .padding(pad(4, 10, 4, 8))
                    .decoration(BoxDecoration::new().background_color(background))
                    .child(
                        Row::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(6))
                            .children(items),
                    ),
            )
    }
}
