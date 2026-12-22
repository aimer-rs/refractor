//! A stash in the Stashes section of the Git panel: what it says, and Apply, Pop and Drop, icons
//! with tooltips that show beside it while the pointer is on it (or once it is tapped, on a screen
//! with no pointer), and in its right-click menu.
//!
//! The panel draws the tooltips, over its rows: a row only says which icon the pointer is on, and
//! where that icon is.
//!
//! Dropping a stash loses its changes, so Drop asks first: the row then offers Drop, which drops it,
//! and Cancel.

use std::rc::Rc;

use aimer::events::pointer::PointerButton;
use aimer::input::button::Button;
use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::style::{
    BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, TextOverflow, Theme,
};
use aimer::text::Text;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Center, Color, Container, ContextMenu, ContextMenuItem,
    ContextMenuShape, Dimension, Expanded, FontWeight, Icons, Key, Row as Line, State, StateView,
    StatefulWidget, Vec2d, Widget, list,
};

use refractor_git::StashEntry;

use super::context_menu;
use super::git_stash::{StashAction, StashTitle};
use super::tree_view::{chevron_spacer, row_shell};
use crate::components::frame_watch::{Frame, FrameWatch};
use crate::components::icon::icon;
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// The tooltip of a stash row's action, while the pointer is on its icon: which action, and where
/// the icon was drawn in the window (its top-left and bottom-right corners).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StashTip {
    pub action: StashAction,
    pub icon: (Vec2d, Vec2d),
}

impl StashTip {
    /// The gap between the icon and its tooltip.
    const GAP: f32 = 4.0;
    /// How far the tooltip keeps from the edges of the panel.
    const MARGIN: f32 = 4.0;

    /// Where the tooltip's top-left corner goes in `panel` (its corners in the window), for a tooltip
    /// `size` wide and tall: under the icon, its right edge at the icon's, as the icons are at the
    /// row's end; inside the panel; and above the icon when the panel has no room below it.
    pub(super) fn place(self, panel: (Vec2d, Vec2d), size: (f32, f32)) -> (f32, f32) {
        let (start, end) = self.icon;
        let (width, height) = size;
        let panel_width = panel.1.x - panel.0.x;
        let panel_height = panel.1.y - panel.0.y;
        let right_most = (panel_width - Self::MARGIN - width).max(Self::MARGIN);
        let left = (end.x - panel.0.x - width).clamp(Self::MARGIN, right_most);
        let below = end.y - panel.0.y + Self::GAP;
        let top = if below + height > panel_height - Self::MARGIN {
            start.y - panel.0.y - Self::GAP - height
        } else {
            below
        };
        (left, top)
    }
}

/// A stash of the list, what to do when one of its actions is chosen, and whom to tell which
/// action's tooltip to show.
#[derive(Clone, StatefulWidget)]
pub(super) struct GitStashRow {
    key: Option<Key>,
    stash: StashEntry,
    on_action: Rc<dyn Fn(StashAction, StashEntry)>,
    on_tip: Rc<dyn Fn(Option<StashTip>)>,
}

impl GitStashRow {
    const PILL_HEIGHT: u32 = 18;

    pub(super) fn new(
        stash: StashEntry,
        on_action: Rc<dyn Fn(StashAction, StashEntry)>,
        on_tip: Rc<dyn Fn(Option<StashTip>)>,
    ) -> Self {
        // By its commit: its place in the list moves as stashes are made and dropped.
        let key = Some(Key::from(format!("stash:{}", stash.id)));
        Self {
            key,
            stash,
            on_action,
            on_tip,
        }
    }
}

struct GitStashRowState {
    stash: StashEntry,
    on_action: Rc<dyn Fn(StashAction, StashEntry)>,
    on_tip: Rc<dyn Fn(Option<StashTip>)>,
    hovered: bool,
    /// Tapped, which shows its actions where there is no pointer to hover it.
    revealed: bool,
    /// Drop was asked for, and waits to be confirmed.
    confirming: bool,
}

