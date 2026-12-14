//! How markdown looks in the editor, for `.md` files and for the doc comments of Rust: a
//! [`MarkdownTheme`] for the framework's live preview, which does the reading and renders what the
//! cursor is not on.

use std::path::Path;
use std::rc::Rc;

use aimer::input::input::SpanStyle;
use aimer::markdown::{MarkdownLivePreview, MarkdownTheme, MarkdownViewer};
use aimer::style::{FontWeight, LayoutSpacing, TextDecoration, TextStyle};
use aimer::{AnyWidget, Color, Container, Scrollable, Widget};

use crate::doc_comments::DocLink;
use crate::fonts;
use refractor_base::settings::ThemeMode;

/// The size of the text the markdown is set in, which is the size of code.
pub const BODY_SIZE: u32 = 13;
/// Heading sizes for `#` to `######`: a step above the code, not the poster sizes of a note.
const HEADING_SIZES: [u32; 6] = [22, 19, 17, 15, 14, 14];
/// The corner radius in logical pixels of the background of inline code, which makes it read as a chip.
const INLINE_CODE_RADIUS: f32 = 4.0;
/// The size of inline code in a doc comment: a step under the prose, so a name in a sentence does not shout.
const INLINE_CODE_SIZE: u32 = 12;
/// How much of the height of inline code's background is trimmed at the top and at the bottom, in logical pixels: the
/// background is as tall as the font, which is close to the whole line, and trimmed it sits on the glyphs.
const INLINE_CODE_INSET: f32 = 2.0;
/// How far the background of inline code reaches beyond its glyphs at the left and at the right, in logical pixels: it is as wide as
/// the glyphs, which leaves them against its edge, and a chip with a little room round the name reads easier. It is a picture only,
/// and takes room from the spaces beside the chip, which is why it is less than half of one.
const INLINE_CODE_OUTSET: f32 = 2.0;
/// How opaque the pink behind inline code in a doc comment is: enough to read as a chip, little enough for the text on it.
const INLINE_CODE_TINT: f32 = 0.12;

/// The colors of the markdown in one mode of the theme.
#[derive(Clone, Copy)]
struct Colors {
    text: Color,
    muted: Color,
    link: Color,
    accent: Color,
    /// The color of a rendered doc comment: a muted pink-grey, which reads as prose set apart from the
    /// code and not as a comment, and sits with the pink of the theme without competing with it.
    doc: Color,
    /// The color of a link in a rendered doc comment: the prose a step on, brighter on the dark page and darker, which is
    /// more contrast, on the light one. The same muted pink-grey, so that a link is not a color of its own; it is underlined
    /// only under the pointer.
    doc_link: Color,
    /// The color of that link under the pointer: one step more.
    doc_link_hover: Color,
    code_background: Color,
    /// The pink of the app, which is `marker` of the editor's theme: a test in the `ui` crate holds the two together.
    marker: Color,
    keyword: Color,
    string: Color,
    number: Color,
    rule: Color,
}

impl Colors {
    const DARK: Self = Self {
        text: Color::Rgba(232, 230, 240, 255),
        muted: Color::Rgba(138, 136, 154, 255),
        link: Color::Rgba(84, 205, 236, 255),
        accent: Color::Rgb(141, 5, 87),
        doc: Color::Rgba(178, 150, 164, 255),
        doc_link: Color::Rgb(212, 190, 201),
        doc_link_hover: Color::Rgb(232, 214, 224),
        code_background: Color::Rgba(255, 255, 255, 1),
        marker: Color::Rgb(255, 92, 150),
        keyword: Color::Rgba(255, 123, 114, 255),
        string: Color::Rgba(165, 214, 255, 255),
        number: Color::Rgba(121, 192, 255, 255),
        rule: Color::Rgba(140, 142, 152, 120),
    };

