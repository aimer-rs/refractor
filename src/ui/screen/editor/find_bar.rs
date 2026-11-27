//! Floating in-editor Find bar (`CmdOrCtrl+F`) anchored at the top-right of the editor area.

use std::rc::Rc;

use aimer::animation::{
    AnimatedPaint, AnimationController, AnimationStatus, PaintPresentation, curves,
};
use aimer::canvas::Mat3;
use aimer::decoration::Decoration;
use aimer::events::element::NamedKey;
use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, BoxDecoration, LayoutSpacing, Theme,
};
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Color, Container, Expanded, Icons, Key, Positioned,
    ProviderHandle, Row, SizedBox, Stack, State, StateUpdater, StateView, StatefulWidget, Text,
    Widget, ZeroSizedBox,
};

use super::lsp_badge::{LspBadge, RIGHT as BADGE_RIGHT, TOP as BADGE_TOP};
use refractor_text::find::FindState;
use refractor_workspace::workspace::Workspace;
use crate::ui::components::icon::icon;
use crate::ui::components::pad::pad;
use crate::ui::components::popup::Popup;
use crate::ui::fonts;
use crate::ui::theme::CodeTheme;
use aimer::Center;

/// Distance of the floating Find bar from the top and right edges of the editor area.
pub const TOP: u32 = 10;
pub const RIGHT: u32 = 10;
const BAR_WIDTH: u32 = 330;
const BAR_HEIGHT: u32 = 36;
const FIELD_HEIGHT: u32 = 26;
/// Vertical gap kept between the Find bar and the pushed-down LSP badge.
const BADGE_PUSH_GAP: f32 = 8.0;

/// Computes the compositor presentation that pushes [`LspBadge`] downward while the Find bar opens.
fn badge_push_presentation(progress: f32) -> PaintPresentation {
    let p = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dy = (BAR_HEIGHT as f32 + BADGE_PUSH_GAP) * p;
    PaintPresentation {
        transform: Mat3::translate(0.0, dy),
        ..PaintPresentation::IDENTITY_OPAQUE
    }
}

/// Hosts both [`LspBadge`] and [`FindBar`] over the editor pane, animating the Find bar's scale
/// and opacity on enter/exit while smoothly pushing [`LspBadge`] downward so it is never obscured.
#[derive(Clone, StatefulWidget)]
pub struct FindOverlay {
    key: Option<Key>,
    find: Rc<FindState>,
}

impl FindOverlay {
    pub fn new(find: Rc<FindState>) -> Self {
        Self {
            key: Some(Key::from("editor-find-overlay")),
            find,
        }
    }
}

struct FindOverlayState {
    find: Rc<FindState>,
    controller: AnimationController,
    open: bool,
    mounted: bool,
    updater: Option<StateUpdater<Self>>,
}

impl FindOverlayState {
    fn sync_open(&mut self) {
        let open = self.find.is_open();
        if open == self.open {
            return;
        }
        self.open = open;
        if open {
            self.mounted = true;
            self.controller.forward_from_first_tick();
        } else if self.mounted {
            self.controller.reverse();
        }
    }
}