impl State<GitStashRow> for GitStashRowState {
    fn create(widget: GitStashRow) -> Self {
        Self {
            stash: widget.stash,
            on_action: widget.on_action,
            on_tip: widget.on_tip,
            hovered: false,
            revealed: false,
            confirming: false,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.stash = new.stash;
        self.on_action = new.on_action;
        self.on_tip = new.on_tip;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let StashTitle { title, branch } = StashTitle::of(&this.stash.message);

        let act = {
            let (on_action, stash) = (Rc::clone(&this.on_action), this.stash.clone());
            let act: Rc<dyn Fn(StashAction)> =
                Rc::new(move |action| on_action(action, stash.clone()));
            act
        };
        let ask_to_drop: Rc<dyn Fn()> =
            Rc::new(move || this.set_state(|state| state.confirming = true));

        let actions: Vec<AnyWidget> = if !(this.hovered || this.revealed || this.confirming) {
            Vec::new()
        } else if this.confirming {
            let drop = Rc::clone(&act);
            vec![
                pill(
                    "Cancel",
                    theme.text,
                    Color::Transparent,
                    theme.hover,
                    Some(theme.divider),
                    move || this.set_state(|state| state.confirming = false),
                )
                .boxed(),
                pill(
                    "Drop",
                    Color::WHITE,
                    theme.error_line,
                    theme.error_line.darken(0.12),
                    None,
                    move || {
                        this.set_state(|state| state.confirming = false);
                        drop(StashAction::Drop);
                    },
                )
                .boxed(),
            ]
        } else {
            let (apply, pop, ask) = (Rc::clone(&act), Rc::clone(&act), Rc::clone(&ask_to_drop));
            let tip = &this.on_tip;
            vec![
                icon_action(StashAction::Apply, theme.text, theme, tip, move || {
                    apply(StashAction::Apply)
                }),
                icon_action(StashAction::Pop, theme.text, theme, tip, move || {
                    pop(StashAction::Pop)
                }),
                icon_action(StashAction::Drop, theme.error_line, theme, tip, move || {
                    ask()
                }),
            ]
        };

        let mut said: Vec<AnyWidget> = vec![
            Text::new(title)
                .text_style(
                    fonts::ui()
                        .font_size(13)
                        .color(theme.text)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .boxed(),
        ];
        if let Some(branch) = branch {
            said.push(
                Text::new(branch)
                    .text_style(
                        fonts::ui()
                            .font_size(11)
                            .color(theme.muted)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .boxed(),
            );
        }
        let mut items: Vec<AnyWidget> = list![
            chevron_spacer(),
            icon(Icons::ARCHIVE, 14, theme.muted),
            Expanded::new().child(
                Container::new()
                    .width(Dimension::Percent(100.0))
                    .child(
                        Line::new()
                            .vertical_alignment(BoxAlignment::Center)
                            .gaps(LayoutSpacing::all(6))
                            .children(said),
                    ),
            ),
        ];
        items.extend(actions);
        let content = Line::new()
            .vertical_alignment(BoxAlignment::Center)
            .gaps(LayoutSpacing::all(6))
            .children(items);

        let background = if this.hovered || this.confirming {
            theme.hover
        } else {
            Color::Transparent
        };
        let menu_act = Rc::clone(&act);
        let left = Rc::clone(&this.on_tip);
        MouseRegion::new()
            .on_hover_enter(move || this.set_state(|state| state.hovered = true))
            .on_hover_exit(move || {
                // Its icons go with the hover, and a tooltip must not outlive its icon.
                left(None);
                this.set_state(|state| state.hovered = false);
            })
            .child(
                GestureDetector::new()
                    .on_gesture(move |event: GestureEvent| match event {
                        GestureEvent::TapDown { pointer }
                            if pointer.button == PointerButton::Secondary =>
                        {
                            show_menu(
                                theme,
                                pointer.pos,
                                Rc::clone(&menu_act),
                                Rc::clone(&ask_to_drop),
                            );
                        }
                        GestureEvent::Tap { pointer }
                            if pointer.button == PointerButton::Primary =>
                        {
                            this.set_state(|state| state.revealed = !state.revealed);
                        }
                        _ => {}
                    })
                    .child(row_shell(0, background, &theme, content).boxed()),
            )
    }
}

/// The stash's right-click menu: Apply, Pop, and Drop, which asks first as the row's button does.
fn show_menu(
    theme: CodeTheme,
    at: aimer::Vec2d,
    act: Rc<dyn Fn(StashAction)>,
    ask_to_drop: Rc<dyn Fn()>,
) {
    let (apply, pop) = (Rc::clone(&act), act);
    let items = vec![
        ContextMenuItem::new(StashAction::Apply.label())
            .on_select(move || apply(StashAction::Apply)),
        ContextMenuItem::new(StashAction::Pop.label()).on_select(move || pop(StashAction::Pop)),
        ContextMenuItem::new("Drop\u{2026}")
            .separated()
            .on_select(move || ask_to_drop()),
    ];
    let _ = ContextMenu::new()
        .shape(ContextMenuShape::List)
        .style(context_menu::style(theme))
        .at(at)
        .items(items)
        .show();
}

/// The icon of `action`, `hovered` in that color: it tells `on_tip` while the pointer is on it,
/// with where it is, and runs `on_press` when pressed.
fn icon_action(
    action: StashAction,
    hovered: Color,
    theme: CodeTheme,
    on_tip: &Rc<dyn Fn(Option<StashTip>)>,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    let glyph = match action {
        // A copy is put back, and the stash kept.
        StashAction::Apply => Icons::CLIPBOARD_PASTE,
        // Taken out of the box.
        StashAction::Pop => Icons::ARCHIVE_RESTORE,
        StashAction::Drop => Icons::TRASH,
    };
    let frame: Frame = Rc::default();
    let (enter, exit, pressed) = (Rc::clone(on_tip), Rc::clone(on_tip), Rc::clone(on_tip));
    let at = Rc::clone(&frame);
    MouseRegion::new()
        .on_hover_enter(move || {
            if let Some(icon) = at.get() {
                enter(Some(StashTip { action, icon }));
            }
        })
        .on_hover_exit(move || exit(None))
        .child(FrameWatch::new(
            frame,
            Button::new()
                .no_decor()
                .on_press(move || {
                    pressed(None);
                    on_press();
                })
                .build(move |state| {
                    let (fg, bg) = if state.is_hovered {
                        (hovered, theme.marker.with_alpha(0.2))
                    } else {
                        (theme.muted, Color::Transparent)
                    };
                    Container::new()
                        .padding(LayoutSpacing::all(3))
                        .decoration(
                            BoxDecoration::new()
                                .background_color(bg)
                                .border_radius(4),
                        )
                        .child(icon(glyph, 14, fg))
                }),
        ))
        .boxed()
}

/// A small button with a word on it, as the row's confirmation of Drop is.
fn pill(
    label: &'static str,
    text: Color,
    fill: Color,
    hover_fill: Color,
    border: Option<Color>,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let mut decoration = BoxDecoration::new()
                .background_color(if state.is_hovered { hover_fill } else { fill })
                .border_radius(4);
            if let Some(color) = border {
                decoration = decoration.border(BoxBorder::all(
                    BorderSlice::new()
                        .color(color)
                        .style(BorderStyle::Solid)
                        .stroke(1.0),
                ));
            }
            Container::new()
                .height(GitStashRow::PILL_HEIGHT)
                .padding(pad(0, 6, 0, 6))
                .decoration(decoration)
                .child(
                    Center::new().child(
                        Text::new(label).text_style(
                            fonts::ui()
                                .font_size(11)
                                .color(text)
                                .font_weight(FontWeight::Bold),
                        ),
                    ),
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Vec2d {
        Vec2d { x, y }
    }

    /// The panel at (10, 40), 300 wide and 400 tall; a tooltip 120 by 24.
    const PANEL: ((f32, f32), (f32, f32)) = ((10.0, 40.0), (310.0, 440.0));
    const SIZE: (f32, f32) = (120.0, 24.0);

    fn place(icon: ((f32, f32), (f32, f32))) -> (f32, f32) {
        let tip = StashTip {
            action: StashAction::Pop,
            icon: (at(icon.0.0, icon.0.1), at(icon.1.0, icon.1.1)),
        };
        tip.place((at(PANEL.0.0, PANEL.0.1), at(PANEL.1.0, PANEL.1.1)), SIZE)
    }

    #[test]
    fn a_tooltip_is_under_its_icon_and_ends_where_the_icon_does() {
        // The icon at 260..280 across and 100..120 down in the window: 250..270 and 60..80 in the panel.
        assert_eq!(
            place(((260.0, 100.0), (280.0, 120.0))),
            (270.0 - 120.0, 80.0 + 4.0)
        );
    }

    #[test]
    fn a_tooltip_stays_inside_the_panel() {
        // Its right edge at the icon's would put its left edge past the panel's.
        assert_eq!(place(((40.0, 100.0), (60.0, 120.0))).0, 4.0);
        // An icon past the panel's right edge (scrolled, or a panel narrower than the row).
        assert_eq!(
            place(((330.0, 100.0), (350.0, 120.0))).0,
            300.0 - 4.0 - 120.0
        );
    }

    #[test]
    fn a_tooltip_goes_above_its_icon_when_there_is_no_room_below() {
        // The icon's bottom at 420 in the window, 380 in the panel: 380 + 4 + 24 is past 400 - 4.
        assert_eq!(
            place(((260.0, 400.0), (280.0, 420.0))).1,
            360.0 - 4.0 - 24.0
        );
    }
}