    const LIGHT: Self = Self {
        text: Color::Rgba(36, 34, 48, 255),
        muted: Color::Rgba(110, 108, 125, 255),
        link: Color::Rgba(0, 100, 150, 255),
        accent: Color::Rgb(176, 20, 110),
        doc: Color::Rgba(116, 78, 98, 255),
        doc_link: Color::Rgb(84, 48, 68),
        doc_link_hover: Color::Rgb(58, 26, 44),
        code_background: Color::Rgba(0, 0, 0, 1),
        marker: Color::Rgb(214, 40, 110),
        keyword: Color::Rgba(207, 34, 46, 255),
        string: Color::Rgba(10, 48, 105, 255),
        number: Color::Rgba(5, 80, 174, 255),
        rule: Color::Rgba(90, 92, 102, 120),
    };

    const fn of(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::DARK,
            ThemeMode::Light => Self::LIGHT,
        }
    }
}

/// The color of a rendered doc comment in `mode`.
pub const fn doc_color(mode: ThemeMode) -> Color {
    Colors::of(mode).doc
}

/// The pink of the app in `mode`: what the markdown marks code with, and the `marker` of the editor's theme.
pub const fn marker_color(mode: ThemeMode) -> Color {
    Colors::of(mode).marker
}

/// A live preview in the editor's look. Make one for a document and clone it: clones share the parse,
/// so moving the caret between lines walks the tree again and does not parse.
pub fn preview(mode: ThemeMode) -> MarkdownLivePreview {
    preview_in(mode, None)
}

/// Like [`preview`], resolving relative image paths against `base_dir` (the folder of the `.md`
/// file) so images inside an opened project load even when the app's working directory differs.
pub fn preview_in(mode: ThemeMode, base_dir: Option<&Path>) -> MarkdownLivePreview {
    let preview = MarkdownLivePreview::new(&theme(mode));
    match base_dir {
        Some(dir) => preview.base_dir(dir),
        None => preview,
    }
}

/// The theme: only what differs from the editor's own text style, which stays the body.
fn theme(mode: ThemeMode) -> MarkdownTheme {
    let colors = Colors::of(mode);
    let heading = |size: u32| {
        TextStyle::new()
            .font_size(size)
            .font_weight(FontWeight::Bold)
    };
    let defaults = MarkdownTheme::default();
    MarkdownTheme {
        body: defaults
            .body
            .color(colors.text)
            .font_size(BODY_SIZE),
        headings: HEADING_SIZES.map(heading),
        code_block: defaults.code_block.color(colors.text),
        // A table is its lines and nothing else: the page shows through the cells.
        table_header_background: Color::Transparent,
        table_cell_background: Color::Transparent,
        keyword_color: colors.keyword,
        string_color: colors.string,
        number_color: colors.number,
        blockquote: defaults.blockquote.color(colors.muted),
        inline_code: defaults
            .inline_code
            .font_family(crate::fonts::code_family())
            .background_color(colors.code_background)
            .background_radius(INLINE_CODE_RADIUS),
        link: SpanStyle::new()
            .color(colors.link)
            .text_decoration(TextDecoration::Underline),
        code_background: colors.code_background,
        icon_color: colors.accent,
        comment_color: colors.muted,
        rule_color: colors.rule,
        ..defaults
    }
}

