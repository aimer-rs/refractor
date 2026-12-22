//! The parameter-hint bubble drawn above the caret while inside a function or macro call's arguments.
//!
//! Shows the active parameter in bold bright text and any other parameters grayed out, with a small pointer tip aimed
//! directly at the caret.

use crate::components::popup::{Anchor, Popup};
use crate::fonts;
use crate::semantic::Scheme;
use crate::theme::CodeTheme;
use aimer::style::{FontWeight, LayoutSpacing, LineHeight, TextAlign, TextOverflow, TextStyle};
use aimer::svg::{StaticSvg, Svg, SvgStyle};
use aimer::text::{RichText, SpanStyle, TextSpan};
use aimer::{
    AnyWidget, BuildContext, Color, Container, Dimension, FontStyle, Positioned, SizedBox, Stack,
    Widget,
};
use refractor_base::settings::ThemeMode;
use refractor_lsp::SignatureHelp;
use refractor_text::syntax::SyntaxPalette;
use std::ops::Range;

/// UI font size for parameter labels.
const FONT_SIZE: u32 = 13;
/// The height of a line of text in the UI font at [`FONT_SIZE`]: what the font gives a line by itself, to the pixel.
const LINE_HEIGHT: f32 = 16.0;
/// The space between two lines.
const LINE_GAP: f32 = 3.0;
/// How far one line is from the next: the line and the space under it. Every line of the bubble is a box this high, so that the
/// height of the bubble is the number of its lines times this, and the text fills it.
const ROW_PITCH: f32 = LINE_HEIGHT + LINE_GAP;
/// Inner padding of the bubble.
const PAD_X: u32 = 12;
const PAD_Y: u32 = 7;
/// Corner radius of `Popup::frame`.
const RADIUS: f32 = 8.0;
/// Dimensions of the triangular pointer tip attached to the bubble edge.
const ARROW_W: f32 = 12.0;
const ARROW_H: f32 = 6.0;
/// Gap between the tip of the pointer arrow and the caret box.
const GAP: f32 = 2.0;
/// Bounds on the bubble width.
const MIN_WIDTH: f32 = 44.0;
const MAX_WIDTH: f32 = 520.0;
/// Opacity of inactive parameters and comma separators so they read clearly as grayed out.
const INACTIVE_ALPHA: f32 = 0.40;
/// Separator between parameters when the signature fits on a single line.
const INLINE_SEP: &str = ", ";
/// Number of parameter rows shown at once when stacked vertically and the room round the caret is not known.
const MAX_VISIBLE_PARAMS: usize = 8;
/// The fewest parameter rows shown, however little room there is: the active one and some of those round it.
const MIN_VISIBLE_PARAMS: usize = 3;

static ARROW_DOWN: StaticSvg = StaticSvg::new(
    "param_hint_arrow_down",
    r##"<svg viewBox="0 0 12 7" xmlns="http://www.w3.org/2000/svg"><path id="fill" d="M0,0 L12,0 L6,6 Z" fill="#000"/><path id="stroke" d="M0.5,0.5 L6,6 L11.5,0.5" fill="none" stroke="#000" stroke-width="1"/></svg>"##,
);

static ARROW_UP: StaticSvg = StaticSvg::new(
    "param_hint_arrow_up",
    r##"<svg viewBox="0 0 12 7" xmlns="http://www.w3.org/2000/svg"><path id="fill" d="M0,7 L12,7 L6,1 Z" fill="#000"/><path id="stroke" d="M0.5,6.5 L6,1 L11.5,6.5" fill="none" stroke="#000" stroke-width="1"/></svg>"##,
);

/// Where the bubble and its pointer tip go, in field coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f32,
    pub top: f32,
    /// `true` when placed above the caret (arrow pointing down); `false` when flipped below.
    pub above: bool,
    /// Horizontal offset of the arrow relative to the bubble's left edge.
    pub arrow_x: f32,
}

/// Resolved layout for a parameter-hint bubble, shared between measurement and rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BubbleLayout {
    /// All parameters fit on a single line.
    Inline,
    /// Parameters overflow a single line: render one parameter per line, left-aligned,
    /// windowed to `range` when there are more than the room has rows for.
    Stacked {
        range: Range<usize>,
        hidden_before: usize,
        hidden_after: usize,
    },
}

