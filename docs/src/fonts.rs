//! The families of fonts that text is set in: Inter for the window and JetBrains Mono for code.
//!
//! Registering them is the app's, since the files are listed in its `Aimer.toml`; this is what finds them again by name.

use aimer::FontFamily;
use aimer::style::TextStyle;

/// The name the code font is registered by.
pub const CODE: &str = "JetBrains Mono";
/// The name the font of the window is registered by.
pub const UI: &str = "Inter";

/// The family code is set in: JetBrains Mono, or the generic monospace font if it is not registered.
pub fn code_family() -> FontFamily {
    aimer::FontRegistry::family(CODE).unwrap_or(FontFamily::MONOSPACE)
}

/// The family the window is set in: Inter, or the generic sans-serif font if it is not registered.
pub fn ui_family() -> FontFamily {
    aimer::FontRegistry::family(UI).unwrap_or(FontFamily::SANS_SERIF)
}

/// A text style for the window's own text, in Inter. Every piece of text that is not code starts
/// from this, since the framework has no way to change the font of all of it at once.
pub fn ui() -> TextStyle {
    TextStyle::new().font_family(ui_family())
}