/// The theme of a rendered doc comment: the UI font in the doc color, headings a step larger, code in the
/// code font.
pub fn doc_theme(mode: ThemeMode) -> MarkdownTheme {
    let colors = Colors::of(mode);
    let doc = colors.doc;
    let ui = |size: u32| {
        TextStyle::new()
            .font_family(fonts::ui_family())
            .font_size(size)
            .color(doc)
    };
    let heading = |size: u32| ui(size).font_weight(FontWeight::Bold);
    let defaults = MarkdownTheme::default();
    MarkdownTheme {
        body: ui(BODY_SIZE),
        headings: [17, 16, 15, 14, 14, 14].map(heading),
        blockquote: ui(BODY_SIZE),
        code_block: defaults
            .code_block
            .font_family(fonts::code_family())
            .font_size(12)
            .color(doc),
        // Inline code flows with the prose: the code font, a step smaller, on a pink tint that is trimmed to sit on the glyphs.
        // No color of its own: it is the color of the text it is in, and the color of a link when it is the name in one.
        inline_code: SpanStyle::new()
            .font_family(fonts::code_family())
            .font_size(INLINE_CODE_SIZE)
            .background_color(colors.marker.with_alpha(INLINE_CODE_TINT))
            .background_radius(INLINE_CODE_RADIUS)
            .background_inset(INLINE_CODE_INSET)
            .background_outset(INLINE_CODE_OUTSET),
        link: SpanStyle::new()
            .color(colors.doc_link)
            .text_decoration(TextDecoration::Underline),
        // The underline is there for the pointer: a link at rest is the prose a step on, and under the pointer it is underlined and
        // one step more.
        link_decoration_on_hover: true,
        link_hover_color: colors.doc_link_hover,
        code_background: colors.code_background,
        icon_color: doc,
        comment_color: colors.muted,
        rule_color: doc.with_alpha(0.35),
        table_header_background: Color::Transparent,
        table_cell_background: Color::Transparent,
        keyword_color: colors.keyword,
        string_color: colors.string,
        number_color: colors.number,
        block_spacing: 6,
        ..defaults
    }
}

/// The theme of the card of documentation for a name: that of a rendered doc comment, but plain. A code block has no header, which says
/// the language and has a button that copies it, and has no place in a card that is mostly a signature; and it has no panel behind it,
/// so that what the name is, and the examples, are text on the card, set apart by the rule under the first and by their indent.
pub fn hover_theme(mode: ThemeMode) -> MarkdownTheme {
    MarkdownTheme {
        code_header: false,
        code_background: Color::Transparent,
        // With no panel to be inside of, room round the code is only an indent and a gap: the code starts where the words do, and the
        // space between the blocks of the card is the one that the viewer puts between blocks.
        code_padding: Some(LayoutSpacing::all(0_u32)),
        ..doc_theme(mode)
    }
}

/// The markdown of a card of documentation, as the viewer draws it: scrolled when `scrollable`, which is when what is in the card
/// is more than it shows.
pub fn hover_viewer(markdown: &str, theme: &MarkdownTheme, scrollable: bool) -> AnyWidget {
    let viewer = MarkdownViewer::new()
        .markdown(markdown.to_owned())
        .theme(*theme)
        .scrollable(false)
        .padding(LayoutSpacing::all(0_u32));
    if scrollable {
        // Scrolled by an area of its own, as the list of files is, round the document that does not scroll.
        Scrollable::new()
            .child(Container::new().child(viewer))
            .boxed()
    } else {
        viewer.boxed()
    }
}

/// A rendered doc comment: the markdown, as the viewer draws it. The links whose target is [`DocLink::TARGET_PREFIX`] and the
/// number of one of `links` are what the comment calls ``[`Name`]``: `click` is called with the one that is clicked, and every other
/// link is the viewer's.
pub fn doc_viewer(
    markdown: &str,
    theme: &MarkdownTheme,
    links: Rc<[DocLink]>,
    click: Rc<dyn Fn(&DocLink)>,
) -> impl Widget + use<> {
    MarkdownViewer::new()
        .markdown(markdown.to_owned())
        .theme(*theme)
        .scrollable(false)
        .padding(LayoutSpacing::all(0_u32))
        .on_link_with_prefix(DocLink::TARGET_PREFIX, move |rest| {
            if let Some(link) = DocLink::index_of(rest).and_then(|index| links.get(index)) {
                click(link);
            }
        })
}

#[cfg(test)]
mod tests {
    use aimer::input::input::HighlightContext;

    use super::*;

    fn size_at(text: &str, cursor: usize, at: usize) -> Option<u32> {
        preview(ThemeMode::Dark)
            .ranges(text, &HighlightContext::new(text, cursor..cursor))
            .iter()
            .find(|range| range.range.contains(&at))
            .and_then(|range| range.style.font_size)
    }