fn ellipsis_label(hidden: usize) -> String {
    format!("… (+{hidden} more)")
}

/// How wide a text is in logical pixels, in the font of the bubble, set bold when the flag is.
type TextWidth<'a> = &'a dyn Fn(&str, bool) -> f32;

/// How wide the parameters are on one line: each as wide as it is, the active one bold, and the separators between.
fn inline_width(help: &SignatureHelp, text_width: TextWidth) -> f32 {
    let parts: f32 = help
        .parameters
        .iter()
        .enumerate()
        .map(|(index, param)| text_width(param, help.active_parameter == Some(index)))
        .sum();
    parts + help.parameters.len().saturating_sub(1) as f32 * text_width(INLINE_SEP, false)
}

/// One line of a stacked bubble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// How many parameters are not shown, said where they are missing.
    Hidden(usize),
    /// The parameter with this index.
    Param(usize),
}

/// The rows of a stacked bubble in order, which measuring it and drawing it both go by, so that they cannot differ.
fn stacked_rows(
    help: &SignatureHelp,
    range: Range<usize>,
    hidden_before: usize,
    hidden_after: usize,
) -> Vec<Row> {
    let mut rows = Vec::with_capacity(range.len() + 2);
    if hidden_before > 0 {
        rows.push(Row::Hidden(hidden_before));
    }
    rows.extend(range.map(Row::Param));
    if hidden_after > 0 {
        rows.push(Row::Hidden(hidden_after));
    }
    rows
}

/// How wide `row` is: the parameter with its comma, the active one bold, or what says how many are hidden.
fn row_width(help: &SignatureHelp, row: Row, text_width: TextWidth) -> f32 {
    match row {
        Row::Hidden(count) => text_width(&ellipsis_label(count), false),
        Row::Param(index) => {
            let comma = if index + 1 < help.parameters.len() {
                ","
            } else {
                ""
            };
            text_width(
                &format!("{}{comma}", help.parameters[index]),
                help.active_parameter == Some(index),
            )
        }
    }
}

/// How many parameters the bubble shows at most: all of them when the rows for them are in the room above the caret or the room below it,
/// whichever is more, and when they are not, as many as there are rows for, less the two that say how many are hidden before and after,
/// but never fewer than [`MIN_VISIBLE_PARAMS`]. When the room is not known, the rows there always were.
fn max_params(help: &SignatureHelp, anchor: Anchor, extent: Option<(f32, f32)>) -> usize {
    let Some((_, bottom)) = extent else {
        return MAX_VISIBLE_PARAMS;
    };
    let chrome_y = 2.0 * PAD_Y as f32 + 2.0;
    let above = anchor.y - GAP - ARROW_H;
    let below = bottom - (anchor.y + anchor.height + GAP + ARROW_H);
    let lines = ((above.max(below) - chrome_y) / ROW_PITCH)
        .floor()
        .max(0.0) as usize;
    if help.parameters.len() <= lines {
        help.parameters.len()
    } else {
        lines.saturating_sub(2).max(MIN_VISIBLE_PARAMS)
    }
}

fn plan_layout(help: &SignatureHelp, max_params: usize, text_width: TextWidth) -> BubbleLayout {
    let chrome_x = 2.0 * PAD_X as f32 + 2.0;
    let max_content_w = (MAX_WIDTH - chrome_x).max(1.0);
    if inline_width(help, text_width) <= max_content_w {
        return BubbleLayout::Inline;
    }
    let total = help.parameters.len();
    if total <= max_params {
        BubbleLayout::Stacked {
            range: 0..total,
            hidden_before: 0,
            hidden_after: 0,
        }
    } else {
        let active = help
            .active_parameter
            .unwrap_or(0)
            .min(total - 1);
        // Keep up to 2 parameters of context above the active one when possible.
        let start = active.saturating_sub(2).min(total - max_params);
        let end = start + max_params;
        BubbleLayout::Stacked {
            range: start..end,
            hidden_before: start,
            hidden_after: total - end,
        }
    }
}