impl State<FindOverlay> for FindOverlayState {
    fn create(widget: FindOverlay) -> Self {
        let open = widget.find.is_open();
        let controller = AnimationController::new(Popup::ENTER_DURATION, curves::EASE_OUT);
        if open {
            controller.set_value(1.0);
        }
        Self {
            find: widget.find,
            controller,
            open,
            mounted: open,
            updater: None,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.updater = Some(updater.clone());
        self.find
            .on_change(Popup::redraw_watcher(updater, |state| state.sync_open()));
        self.sync_open();
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.find = new.find;
        self.sync_open();
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let find_layer: AnyWidget = if this.mounted {
            let controller = this.controller.clone();
            let dismiss_controller = controller.clone();
            let dismiss_updater = this.updater.clone();
            Positioned::new()
                .top(TOP)
                .right(RIGHT)
                .child(
                    AnimatedPaint::new(controller, FindBar::new(Rc::clone(&this.find)))
                        .geometry_effect(move |progress, size, _origin| {
                            if dismiss_controller.status() == AnimationStatus::Dismissed
                                && let Some(updater) = dismiss_updater.as_ref()
                            {
                                let _ = updater.try_set_state(|state| {
                                    if !state.open {
                                        state.mounted = false;
                                    }
                                });
                            }
                            super::search_layer::overlay_presentation(progress, size, 1.2)
                        }),
                )
                .boxed()
        } else {
            ZeroSizedBox.boxed()
        };

        Stack::new()
            .add_child(
                Positioned::new()
                    .top(BADGE_TOP)
                    .right(BADGE_RIGHT)
                    .child(
                        AnimatedPaint::new(this.controller.clone(), LspBadge)
                            .effect(badge_push_presentation),
                    ),
            )
            .add_child(find_layer)
    }
}

/// Formats the match counter displayed beside the Find input.
fn count_label(query_empty: bool, current: Option<usize>, total: usize) -> Option<String> {
    if query_empty {
        return None;
    }
    if total == 0 {
        return Some("No results".to_owned());
    }
    let idx = current.map_or(1, |i| i + 1);
    Some(format!("{idx}/{total}"))
}

/// Floating Find bar hosted inside [`super::editor_area::EditorArea`].
#[derive(Clone, StatefulWidget)]
pub struct FindBar {
    key: Option<Key>,
    find: Rc<FindState>,
}

impl FindBar {
    pub fn new(find: Rc<FindState>) -> Self {
        Self {
            key: Some(Key::from("editor-find-bar")),
            find,
        }
    }
}

struct FindBarState {
    find: Rc<FindState>,
    changes: u32,
}

impl State<FindBar> for FindBarState {
    fn create(widget: FindBar) -> Self {
        Self {
            find: widget.find,
            changes: 0,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.find
            .on_change(Popup::redraw_watcher(updater, |state| state.changes += 1));
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.find = new.find;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let _changes = this.changes;
        let is_open = this.find.is_open();
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let find = Rc::clone(&this.find);
        let options = find.options();
        let query = find.query();
        let total = find.match_count();
        let current = find.current_index();

        let on_changed = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move |_: String| {
                let doc = store.read().active_document().cloned();
                find.query_changed(doc.as_deref());
            }
        };

        let on_key = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move |key: &NamedKey, modifiers: &aimer::events::element::Modifiers| match key {
                NamedKey::Enter => {
                    if let Some(doc) = store.read().active_document().cloned() {
                        let delta = if modifiers.shift { -1 } else { 1 };
                        find.step(&doc, delta);
                    }
                    true
                }
                NamedKey::Escape => {
                    let doc = store.read().active_document().cloned();
                    find.close(doc.as_deref());
                    true
                }
                _ => false,
            }
        };

        let field = TextField::new()
            .controller(find.controller())
            .focus_node(find.focus())
            .auto_focus(is_open)
            .hint("Find")
            .hint_style(fonts::ui().font_size(13).color(theme.muted))
            .text_style(fonts::ui().font_size(13).color(theme.text))
            .decoration(Color::Transparent)
            .padding(LayoutSpacing::new().left(4).right(4).top(4))
            .on_changed(on_changed)
            .on_key(on_key);

        let mut row_items = vec![
            icon(Icons::SEARCH, 13, theme.muted).boxed(),
            Expanded::new()
                .child(
                    SizedBox::new()
                        .height(FIELD_HEIGHT)
                        .box_child(field),
                )
                .boxed(),
        ];

        if let Some(label) = count_label(query.is_empty(), current, total) {
            let color = if total == 0 {
                theme.warning
            } else {
                theme.muted
            };
            row_items.push(
                Text::new(label)
                    .text_style(fonts::ui().font_size(11).color(color))
                    .boxed(),
            );
        }