    #[test]
    fn inline_code_has_rounded_corners_in_the_editor_theme_and_in_a_doc_comment() {
        assert_eq!(
            theme(ThemeMode::Dark)
                .inline_code
                .background_radius,
            Some(INLINE_CODE_RADIUS)
        );
        assert_eq!(
            doc_theme(ThemeMode::Dark)
                .inline_code
                .background_radius,
            Some(INLINE_CODE_RADIUS)
        );
        assert_eq!(
            hover_theme(ThemeMode::Light)
                .inline_code
                .background_radius,
            Some(INLINE_CODE_RADIUS)
        );
    }

    #[test]
    fn inline_code_in_a_doc_comment_is_a_small_pink_chip_that_sits_on_the_glyphs() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let chip = doc_theme(mode).inline_code;
            let size = chip
                .font_size
                .expect("inline code has a size of its own");
            assert!(size < BODY_SIZE, "smaller than the prose around it: {size}");
            assert!(size + 2 >= BODY_SIZE, "only slightly smaller: {size}");
            assert_eq!(
                chip.background_color,
                Some(marker_color(mode).with_alpha(INLINE_CODE_TINT)),
                "the pink of the app, as a tint the text reads on"
            );
            // Faint: at 0.2 the pink was a block the words sat in, and at this it is a tint that sets them apart.
            assert!(
                (0.05..=0.14).contains(&INLINE_CODE_TINT),
                "{INLINE_CODE_TINT}"
            );
            let inset = chip
                .background_inset
                .expect("trimmed, so it is not the whole line");
            assert!(inset > 0.0 && inset == INLINE_CODE_INSET, "{inset}");
            // The glyphs have room inside the chip at the left and at the right, but not so much that it reaches the next word: the
            // space between words, at the size of the prose, is wider than what the chip takes of it at both of its ends.
            let outset = chip
                .background_outset
                .expect("room beside the glyphs");
            assert!(outset > 0.0 && outset == INLINE_CODE_OUTSET, "{outset}");
            assert!(outset * 2.0 < BODY_SIZE as f32 * 0.5, "{outset}");
            // The hover card is the same text in a card.
            assert_eq!(hover_theme(mode).inline_code, chip);
        }
    }

    /// Pink is red over blue over green; muted is a small spread between the strongest and the weakest of the three.
    fn pink_and_chroma(color: Color) -> (bool, u8) {
        let (red, green, blue, _) = color.to_rgba();
        (
            red > blue && blue > green,
            red.max(green).max(blue) - red.min(green).min(blue),
        )
    }

    #[test]
    fn the_code_of_a_card_is_plain_and_that_of_a_doc_comment_in_the_editor_is_still_in_its_panel() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let card = hover_theme(mode);
            assert_eq!(
                card.code_background,
                Color::Transparent,
                "{mode:?}: no panel behind the code of a card"
            );
            assert!(!card.code_header, "{mode:?}: and no header on it");
            // What the name is starts where the words do, and has no room of its own: the blocks of a card are set apart by the space
            // between blocks, and room at the top and the bottom of each is added to it, which made the path and the signature far apart.
            let room = card
                .code_padding
                .expect("a card says how much room its code has");
            assert_eq!(
                room,
                LayoutSpacing::all(0_u32),
                "{mode:?}: flush with the words, and nothing above or below"
            );
            assert!(
                doc_theme(mode).code_padding.is_none(),
                "{mode:?}: a doc comment has the usual room"
            );
            // The rest of the card is the doc comment's: the same words, the same code, the same chips.
            let doc = doc_theme(mode);
            assert_ne!(
                doc.code_background,
                Color::Transparent,
                "{mode:?}: a doc comment keeps its panel"
            );
            assert_eq!(card.body.color, doc.body.color);
            assert_eq!(card.code_block.color, doc.code_block.color);
            assert_eq!(card.rule_color, doc.rule_color);
            // The rule under what the name is has to be seen on the card.
            assert!(card.rule_color.to_rgba().3 > 0, "{mode:?}");
        }
    }

    #[test]
    fn a_doc_comment_is_a_muted_pink_grey_and_a_link_in_it_is_the_same_a_step_brighter_and_underlined_under_the_pointer()
     {
        // How bright a color is to the eye, from 0 to 255.
        let light = |color: Color| {
            let (red, green, blue, _) = color.to_rgba();
            (0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue)) as i32
        };
        for (mode, towards) in [(ThemeMode::Dark, 1), (ThemeMode::Light, -1)] {
            let theme = doc_theme(mode);
            let prose = theme.body.color;
            let (is_pink, chroma) = pink_and_chroma(prose);
            assert!(
                is_pink,
                "{mode:?}: the prose leans to pink, not green: {prose:?}"
            );
            assert!(
                chroma <= 60,
                "{mode:?}: and is muted, a grey with a tint and not a pink: {chroma}"
            );
            // A link is the prose with more of the page's contrast, brighter on the dark page and darker on the light one: the same
            // muted pink-grey, a step on, and not another color.
            let link = theme.link.color.expect("a link has a color");
            let (link_is_pink, link_chroma) = pink_and_chroma(link);
            assert!(
                link_is_pink,
                "{mode:?}: a link keeps the tint of the prose: {link:?}"
            );
            assert!(
                link_chroma <= 60,
                "{mode:?}: and is as muted: {link_chroma}"
            );
            let step = (light(link) - light(prose)) * towards;
            assert!(
                (15..=70).contains(&step),
                "{mode:?}: a step brighter, and no more than that: {step}"
            );
            // It has an underline, which is drawn when the pointer is on it and not before.
            assert_eq!(
                theme.link.text_decoration,
                Some(TextDecoration::Underline),
                "{mode:?}"
            );
            assert!(
                theme.link_decoration_on_hover,
                "{mode:?}: the underline waits for the pointer"
            );
            // Under the pointer it goes one step on, and is not the blue of the framework's links.
            let hover = theme.link_hover_color;
            assert!(pink_and_chroma(hover).0, "{mode:?}: {hover:?}");
            assert!(
                (light(hover) - light(link)) * towards >= 10,
                "{mode:?}: brighter again under the pointer"
            );
            // Everything that follows the color of the prose.
            assert_eq!(doc_color(mode), prose);
            assert_eq!(theme.code_block.color, prose);
        }
    }

    #[test]
    fn the_marker_is_the_pink_of_the_app_in_both_modes() {
        assert_eq!(marker_color(ThemeMode::Dark), Color::Rgb(255, 92, 150));
        assert_eq!(marker_color(ThemeMode::Light), Color::Rgb(214, 40, 110));
    }

    #[test]
    fn inline_code_in_a_doc_comment_takes_the_color_of_where_it_is_so_that_a_link_around_it_colors_it()
     {
        let theme = doc_theme(ThemeMode::Dark);
        assert_eq!(theme.inline_code.color, None);
        assert_eq!(theme.body.color, Colors::of(ThemeMode::Dark).doc);
    }

    #[test]
    fn headings_take_the_sizes_of_the_editor_theme() {
        let text = "# One\n### Three\nbody";
        let end = text.len();
        assert_eq!(
            size_at(text, end, text.find("One").unwrap()),
            Some(HEADING_SIZES[0])
        );
        assert_eq!(
            size_at(text, end, text.find("Three").unwrap()),
            Some(HEADING_SIZES[2])
        );
    }

    #[test]
    fn the_line_the_caret_is_on_shows_its_marks_and_the_others_conceal_them() {
        let text = "# One\nbody";
        // The caret on the body: the heading's `# ` is concealed.
        let concealed = preview(ThemeMode::Dark).ranges(text, &HighlightContext::new(text, 8..8));
        assert!(
            concealed
                .iter()
                .any(|range| range.range == (0..2)),
            "{concealed:?}"
        );
        // The caret on the heading: its source is shown.
        let shown = preview(ThemeMode::Dark).ranges(text, &HighlightContext::new(text, 2..2));
        assert!(
            !shown.iter().any(|range| range.range == (0..2)),
            "{shown:?}"
        );
    }
}