/// The `(width, height)` of the bubble box (excluding the pointer arrow) for `help`, showing at most `max_params` of its parameters:
/// as wide as its widest line is in the font, and as high as its lines are.
fn measure_bubble(help: &SignatureHelp, max_params: usize, text_width: TextWidth) -> (f32, f32) {
    let chrome_x = 2.0 * PAD_X as f32 + 2.0;
    let chrome_y = 2.0 * PAD_Y as f32 + 2.0;
    let max_content_w = (MAX_WIDTH - chrome_x).max(1.0);

    let (width, lines) = match plan_layout(help, max_params, text_width) {
        BubbleLayout::Inline => (
            (inline_width(help, text_width) + chrome_x).clamp(MIN_WIDTH, MAX_WIDTH),
            1usize,
        ),
        BubbleLayout::Stacked {
            range,
            hidden_before,
            hidden_after,
        } => {
            let mut widest = 0.0f32;
            let mut total_lines = 0usize;
            // A line that is wider than the room goes on to the next, as many as it needs.
            for row in stacked_rows(help, range, hidden_before, hidden_after) {
                let wide = row_width(help, row, text_width);
                widest = widest.max(wide);
                total_lines += (wide / max_content_w).ceil().max(1.0) as usize;
            }
            (
                (widest + chrome_x).clamp(MIN_WIDTH, MAX_WIDTH),
                total_lines.max(1),
            )
        }
    };
    let height = lines as f32 * ROW_PITCH + chrome_y;
    (width.ceil(), height.ceil())
}

/// Computes the bubble's placement in field coordinates: centered above `anchor`, flipping below only when
/// there is not enough room above and more room below, clamped horizontally to the visible field extent.
pub fn place_bubble(
    anchor: Anchor,
    (width, height): (f32, f32),
    extent: Option<(f32, f32)>,
) -> Placement {
    let above_top = anchor.y - GAP - ARROW_H - height;
    let below_top = anchor.y + anchor.height + GAP + ARROW_H;
    let above = match extent {
        Some((_, bottom)) => {
            if above_top >= 0.0 {
                true
            } else {
                let room_below = bottom - below_top;
                let room_above = anchor.y - GAP - ARROW_H;
                room_above >= room_below
            }
        }
        None => above_top >= 0.0,
    };
    let top = if above { above_top } else { below_top };

    let raw_left = anchor.x - width * 0.5;
    let left = match extent {
        Some((right, _)) => raw_left.min(right - width).max(0.0),
        None => raw_left.max(0.0),
    };
    let min_arrow = RADIUS;
    let max_arrow = (width - RADIUS - ARROW_W).max(min_arrow);
    let arrow_x = (anchor.x - left - ARROW_W * 0.5).clamp(min_arrow, max_arrow);
    Placement {
        left,
        top,
        above,
        arrow_x,
    }
}