        let toggle_case = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move || {
                let doc = store.read().active_document().cloned();
                find.toggle_case_sensitive(doc.as_deref());
            }
        };
        let toggle_word = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move || {
                let doc = store.read().active_document().cloned();
                find.toggle_whole_word(doc.as_deref());
            }
        };
        let prev = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move || {
                if let Some(doc) = store.read().active_document().cloned() {
                    find.step(&doc, -1);
                }
            }
        };
        let next = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move || {
                if let Some(doc) = store.read().active_document().cloned() {
                    find.step(&doc, 1);
                }
            }
        };
        let close = {
            let (find, store) = (Rc::clone(&find), store.clone());
            move || {
                let doc = store.read().active_document().cloned();
                find.close(doc.as_deref());
            }
        };

        let has_matches = total > 0;
        row_items.push(toggle_button("Aa", options.case_sensitive, theme, toggle_case).boxed());
        row_items.push(toggle_button("ab", options.whole_word, theme, toggle_word).boxed());
        row_items.push(icon_button(Icons::CHEVRON_UP, has_matches, theme, prev).boxed());
        row_items.push(icon_button(Icons::CHEVRON_DOWN, has_matches, theme, next).boxed());
        row_items.push(icon_button(Icons::X, true, theme, close).boxed());

        Container::new()
            .width(BAR_WIDTH)
            .height(BAR_HEIGHT)
            .padding(pad(6, 8, 6, 10))
            .decoration(
                BoxDecoration::new()
                    .background_color(theme.bar)
                    .border_radius(8.0)
                    .border(BoxBorder::all(
                        BorderSlice::new()
                            .color(theme.divider.blend(theme.text, 0.1))
                            .style(BorderStyle::Solid)
                            .stroke(1.0),
                    )),
            )
            .child(
                Row::new()
                    .vertical_alignment(BoxAlignment::Center)
                    .gaps(LayoutSpacing::all(1))
                    .children(row_items),
            )
    }
}

fn toggle_button(
    label: &'static str,
    active: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let (fg, bg) = if active {
                (theme.marker, theme.marker.with_alpha(0.22))
            } else if state.is_hovered {
                (theme.text, theme.hover)
            } else {
                (theme.muted, Color::Transparent)
            };
            Container::new()
                .padding(pad(3, 5, 3, 5))
                .decoration([BorderRadius::all(4).notype(), bg.notype()])
                .child(
                    Center::new()
                        .child(Text::new(label).text_style(fonts::ui().font_size(12).color(fg))),
                )
        })
}

fn icon_button(
    glyph: &'static aimer::StaticSvg,
    enabled: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    let mut button = Button::new().no_decor();
    if enabled {
        button = button.on_press(on_press);
    }
    button.build(move |state| {
        let (fg, bg) = if !enabled {
            (theme.muted.with_alpha(0.4), Color::Transparent)
        } else if state.is_hovered {
            (theme.text, theme.hover)
        } else {
            (theme.muted, Color::Transparent)
        };
        Container::new()
            .padding(pad(4, 4, 4, 4))
            .decoration([BorderRadius::all(4).notype(), bg.notype()])
            .child(Center::new().child(icon(glyph, 14, fg)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_label_formats_empty_none_and_one_based_index() {
        assert_eq!(count_label(true, None, 0), None);
        assert_eq!(count_label(false, None, 0).as_deref(), Some("No results"));
        assert_eq!(count_label(false, Some(0), 5).as_deref(), Some("1/5"));
        assert_eq!(count_label(false, Some(4), 5).as_deref(), Some("5/5"));
    }

    #[test]
    fn badge_push_presentation_translates_badge_downward_and_clamps_progress() {
        let closed = badge_push_presentation(0.0);
        assert_eq!(closed.transform, Mat3::translate(0.0, 0.0));
        assert_eq!(closed.opacity, 1.0);

        let open = badge_push_presentation(1.0);
        assert_eq!(
            open.transform,
            Mat3::translate(0.0, BAR_HEIGHT as f32 + BADGE_PUSH_GAP)
        );

        let invalid = badge_push_presentation(f32::NAN);
        assert_eq!(invalid.transform, Mat3::translate(0.0, 0.0));
    }
}
