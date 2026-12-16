use aimer::input::button::ButtonVisualState;
use refractor_base::settings::ThemeMode;
use aimer::{Color, Theme};

/// The colors of the editor. Derives `Theme` so `AnimatedTheme` can provide it to the tree.
///
/// There is a dark theme and a light one, chosen in the settings: the syntax colors in
/// [`refractor_text::syntax::SyntaxPalette`] are chosen for the backgrounds of the one they are named after.
#[derive(Clone, Copy, Debug, PartialEq, Theme)]
pub struct CodeTheme {
    /// The strips along the top and the bottom: the tabs and the status bar.
    pub bar: Color,
    /// The file tree.
    pub sidebar: Color,
    /// The code, and what is behind it.
    pub editor: Color,
    /// Lines between things.
    pub divider: Color,
    /// Text that is not code: file names and the status.
    pub text: Color,
    pub muted: Color,
    /// Changed files and what is selected: the color of a name that git says is modified.
    pub accent: Color,
    /// The line that marks the tab being edited.
    pub marker: Color,
    /// The background of the open file in the tree.
    pub selected: Color,
    /// The background of what the pointer is over.
    pub hover: Color,
    /// The color of code that has no syntax color.
    pub code: Color,
    pub line_number: Color,
    pub line_number_active: Color,
    /// The band behind the line the caret is on.
    pub current_line: Color,
    pub selection: Color,
    /// A file git sees as deleted.
    pub deleted: Color,
    /// Something went wrong.
    pub warning: Color,
    /// Nothing is wrong: the language server has nothing against the file.
    pub success: Color,
    /// Something may be: the warnings of the language server.
    pub caution: Color,
    /// What can be pressed in the text: the counts of usages after a definition. The pink of the app.
    pub link: Color,
    /// The same under the pointer: brighter, and drawn underlined.
    pub link_hover: Color,
    /// The text of an inlay hint, such as the type of a name that the language server infers.
    pub hint_text: Color,
    /// The pill an inlay hint is drawn in.
    pub hint_background: Color,
    /// The line under what the language server says is an error: red.
    pub error_line: Color,
    /// The line under what it says is a warning: yellow.
    pub warning_line: Color,
    /// The line under what it says is worth saying and not worth worrying about, a weak warning: quieter than the others.
    pub weak_line: Color,
    /// The mark of what the compiler advises about a problem: gold.
    pub advice: Color,
    pub info: Color,
    pub no_problem: Color,
}

impl CodeTheme {
    /// How round the corners of a selection in code are, in logical pixels: the lines of a selection run into each other.
    pub const SELECTION_RADIUS: f32 = 4.0;
    /// The colors for `mode`.
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    /// The color of the indent guide at `level`, cycling through [`refractor_text::syntax::SyntaxPalette`]'s rainbow levels
    /// and interpolating between the dark and light palettes as the theme transitions.
    pub fn indent_guide(&self, level: usize) -> Color {
        use refractor_text::syntax::SyntaxPalette;

        let dark_r = f32::from(Self::dark().sidebar.to_rgba().0);
        let light_r = f32::from(Self::light().sidebar.to_rgba().0);
        let current_r = f32::from(self.sidebar.to_rgba().0);
        let t = ((current_r - dark_r) / (light_r - dark_r)).clamp(0.0, 1.0);
        SyntaxPalette::dark()
            .rainbow(level)
            .lerp(SyntaxPalette::light().rainbow(level), t)
    }

    pub fn dark() -> Self {
        Self {
            bar: Color::Rgb(11, 11, 16),
            sidebar: Color::Rgb(15, 0, 8),
            editor: Color::Rgb(15, 10, 13),
            divider: Color::Rgb(34, 33, 45),
            text: Color::Rgb(232, 230, 240),
            muted: Color::Rgb(160, 0, 99),
            accent: Color::Rgb(84, 205, 236),
            marker: Color::Rgb(255, 92, 150),
            selected: Color::Rgb(107, 1, 54),
            hover: Color::Rgba(252, 3, 177, 16),
            code: Color::Rgb(236, 235, 242),
            line_number: Color::Rgb(98, 96, 118),
            line_number_active: Color::Rgb(228, 226, 238),
            current_line: Color::Rgb(250, 24, 156).with_alpha(0.025),
            selection: Color::Rgb(255, 92, 150).with_alpha(0.32),
            deleted: Color::Rgb(238, 108, 108),
            warning: Color::Rgb(240, 124, 112),
            success: Color::Rgb(112, 200, 152),
            caution: Color::Rgb(236, 190, 96),
            link: Color::Rgba(255, 52, 170, 169),
            link_hover: Color::Rgb(255, 156, 196),
            hint_text: Color::Rgb(238, 190, 212),
            hint_background: Color::Rgb(255, 92, 150).with_alpha(0.30),
            error_line: Color::Rgb(242, 78, 78),
            warning_line: Color::Rgb(244, 200, 60),
            weak_line: Color::Rgb(128, 146, 184),
            advice: Color::Rgb(255, 196, 46),
            info: Color::Rgb(43, 134, 252),
            no_problem: Color::Rgb(0, 255, 0)
            
        }
    }

    /// The same roles on a white page: the same pinks and blues, darkened until the text on them reads.
    pub fn light() -> Self {
        Self {
            bar: Color::Rgb(240, 239, 245),
            sidebar: Color::Rgb(246, 245, 250),
            editor: Color::Rgb(255, 255, 255),
            divider: Color::Rgb(220, 218, 230),
            text: Color::Rgb(36, 34, 48),
            muted: Color::Rgb(150, 20, 100),
            accent: Color::Rgb(0, 120, 160),
            marker: Color::Rgb(214, 40, 110),
            selected: Color::Rgb(236, 216, 244),
            hover: Color::Rgb(0, 0, 0).with_alpha(0.06),
            code: Color::Rgb(36, 34, 48),
            line_number: Color::Rgb(160, 158, 176),
            line_number_active: Color::Rgb(40, 38, 52),
            current_line: Color::Rgb(250, 24, 156).with_alpha(0.05),
            selection: Color::Rgb(214, 40, 110).with_alpha(0.24),
            deleted: Color::Rgb(200, 50, 50),
            warning: Color::Rgb(200, 60, 50),
            success: Color::Rgb(30, 130, 80),
            caution: Color::Rgb(170, 110, 0),
            link: Color::Rgb(214, 40, 110),
            link_hover: Color::Rgb(250, 30, 130),
            hint_text: Color::Rgb(150, 30, 90),
            hint_background: Color::Rgb(214, 40, 110).with_alpha(0.12),
            error_line: Color::Rgb(214, 36, 36),
            warning_line: Color::Rgb(206, 150, 0),
            weak_line: Color::Rgb(104, 120, 160),
            advice: Color::Rgb(184, 134, 11),
            info: Color::Rgb(35, 108, 204),
            no_problem: Color::Rgb(0, 168, 0)
        }
    }
    
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::settings::ThemeMode;

    /// The docs crate sits below this one and draws inline code in the marker's pink, so it keeps its own copy of the
    /// color: this is what stops the two from drifting apart.
    #[test]
    fn the_markdown_marker_is_the_marker_of_the_theme() {
        assert_eq!(
            refractor_docs::markdown::marker_color(ThemeMode::Dark),
            CodeTheme::dark().marker
        );
        assert_eq!(
            refractor_docs::markdown::marker_color(ThemeMode::Light),
            CodeTheme::light().marker
        );
    }
}