/// Builds the positioned parameter-hint bubble relative to the caret at `(caret_x, caret_y)`.
pub fn param_hint_layer(
    help: &SignatureHelp,
    anchor: Anchor,
    extent: Option<(f32, f32)>,
    theme: CodeTheme,
    mode: ThemeMode,
    ctx: &BuildContext,
) -> AnyWidget {
    // The width of the text in the window's font, normal or bold, so that the box fits what is in it.
    let text_width = |text: &str, bold: bool| {
        ctx.canvas.measure_text_styled(
            text,
            FONT_SIZE as f32 * ctx.scale,
            fonts::ui_family(),
            FontStyle::Normal,
            if bold { 700 } else { 400 },
        ) / ctx.scale
    };
    let max_params = max_params(help, anchor, extent);
    let layout = plan_layout(help, max_params, &text_width);
    let (width, height) = measure_bubble(help, max_params, &text_width);
    let placement = place_bubble(anchor, (width, height), extent);
    let rel_left = placement.left - anchor.x;
    let rel_top = placement.top - anchor.y;

    let muted_style = SpanStyle::new()
        .font_weight(FontWeight::Normal)
        .color(theme.code.with_alpha(INACTIVE_ALPHA));

    let mut spans = Vec::with_capacity(help.parameters.len() * 4);
    let text_align = match layout {
        BubbleLayout::Inline => {
            for (index, param) in help.parameters.iter().enumerate() {
                if index > 0 {
                    spans.push(TextSpan::new(INLINE_SEP).style(muted_style));
                }
                if help.active_parameter == Some(index) {
                    push_colored_param(&mut spans, param, theme, mode);
                } else {
                    spans.push(TextSpan::new(param.as_str()).style(muted_style));
                }
            }
            TextAlign::MidCenter
        }
        BubbleLayout::Stacked {
            range,
            hidden_before,
            hidden_after,
        } => {
            let ellipsis_style = SpanStyle::new()
                .font_weight(FontWeight::Normal)
                .color(theme.code.with_alpha(INACTIVE_ALPHA * 0.8));
            for (position, row) in stacked_rows(help, range, hidden_before, hidden_after)
                .into_iter()
                .enumerate()
            {
                if position > 0 {
                    spans.push(TextSpan::new("\n").style(muted_style));
                }
                match row {
                    Row::Hidden(count) => {
                        spans.push(TextSpan::new(ellipsis_label(count)).style(ellipsis_style));
                    }
                    Row::Param(index) => {
                        let param = &help.parameters[index];
                        if help.active_parameter == Some(index) {
                            push_colored_param(&mut spans, param, theme, mode);
                        } else {
                            spans.push(TextSpan::new(param.as_str()).style(muted_style));
                        }
                        if index + 1 < help.parameters.len() {
                            spans.push(TextSpan::new(",").style(muted_style));
                        }
                    }
                }
            }
            TextAlign::MidLeft
        }
    };

    let bubble = Container::new()
        .width(width)
        .height(height)
        .padding(
            LayoutSpacing::new()
                .left(PAD_X)
                .right(PAD_X)
                .top(PAD_Y)
                .bottom(PAD_Y),
        )
        .decoration(Popup::frame(theme))
        .child(
            RichText::new(TextSpan::root(spans))
                .text_align(text_align)
                // The text is laid out in device pixels, and a fixed line height is in those too: it is the pitch in logical pixels times the scale.
                .line_height(LineHeight::Px(ROW_PITCH * ctx.scale))
                .text_style(
                    TextStyle::new()
                        .font_family(fonts::ui_family())
                        .font_size(FONT_SIZE)
                        .color(theme.code)
                        .text_overflow(TextOverflow::Wrap),
                ),
        );

    let (arrow_svg, bubble_top, arrow_top, container_top) = if placement.above {
        (&ARROW_DOWN, 0.0, height - 1.0, rel_top)
    } else {
        (&ARROW_UP, ARROW_H, 0.0, rel_top - ARROW_H)
    };
    let arrow = Svg::new(arrow_svg)
        .width(ARROW_W)
        .height(ARROW_H + 1.0)
        .style("#fill", SvgStyle::new().fill(theme.bar))
        .style(
            "#stroke",
            SvgStyle::new()
                .stroke(theme.divider)
                .stroke_width(1.0),
        );

    Positioned::new()
        .left(Dimension::Px(rel_left))
        .top(Dimension::Px(container_top))
        .child(
            SizedBox::new()
                .width(width)
                .height(height + ARROW_H)
                .child(
                    Stack::new()
                        .add_child(
                            Positioned::new()
                                .left(Dimension::Px(0.0))
                                .top(Dimension::Px(bubble_top))
                                .child(bubble),
                        )
                        .add_child(
                            Positioned::new()
                                .left(Dimension::Px(placement.arrow_x))
                                .top(Dimension::Px(arrow_top))
                                .child(arrow),
                        ),
                ),
        )
        .boxed()
}

