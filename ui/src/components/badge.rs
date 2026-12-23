//! The small badge that tells what kind a thing of the code is: a glyph in the color of the kind, on a fainter fill of it, in an edge
//! of it. The menu of completions and the search draw the same, so that a function is the same green mark in both.

use super::icon::icon;
use crate::fonts;
use aimer::style::{BorderSlice, BorderStyle, BoxBorder, BoxDecoration, TextAlign, TextStyle};
use aimer::text::Text;
use aimer::{BuildContext, Center, Color, Container, Icons, StatelessWidget, Widget};
use refractor_lsp::ItemKind;

/// The colors the badges of the kinds of items are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    Pink,
    Green,
    Purple,
    Orange,
    Blue,
    Amber,
    Teal,
    Gray,
    Red,
}

impl Hue {
    /// The color of the glyph and, fainter, of the edge and the fill of the badge.
    pub fn color(self) -> Color {
        match self {
            Self::Pink => Color::Rgb(240, 100, 178),
            Self::Green => Color::Rgb(104, 200, 150),
            Self::Purple => Color::Rgb(150, 124, 244),
            Self::Orange => Color::Rgb(250, 128, 92),
            Self::Blue => Color::Rgb(112, 150, 246),
            Self::Amber => Color::Rgb(238, 168, 72),
            Self::Teal => Color::Rgb(88, 196, 210),
            Self::Gray => Color::Rgb(156, 152, 176),
            Self::Red => Color::Rgb(242, 78, 78),
        }
    }
}

/// What a badge says of an item: the glyph in it, its color, and the kind in words for a row that has no detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub text: &'static str,
    pub hue: Hue,
    pub name: &'static str,
}

impl Glyph {
    /// The name of an element of HTML, whose badge has the icon of a tag in place of these letters.
    pub const TAG: Self = Self::new("<>", Hue::Pink, "tag");

    /// The glyph of an item of `kind`, which is what the menu of completions and the search both give it.
    pub fn of(kind: ItemKind) -> Self {
        let glyph = Self::new;
        match kind {
            ItemKind::Function => glyph("fn", Hue::Green, "function"),
            ItemKind::Method => glyph("fn", Hue::Green, "method"),
            ItemKind::Constructor => glyph("fn", Hue::Green, "constructor"),
            ItemKind::Field => glyph("p", Hue::Teal, "field"),
            ItemKind::Property => glyph("p", Hue::Teal, "property"),
            ItemKind::Attribute => glyph("a", Hue::Teal, "attribute"),
            ItemKind::StyleClass => glyph(".", Hue::Amber, "class"),
            ItemKind::StyleId => glyph("#", Hue::Purple, "id"),
            ItemKind::Tag => Self::TAG,
            ItemKind::Variable | ItemKind::Value => glyph("v", Hue::Teal, "variable"),
            ItemKind::Class | ItemKind::Struct => glyph("S", Hue::Pink, "struct"),
            ItemKind::Interface => glyph("T", Hue::Purple, "trait"),
            ItemKind::Module => glyph("M", Hue::Blue, "module"),
            ItemKind::Folder => glyph("/", Hue::Amber, "folder"),
            ItemKind::File => glyph("f", Hue::Gray, "file"),
            ItemKind::Enum => glyph("E", Hue::Amber, "enum"),
            ItemKind::EnumMember => glyph("e", Hue::Amber, "variant"),
            ItemKind::Constant => glyph("C", Hue::Blue, "constant"),
            ItemKind::Keyword => glyph("k", Hue::Gray, "keyword"),
            ItemKind::Snippet => glyph("s", Hue::Gray, "snippet"),
            ItemKind::Crate | ItemKind::LocalCrate => glyph("c", Hue::Red, "crate"),
            ItemKind::TypeParameter => glyph("T", Hue::Purple, "type parameter"),
            ItemKind::Unit
            | ItemKind::Event
            | ItemKind::Operator
            | ItemKind::Reference
            | ItemKind::Color
            | ItemKind::Text
            | ItemKind::Other => glyph("\u{b7}", Hue::Gray, ""),
        }
    }

    pub const fn new(text: &'static str, hue: Hue, name: &'static str) -> Self {
        Self { text, hue, name }
    }
}

/// The badge for a [`Glyph`].
#[derive(Clone, StatelessWidget)]
pub struct Badge {
    glyph: Glyph,
}

impl Badge {
    /// The side of the badge, in logical pixels.
    pub const SIZE: u32 = 14;
    /// The side of the icon in a badge that has one.
    const ICON_SIZE: u32 = 10;

    pub fn new(glyph: Glyph) -> Self {
        Self { glyph }
    }
}

impl StatelessWidget for Badge {
    fn build(&self, _ctx: &BuildContext) -> impl Widget {
        let glyph = self.glyph;
        let color = glyph.hue.color();
        Container::new()
            .width(Self::SIZE)
            .height(Self::SIZE)
            .decoration(
                BoxDecoration::new()
                    .background_color(color.with_alpha(0.08))
                    .border_radius(2)
                    .border(BoxBorder::all(
                        BorderSlice::new()
                            .color(color.with_alpha(0.75))
                            .style(BorderStyle::Solid)
                            .stroke(1.0),
                    )),
            )
            .child(Center::new().box_child(if glyph == Glyph::TAG {
                icon(Icons::TAG, Self::ICON_SIZE, color).boxed()
            } else {
                Text::new(glyph.text)
                    .text_align(TextAlign::MidCenter)
                    .text_style(
                        TextStyle::new()
                            .font_family(fonts::ui_family())
                            .font_size(if glyph.text.len() > 1 { 8 } else { 10 })
                            .font_weight(aimer::FontWeight::Bold)
                            .color(color),
                    )
                    .boxed()
            }))
    }
}

#[cfg(test)]
mod crate_tests {
    use super::*;

    #[test]
    fn an_element_of_html_is_called_a_tag() {
        assert_eq!(Glyph::of(ItemKind::Tag), Glyph::TAG);
        assert_eq!(Glyph::TAG.name, "tag");
    }

    #[test]
    fn what_a_page_and_a_sheet_have_is_called_what_it_is() {
        for (kind, name) in [
            (ItemKind::Property, "property"),
            (ItemKind::Attribute, "attribute"),
            (ItemKind::StyleClass, "class"),
            (ItemKind::StyleId, "id"),
            (ItemKind::Field, "field"),
        ] {
            assert_eq!(Glyph::of(kind).name, name);
        }
    }

    #[test]
    fn a_crate_has_a_red_c() {
        for kind in [ItemKind::Crate, ItemKind::LocalCrate] {
            assert_eq!(Glyph::of(kind), Glyph::new("c", Hue::Red, "crate"));
        }
    }
}
