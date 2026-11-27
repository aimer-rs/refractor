//! The colors of the terminal, made from the colors of the editor.

use aimer::Color;
use saltty::widget::TerminalTheme;

use crate::ui::theme::CodeTheme;

/// Converts an Aimer `Color` to the `[r, g, b, a]` array expected by `saltty::widget::TerminalTheme`.
#[inline]
fn rgba(color: Color) -> [u8; 4] {
    let (r, g, b, a) = color.to_rgba();
    [r, g, b, a]
}

/// Maps Refractor's active `CodeTheme` (dark or light) to a matching `TerminalTheme`.
pub fn terminal_theme(theme: &CodeTheme) -> TerminalTheme {
    let bg = rgba(theme.editor);
    let is_dark = bg[0] < 128;
    let ansi = if is_dark {
        [
            [40, 36, 48, 255],    // 0  black
            [242, 92, 114, 255],  // 1  red
            [112, 208, 152, 255], // 2  green
            [240, 196, 98, 255],  // 3  yellow
            [110, 170, 255, 255], // 4  blue
            [255, 118, 178, 255], // 5  magenta (Refractor pink)
            [84, 205, 236, 255],  // 6  cyan
            [224, 222, 234, 255], // 7  white
            [108, 104, 126, 255], // 8  bright black
            [255, 124, 144, 255], // 9  bright red
            [140, 232, 176, 255], // 10 bright green
            [255, 218, 124, 255], // 11 bright yellow
            [144, 194, 255, 255], // 12 bright blue
            [255, 156, 200, 255], // 13 bright magenta
            [126, 226, 248, 255], // 14 bright cyan
            [255, 255, 255, 255], // 15 bright white
        ]
    } else {
        [
            [48, 44, 60, 255],    // 0  black
            [204, 48, 68, 255],   // 1  red
            [28, 134, 78, 255],   // 2  green
            [170, 112, 0, 255],   // 3  yellow
            [35, 108, 204, 255],  // 4  blue
            [214, 40, 110, 255],  // 5  magenta (Refractor pink)
            [0, 126, 160, 255],   // 6  cyan
            [118, 114, 134, 255], // 7  white
            [138, 134, 154, 255], // 8  bright black
            [224, 70, 88, 255],   // 9  bright red
            [42, 160, 96, 255],   // 10 bright green
            [196, 136, 12, 255],  // 11 bright yellow
            [56, 132, 228, 255],  // 12 bright blue
            [236, 72, 140, 255],  // 13 bright magenta
            [16, 152, 188, 255],  // 14 bright cyan
            [36, 34, 48, 255],    // 15 bright white
        ]
    };
    TerminalTheme {
        background: bg,
        foreground: rgba(theme.code),
        cursor: rgba(theme.marker),
        selection: rgba(theme.selection),
        title_muted: rgba(theme.muted),
        ansi,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_dark_and_light_code_themes_to_terminal_themes() {
        let dark = CodeTheme::dark();
        let dark_term = terminal_theme(&dark);
        assert_eq!(dark_term.background, rgba(dark.editor));
        assert_eq!(dark_term.foreground, rgba(dark.code));
        assert_eq!(dark_term.cursor, rgba(dark.marker));
        assert_eq!(dark_term.selection, rgba(dark.selection));

        let light = CodeTheme::light();
        let light_term = terminal_theme(&light);
        assert_eq!(light_term.background, rgba(light.editor));
        assert_eq!(light_term.foreground, rgba(light.code));
        assert_eq!(light_term.cursor, rgba(light.marker));
        assert_ne!(dark_term.ansi[0], light_term.ansi[0]);
    }
}