/// Appends syntax-colored spans for an active parameter such as `input_size: usize` or `f: unsafe fn(&mut T) -> Option<E>`,
/// using the semantic color scheme so primitives, enums, structs, type parameters, keywords, and `unsafe` are distinct.
fn push_colored_param(spans: &mut Vec<TextSpan>, param: &str, theme: CodeTheme, mode: ThemeMode) {
    let scheme = Scheme::for_mode(mode);
    let palette = SyntaxPalette::for_mode(mode);
    let color_of = |kind: &str, fallback: Color| {
        scheme
            .rule_of(kind, &[])
            .map_or(fallback, |rule| rule.look.color)
    };
    let bold = |color: Color| {
        SpanStyle::new()
            .font_weight(FontWeight::Bold)
            .color(color)
    };
    let punct_style = SpanStyle::new()
        .font_weight(FontWeight::Normal)
        .color(theme.code.with_alpha(0.75));

    // Split `name: Type` at the first top-level `: ` so the parameter name is colored separately from its type.
    let type_part = if let Some(colon) = find_param_colon(param) {
        let name_part = &param[..colon];
        spans.push(TextSpan::new(name_part).style(bold(theme.code)));
        spans.push(TextSpan::new(":").style(punct_style));
        &param[colon + 1..]
    } else {
        param
    };

    let bytes = type_part.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = type_part[i..]
            .chars()
            .next()
            .expect("valid utf-8");
        if ch == '\'' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let next = type_part[i..]
                    .chars()
                    .next()
                    .expect("valid utf-8");
                if next.is_alphanumeric() || next == '_' {
                    i += next.len_utf8();
                } else {
                    break;
                }
            }
            spans.push(TextSpan::new(&type_part[start..i]).style(bold(palette.attribute)));
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let next = type_part[i..]
                    .chars()
                    .next()
                    .expect("valid utf-8");
                if next.is_alphanumeric() || next == '_' {
                    i += next.len_utf8();
                } else {
                    break;
                }
            }
            let word = &type_part[start..i];
            let style = match word {
                "unsafe" => bold(scheme.unsafe_foreground())
                    .background_color(scheme.unsafe_background())
                    .background_radius(Scheme::UNSAFE_RADIUS),
                "mut" | "ref" | "const" | "static" | "impl" | "dyn" | "fn" | "self" | "for"
                | "where" | "extern" => bold(color_of("keyword", palette.keyword)),
                "Self" => bold(color_of("selfTypeKeyword", palette.types)),
                "bool" | "char" | "str" | "i8" | "i16" | "i32" | "i64" | "i128" | "isize"
                | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "f32" | "f64" => {
                    bold(color_of("builtinType", palette.types))
                }
                "Option" | "Result" | "Ordering" | "Cow" | "Bound" | "Poll" | "ControlFlow"
                | "Entry" | "IpAddr" | "SocketAddr" | "SeekFrom" => {
                    bold(color_of("enum", palette.types))
                }
                _ if word.len() == 1 && word.chars().all(|c| c.is_ascii_uppercase()) => {
                    bold(color_of("typeParameter", palette.types))
                }
                _ if word.starts_with(|c: char| c.is_ascii_uppercase()) => {
                    bold(color_of("struct", palette.types))
                }
                _ => bold(theme.code),
            };
            spans.push(TextSpan::new(word).style(style));
        } else {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let next = type_part[i..]
                    .chars()
                    .next()
                    .expect("valid utf-8");
                if next == '\'' || next.is_alphabetic() || next == '_' {
                    break;
                }
                i += next.len_utf8();
            }
            spans.push(TextSpan::new(&type_part[start..i]).style(punct_style));
        }
    }
}

