//! The status bar's name of the workspace that is shown, and how many others are open.

use aimer::style::Theme;
use aimer::text::Text;
use aimer::{BuildContext, Container, StatelessWidget, Widget};

use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// `ureq`, or `ureq (1)` with one more workspace open.
#[derive(Clone, StatelessWidget)]
pub struct WorkspaceLabel {
    text: String,
}

impl WorkspaceLabel {
    /// The space on each side of the text.
    pub const PADDING: u32 = 6;

    pub fn new(name: &str, others: usize) -> Self {
        Self {
            text: Self::text(name, others),
        }
    }

    /// What is written for the workspace `name` with `others` more open.
    pub fn text(name: &str, others: usize) -> String {
        match others {
            0 => name.to_owned(),
            _ => format!("{name} ({others})"),
        }
    }
}

impl StatelessWidget for WorkspaceLabel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        Container::new()
            .margin(pad(4, 0, 4, 0))
            .padding(pad(2, Self::PADDING, 2, Self::PADDING))
            .child(Text::new(self.text.clone()).text_style(fonts::ui().font_size(12).color(theme.text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_others_are_counted_after_the_name_when_there_are_any() {
        assert_eq!(WorkspaceLabel::text("Ureq", 1), "Ureq (1)");
        assert_eq!(WorkspaceLabel::text("ureq", 3), "ureq (3)");
        assert_eq!(WorkspaceLabel::text("ureq", 0), "ureq");
    }
}
