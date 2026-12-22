//! The status bar's name of the workspace that is shown, and how many others are open. Pressing it lists what can be
//! switched to.

use aimer::decoration::Decoration;
use aimer::input::button::Button;
use aimer::style::{BorderRadius, Theme};
use aimer::text::Text;
use aimer::{BuildContext, Color, Container, ProviderHandle, StatelessWidget, Widget};
use refractor_workspace::actions::Action;
use refractor_workspace::workspace::Workspace;

use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;

/// `ureq`, or `ureq +1` with one more workspace open.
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
            _ => format!("{name} +{others}"),
        }
    }
}

impl StatelessWidget for WorkspaceLabel {
    fn build(&self, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let store = ProviderHandle::<Workspace>::of(ctx);
        let text = self.text.clone();
        Button::new()
            .no_decor()
            .on_press(move || {
                // Not while the store is read: what opens the list reads it.
                let launcher = store.read().run_launcher();
                launcher.launch(Action::SWITCHER.to_owned());
            })
            .build(move |state| {
                Container::new()
                    .margin(pad(4, 0, 4, 0))
                    .padding(pad(2, Self::PADDING, 2, Self::PADDING))
                    .decoration([
                        BorderRadius::all(4).notype(),
                        if state.is_hovered {
                            theme.hover
                        } else {
                            Color::Transparent
                        }
                        .notype(),
                    ])
                    .child(
                        Text::new(text.clone())
                            .text_style(fonts::ui().font_size(12).color(theme.text)),
                    )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_others_are_counted_after_the_name_when_there_are_any() {
        assert_eq!(WorkspaceLabel::text("Ureq", 1), "Ureq +1");
        assert_eq!(WorkspaceLabel::text("ureq", 3), "ureq +3");
        assert_eq!(WorkspaceLabel::text("ureq", 0), "ureq");
    }
}