/// Finds the `:` separating a parameter's name from its type (ignoring `::` path separators).
fn find_param_colon(param: &str) -> Option<usize> {
    let bytes = param.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' {
            if i + 1 < bytes.len() && bytes[i + 1] == b':' {
                i += 2;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guess of how wide a text is, what the sizing was before it was given the font: each character the same.
    const CHAR_WIDTH: f32 = 7.5;

    fn chars(text: &str, _bold: bool) -> f32 {
        text.chars().count() as f32 * CHAR_WIDTH
    }

    fn sig(params: &[&str], active: Option<usize>) -> SignatureHelp {
        SignatureHelp {
            parameters: params.iter().map(|s| (*s).to_owned()).collect(),
            active_parameter: active,
        }
    }

    /// The size of the bubble when there are as many rows as there are when the room is not known.
    fn measure(help: &SignatureHelp) -> (f32, f32) {
        measure_bubble(help, MAX_VISIBLE_PARAMS, &chars)
    }

    fn many(count: usize) -> Vec<String> {
        (0..count)
            .map(|i| format!("param_{i}: SomeLongTypeName"))
            .collect()
    }

    fn anchor(x: f32, y: f32) -> Anchor {
        Anchor { x, y, height: 20.0 }
    }

    #[test]
    fn bubble_prefers_centered_above_caret_with_arrow_pointing_at_caret() {
        let size = measure(&sig(&["value: T"], Some(0)));
        let placed = place_bubble(anchor(200.0, 100.0), size, Some((800.0, 600.0)));
        assert!(placed.above);
        assert_eq!(placed.top, 100.0 - GAP - ARROW_H - size.1);
        assert_eq!(placed.left, 200.0 - size.0 * 0.5);
        // Arrow center aligns with anchor.x.
        let arrow_center = placed.left + placed.arrow_x + ARROW_W * 0.5;
        assert!((arrow_center - 200.0).abs() < 0.01);
    }

    #[test]
    fn bubble_flips_below_when_near_top_edge_of_viewport() {
        let size = measure(&sig(&["a: i32", "b: &str"], Some(1)));
        let placed = place_bubble(anchor(200.0, 8.0), size, Some((800.0, 600.0)));
        assert!(!placed.above);
        assert_eq!(placed.top, 8.0 + 20.0 + GAP + ARROW_H);
    }

    #[test]
    fn bubble_clamps_horizontally_inside_viewport_and_keeps_arrow_within_corners() {
        let size = measure(&sig(
            &["first: i32", "second: &str", "third: bool"],
            Some(0),
        ));
        let near_left = place_bubble(anchor(10.0, 100.0), size, Some((800.0, 600.0)));
        assert_eq!(near_left.left, 0.0);
        assert!(near_left.arrow_x >= RADIUS);

        let near_right = place_bubble(anchor(790.0, 100.0), size, Some((800.0, 600.0)));
        assert_eq!(near_right.left, 800.0 - size.0);
        assert!(near_right.arrow_x <= size.0 - RADIUS - ARROW_W);
    }

    #[test]
    fn long_parameter_list_stacks_vertically_within_max_width() {
        let one = measure(&sig(&["x: i32"], Some(0)));
        let many = measure(&sig(
            &[
                "alpha: String",
                "beta: Vec<usize>",
                "gamma: HashMap<String, i64>",
                "delta: Option<PathBuf>",
                "epsilon: Duration",
            ],
            Some(2),
        ));
        assert!(
            many.0 < MAX_WIDTH,
            "stacked bubble should fit longest param, not force MAX_WIDTH"
        );
        assert!(many.1 > one.1);
    }

    #[test]
    fn single_very_long_parameter_caps_at_max_width_and_wraps() {
        let one = measure(&sig(&["x: i32"], Some(0)));
        let huge = measure(&sig(
            &["very_long_parameter_name: HashMap<String, Vec<Option<Arc<Mutex<PathBuf>>>>>"],
            Some(0),
        ));
        assert_eq!(huge.0, MAX_WIDTH);
        assert!(huge.1 > one.1);
    }

    #[test]
    fn many_parameters_window_height_stays_bounded() {
        let six = measure(&sig(
            &[
                "a: i32",
                "b: i32",
                "c: i32",
                "d: i32",
                "e: i32",
                "f: i32",
                "g: String",
                "h: String",
            ],
            Some(0),
        ));
        let twenty_params: Vec<String> = (0..20)
            .map(|i| format!("param_{i}: SomeLongTypeName"))
            .collect();
        let twenty_refs: Vec<&str> = twenty_params
            .iter()
            .map(String::as_str)
            .collect();
        let twenty_at_start = measure(&sig(&twenty_refs, Some(0)));
        let twenty_in_middle = measure(&sig(&twenty_refs, Some(10)));
        // At start: 6 params + 1 bottom ellipsis = 7 lines; in middle: 6 params + 2 ellipses = 8 lines.
        assert!(twenty_at_start.1 <= six.1 + ROW_PITCH);
        assert_eq!(twenty_in_middle.1, twenty_at_start.1 + ROW_PITCH);
    }

    #[test]
    fn plan_layout_keeps_short_lists_inline_and_windows_long_lists_around_active() {
        assert_eq!(
            plan_layout(&sig(&["a: i32", "b: &str"], Some(0)), 6, &chars),
            BubbleLayout::Inline
        );

        let params: Vec<String> = (0..8)
            .map(|i| format!("arg_{i}: ProviderHandle<Workspace>"))
            .collect();
        let refs: Vec<&str> = params.iter().map(String::as_str).collect();

        assert_eq!(
            plan_layout(&sig(&refs, Some(0)), 6, &chars),
            BubbleLayout::Stacked {
                range: 0..6,
                hidden_before: 0,
                hidden_after: 2,
            }
        );
        assert_eq!(
            plan_layout(&sig(&refs, Some(3)), 6, &chars),
            BubbleLayout::Stacked {
                range: 1..7,
                hidden_before: 1,
                hidden_after: 1,
            }
        );
        assert_eq!(
            plan_layout(&sig(&refs, Some(7)), 6, &chars),
            BubbleLayout::Stacked {
                range: 2..8,
                hidden_before: 2,
                hidden_after: 0,
            }
        );
        assert_eq!(
            plan_layout(&sig(&refs, None), 6, &chars),
            BubbleLayout::Stacked {
                range: 0..6,
                hidden_before: 0,
                hidden_after: 2,
            }
        );
    }

    #[test]
    fn every_parameter_is_shown_when_there_is_room_for_all_of_them() {
        let params = many(12);
        let refs: Vec<&str> = params.iter().map(String::as_str).collect();
        let help = sig(&refs, Some(1));
        assert_eq!(
            plan_layout(&help, 12, &chars),
            BubbleLayout::Stacked {
                range: 0..12,
                hidden_before: 0,
                hidden_after: 0
            },
            "twelve of twelve"
        );
        assert_eq!(
            plan_layout(&help, 100, &chars),
            BubbleLayout::Stacked {
                range: 0..12,
                hidden_before: 0,
                hidden_after: 0
            },
            "and more room is no more than all"
        );
        assert_eq!(
            plan_layout(&help, 8, &chars),
            BubbleLayout::Stacked {
                range: 0..8,
                hidden_before: 0,
                hidden_after: 4
            },
            "with room for eight, four wait"
        );
    }

    #[test]
    fn the_rows_that_fit_are_the_room_above_or_below_the_caret_whichever_is_more() {
        let params = many(12);
        let refs: Vec<&str> = params.iter().map(String::as_str).collect();
        let help = sig(&refs, Some(1));
        let chrome = 2.0 * PAD_Y as f32 + 2.0;
        let room_for = |lines: usize| lines as f32 * ROW_PITCH + chrome + GAP + ARROW_H;
        // The room is not known: the rows there always were.
        assert_eq!(
            max_params(&help, anchor(200.0, 300.0), None),
            MAX_VISIBLE_PARAMS
        );
        // Above the caret there is room for 12 rows, and that is all of them.
        assert_eq!(
            max_params(&help, anchor(200.0, room_for(12)), Some((800.0, 400.0))),
            12
        );
        // Below is more than above: the bubble goes where there is more.
        assert_eq!(
            max_params(
                &help,
                anchor(200.0, 10.0),
                Some((800.0, 10.0 + 20.0 + room_for(12)))
            ),
            12
        );
        // With room for 9 rows, 7 are params, and the 2 that are left are for the rows that say how many are hidden.
        assert_eq!(
            max_params(&help, anchor(200.0, room_for(9)), Some((800.0, 100.0))),
            7
        );
        // With almost no room, a few are shown, and the active one is among them.
        assert_eq!(
            max_params(&help, anchor(200.0, room_for(1)), Some((800.0, 100.0))),
            MIN_VISIBLE_PARAMS
        );
        // One row short of all of them: the rows for the ones that wait are taken from the rows there are.
        assert_eq!(
            max_params(&help, anchor(200.0, room_for(11)), Some((800.0, 100.0))),
            9
        );
    }

    #[test]
    fn the_rows_of_a_stacked_bubble_are_its_parameters_with_those_that_are_hidden_said_where_they_are_missing()
     {
        let help = sig(&["id: u32", "name: String", "age: u8"], Some(1));
        assert_eq!(
            stacked_rows(&help, 0..3, 0, 0),
            [Row::Param(0), Row::Param(1), Row::Param(2)]
        );
        assert_eq!(
            stacked_rows(&help, 1..2, 1, 1),
            [Row::Hidden(1), Row::Param(1), Row::Hidden(1)]
        );
    }

    #[test]
    fn a_bubble_that_has_all_twelve_parameters_is_as_tall_as_twelve_rows() {
        let params = many(12);
        let refs: Vec<&str> = params.iter().map(String::as_str).collect();
        let help = sig(&refs, Some(1));
        let (_, all) = measure_bubble(&help, 12, &chars);
        let (_, some) = measure_bubble(&help, 8, &chars);
        let chrome = 2.0 * PAD_Y as f32 + 2.0;
        assert_eq!(all, (12.0 * ROW_PITCH + chrome).ceil(), "twelve");
        assert_eq!(
            some,
            (9.0 * ROW_PITCH + chrome).ceil(),
            "eight, and one that says four wait"
        );
    }

    #[test]
    fn a_line_is_the_height_of_its_text_and_three_pixels_of_space() {
        assert_eq!(ROW_PITCH - LINE_HEIGHT, 3.0);
        let chrome = 2.0 * PAD_Y as f32 + 2.0;
        let help = sig(
            &[
                "alpha: String",
                "beta: Vec<usize>",
                "gamma: HashMap<String, i64>",
                "delta: Option<PathBuf>",
                "epsilon: Duration",
            ],
            Some(0),
        );
        assert_eq!(measure(&help).1, (5.0 * ROW_PITCH + chrome).ceil());
    }

    #[test]
    fn the_box_is_as_wide_as_its_widest_line_in_the_font_and_not_as_one_that_is_guessed() {
        let chrome_x = 2.0 * PAD_X as f32 + 2.0;
        // Six pixels a character, and a bold one is ten wider: the active parameter is the widest here only because it is bold.
        let font = |text: &str, bold: bool| {
            text.chars().count() as f32 * 6.0 + if bold { 10.0 } else { 0.0 }
        };
        let help = sig(
            &[
                "alpha: String",
                "beta: Vec<usize>",
                "gamma: HashMap<String, i64>",
                "delta: Option<PathBuf>",
                "epsilon: Duration",
            ],
            Some(4),
        );
        let (width, _) = measure_bubble(&help, 8, &font);
        // The longest line is `gamma: HashMap<String, i64>,` of 28 characters with its comma, which is 168; `epsilon: Duration` is 17 and bold 112.
        assert_eq!(width, (28.0 * 6.0 + chrome_x).ceil());
        let bold_is_wider = sig(
            &[
                "a: u8",
                "an_active_name: SomeLongType",
                "c: u8",
                "d: u8",
                "e: u8",
                "f: u8",
                "g: u8",
                "h: u8",
                "i: u8",
                "j: u8",
                "k: u8",
                "l: u8",
                "m: u8",
            ],
            Some(1),
        );
        let (width, _) = measure_bubble(&bold_is_wider, 20, &font);
        assert_eq!(
            width,
            (("an_active_name: SomeLongType,".chars().count() as f32) * 6.0 + 10.0 + chrome_x)
                .ceil()
        );
    }

    #[test]
    fn a_list_that_fits_on_one_line_is_one_line_as_wide_as_its_parts_in_the_font() {
        let chrome_x = 2.0 * PAD_X as f32 + 2.0;
        let font = |text: &str, _bold: bool| text.chars().count() as f32 * 6.0;
        let help = sig(&["a: i32", "b: &str"], Some(0));
        assert_eq!(plan_layout(&help, 8, &font), BubbleLayout::Inline);
        let (width, height) = measure_bubble(&help, 8, &font);
        assert_eq!(
            width,
            (("a: i32, b: &str".chars().count() as f32) * 6.0 + chrome_x)
                .clamp(MIN_WIDTH, MAX_WIDTH)
                .ceil()
        );
        assert_eq!(height, (ROW_PITCH + 2.0 * PAD_Y as f32 + 2.0).ceil());
    }
}
