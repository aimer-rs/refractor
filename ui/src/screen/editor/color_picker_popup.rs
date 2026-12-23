//! The color picker that a press on the square of a line's colors opens, under the square, and the list of the colors of a line that
//! has several, which asks for the one to pick.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use aimer::Color;
use aimer::console::cursor::CursorIcon;
use aimer::input::mouse_region::MouseRegion;
use aimer::modal::{
    AnchorHandle, Bounds, Floating, FloatingAlign, FloatingSide, ModalHandle, OverflowPolicy,
};
use aimer::picker::{ColorPanel, Hsva, Swatch, SwatchId};
use aimer::style::ThemeTokens;
use aimer::svg::SvgDocument;
use aimer::{ContextMenu, ContextMenuItem, ContextMenuShape, Vec2d};

use super::context_menu::style;
use crate::color_squares::{LineColor, PickedColor};
use crate::fonts;
use crate::theme::CodeTheme;

/// What the picker offers after the colors of the file, so that its row is never empty.
const PRESETS: [Color; 9] = [
    Color::Hex(0xEF4444),
    Color::Hex(0xF97316),
    Color::Hex(0xEAB308),
    Color::Hex(0x22C55E),
    Color::Hex(0x06B6D4),
    Color::Hex(0x3B82F6),
    Color::Hex(0xA855F7),
    Color::Hex(0xFFFFFF),
    Color::Hex(0x000000),
];

/// The picker that was opened last, and what it picks, which goes when the picker does.
struct Open {
    handle: ModalHandle,
    picked: Weak<PickedColor>,
}

thread_local! {
    /// The Escape of the editor is a shortcut of the whole window, which is told of the key before a popup is, and so has to find the
    /// picker.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// Closes the picker, if one is open, and gives the text the color back that it had. Says whether one was.
pub fn take_back() -> bool {
    let open = OPEN.take().filter(|open| open.handle.is_showing());
    if let Some(open) = &open {
        if let Some(picked) = open.picked.upgrade() {
            picked.take_back();
        }
        open.handle.dismiss();
    }
    open.is_some()
}

/// Closes the picker and keeps what was picked.
fn keep() {
    if let Some(open) = OPEN.take() {
        open.handle.dismiss();
    }
}

/// Opens the picker for the color of a line whose square was pressed, or asks which one is meant where it has several. `square` is in the
/// coordinates of the window.
pub fn open_for(theme: CodeTheme, colors: Vec<LineColor>, square: Bounds) {
    if let [only] = colors.as_slice() {
        if let Some(picked) = only.pick() {
            open(theme, picked, square);
        }
        return;
    }
    let items: Vec<ContextMenuItem> = colors
        .into_iter()
        .map(|color| {
            ContextMenuItem::new(color.text.clone())
                .icon(chip(color.color).scene().clone())
                .on_select(move || {
                    if let Some(picked) = color.pick() {
                        open(theme, picked, square);
                    }
                })
        })
        .collect();
    let _ = ContextMenu::new()
        .shape(ContextMenuShape::List)
        .style(style(theme))
        .at(Vec2d { x: square.x, y: square.y + square.height + 6.0 })
        .items(items)
        .show();
}

/// A square of `color` for the list of the colors of a line.
fn chip(color: Color) -> SvgDocument {
    let (red, green, blue, alpha) = color.to_rgba();
    let opacity = f32::from(alpha) / 255.0;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="18" height="18" rx="4" fill="#{red:02x}{green:02x}{blue:02x}" fill-opacity="{opacity:.3}" stroke="#808080" stroke-width="1.5"/></svg>"##
    );
    SvgDocument::from_svg(svg.as_bytes()).expect("a square is valid SVG")
}

/// Opens the picker for `picked` beside `square`, which is in the coordinates of the window. What is picked is written in the text as
/// it is; Escape takes it back, and Return or a press outside keeps it.
fn open(theme: CodeTheme, picked: Rc<PickedColor>, square: Bounds) {
    let anchor = AnchorHandle::new();
    anchor.set_bounds(square);
    let open = Rc::downgrade(&picked);
    let (color, notation, offered) = (picked.color(), picked.notation(), picked.offered());
    let panel = ColorPanel::new()
        .color(color)
        .notation(notation)
        .swatches(swatches(offered))
        .text_style(fonts::ui().font_size(12))
        .tokens(tokens(theme))
        .on_change(move |color| picked.set(color))
        .on_submit(keep);
    let handle = Floating::new()
        .anchor(anchor)
        .side(FloatingSide::Bottom)
        .align(FloatingAlign::Start)
        .gap(6.0)
        .overflow(OverflowPolicy::Flip)
        .viewport_margin(8.0)
        // The panel is over the text, whose pointer it would keep.
        .child(MouseRegion::new().cursor(CursorIcon::Default).child(panel))
        .show();
    OPEN.set(Some(Open { handle, picked: open }));
}

/// The colors of the file, and of the presets those that are not among them, up to a full row.
fn swatches(offered: Vec<Color>) -> Vec<Swatch> {
    let mut colors = offered;
    for preset in PRESETS {
        if colors.len() >= PRESETS.len() {
            break;
        }
        if !colors.contains(&preset) {
            colors.push(preset);
        }
    }
    (0..)
        .zip(colors)
        .map(|(id, color)| Swatch::new(SwatchId::new(id), Hsva::from_color(color), false))
        .collect()
}

/// The colors of the picker: those of the other popups, with the pink of the app for what has the focus.
fn tokens(theme: CodeTheme) -> ThemeTokens {
    let mut tokens = ThemeTokens::light();
    tokens.colors.primary = theme.marker;
    tokens.colors.surface = theme.bar;
    tokens.colors.on_surface = theme.text;
    tokens.colors.background = theme.editor.blend(theme.text, 0.06);
    tokens.colors.outline = theme.divider.blend(theme.text, 0.05);
    tokens.shape.small = 5.0;
    tokens.shape.medium = 10.0;
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(colors: Vec<Color>) -> Vec<Color> {
        swatches(colors)
            .iter()
            .map(|swatch| swatch.color().to_color())
            .collect()
    }

    #[test]
    fn a_chip_is_made_of_any_color() {
        for color in [Color::RED, Color::Rgba(1, 2, 3, 0), Color::Gray8(9)] {
            assert_eq!(chip(color).scene().viewport.width, 24.0);
        }
    }

    #[test]
    fn the_colors_of_the_file_are_offered_first_and_presets_fill_the_row() {
        assert_eq!(offered(Vec::new()), PRESETS);
        let some = offered(vec![Color::RED, PRESETS[0]]);
        assert_eq!(some[..3], [Color::RED, PRESETS[0], PRESETS[1]]);
        assert_eq!(some.len(), PRESETS.len());
        let many: Vec<Color> = (0..12).map(Color::Gray8).collect();
        assert_eq!(offered(many.clone()), many);
    }
}
