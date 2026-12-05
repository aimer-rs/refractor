mod choice;
mod lsp_detail;
mod lsp_list;
mod lsp_mappings;
mod lsp_section;
mod setting_row;
mod sidebar;
mod stepper;

use self::choice::Choice;
use self::lsp_section::LspSettingsSection;
use self::setting_row::{section_heading, setting_row};
use self::sidebar::SettingsSidebar;
use self::stepper::Stepper;
use crate::components::pad::pad;
use crate::components::rule;
use refractor_base::settings::{AutoSave, Formatter, LinkedErrorVisual, Settings, ThemeMode};
use crate::theme::CodeTheme;
use aimer::style::Theme;
use aimer::{
    AnyWidget, BuildContext, Column, Container, Dimension, Expanded, Icons, ProviderContext,
    ProviderHandle, Row, Scrollable, SizedBox, State, StateView, StatefulWidget, StaticSvg, Widget,
};
use std::rc::Rc;

/// A category of settings shown in the left navigation rail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(self) enum SettingsSection {
    #[default]
    Editor,
    Saving,
    Rust,
    Cargo,
    Appearance,
    LanguageServers,
}

impl SettingsSection {
    /// The sections, in the order the navigation rail lists them.
    pub const ALL: &[SettingsSection] = &[
        SettingsSection::Editor,
        SettingsSection::Saving,
        SettingsSection::Rust,
        SettingsSection::Cargo,
        SettingsSection::Appearance,
        // SettingsSection::LanguageServers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsSection::Editor => "Editor",
            SettingsSection::Saving => "Saving",
            SettingsSection::Rust => "Rust",
            SettingsSection::Cargo => "Cargo",
            SettingsSection::Appearance => "Appearance",
            SettingsSection::LanguageServers => "Language Servers",
        }
    }

    pub fn icon(self) -> &'static StaticSvg {
        match self {
            SettingsSection::Editor => Icons::CODE,
            SettingsSection::Saving => Icons::SAVE,
            SettingsSection::Rust => Icons::WRENCH,
            SettingsSection::Cargo => Icons::PACKAGE,
            SettingsSection::Appearance => Icons::PALETTE,
            SettingsSection::LanguageServers => Icons::CPU,
        }
    }
}

/// What the settings tab shows: a category navigation rail on the left and the selected category's
/// settings on the right. A change is made at once, is drawn by everything that shows it, and is
/// written to the settings file.
#[derive(Clone, StatefulWidget)]
pub struct SettingsPage;

struct SettingsPageState {
    section: SettingsSection,
}

/// Makes `edit` to the settings and keeps them: the editor follows the change, and so does the file.
fn change(store: &ProviderHandle<Settings>, edit: impl FnOnce(&mut Settings)) {
    store.update(edit);
    store.read().save();
}

impl State<SettingsPage> for SettingsPageState {
    fn create(_widget: SettingsPage) -> Self {
        Self {
            section: SettingsSection::default(),
        }
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let section = this.section;
        let updater = this.updater();
        let on_select: Rc<dyn Fn(SettingsSection)> = Rc::new(move |next| {
            updater.set_state(move |state| state.section = next);
        });

        let right_pane: AnyWidget = if section == SettingsSection::LanguageServers {
            Container::new()
                .color(theme.editor)
                .child(LspSettingsSection)
                .boxed()
        } else {
            let content = section_content(section, ctx, theme);
            Container::new()
                .color(theme.editor)
                .padding(pad(20, 28, 20, 28))
                .child(Scrollable::new().child(content))
                .boxed()
        };

        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(
                Row::new().children([
                    SettingsSidebar::new(section, on_select).boxed(),
                    rule::vertical(theme.divider).boxed(),
                    Expanded::new().child(right_pane).boxed(),
                ]),
            )
    }
}

fn section_content(section: SettingsSection, ctx: &BuildContext, theme: CodeTheme) -> Column<AnyWidget> {
    let store = ProviderHandle::<Settings>::of(ctx);
    let mut rows: Vec<AnyWidget> = vec![section_heading(section.label(), theme).boxed()];
    rows.extend(match section {
        SettingsSection::Editor => editor_rows(ctx, store, theme),
        SettingsSection::Saving => saving_rows(ctx, store, theme),
        SettingsSection::Rust => rust_rows(ctx, store, theme),
        SettingsSection::Cargo => cargo_rows(ctx, store, theme),
        SettingsSection::Appearance => appearance_rows(ctx, store, theme),
        SettingsSection::LanguageServers => vec![LspSettingsSection.boxed()],
    });
    Column::new().children(rows)
}

fn editor_rows(
    ctx: &BuildContext,
    store: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> Vec<AnyWidget> {
    let (font_size, tab_spaces, line_width, formatter) =
        ctx.select::<Settings, (u32, usize, usize, Formatter)>(|settings| {
            (
                settings.font_size(),
                settings.tab_spaces(),
                settings.line_width(),
                settings.formatter(),
            )
        });

    let font_store = store.clone();
    let font = Stepper::new(
        font_size as i64,
        *Settings::FONT_SIZES.start() as i64..=*Settings::FONT_SIZES.end() as i64,
        "px",
        Rc::new(move |size| change(&font_store, |settings| settings.set_font_size(size as u32))),
    );

    let tab_store = store.clone();
    let tab = Stepper::new(
        tab_spaces as i64,
        *Settings::TAB_SPACES.start() as i64..=*Settings::TAB_SPACES.end() as i64,
        "spaces",
        Rc::new(move |spaces| {
            change(&tab_store, |settings| {
                settings.set_tab_spaces(spaces as usize)
            })
        }),
    );

    let width_store = store.clone();
    let width = Stepper::new(
        line_width as i64,
        *Settings::LINE_WIDTHS.start() as i64..=*Settings::LINE_WIDTHS.end() as i64,
        "cols",
        Rc::new(move |width| {
            change(&width_store, |settings| {
                settings.set_line_width(width as usize)
            })
        }),
    )
    .step(10);

    let formatter_way = Choice::new(
        Formatter::ALL.iter().map(|way| way.label()).collect(),
        Formatter::ALL
            .iter()
            .position(|candidate| *candidate == formatter)
            .unwrap_or(0),
        Rc::new(move |index| {
            change(&store, |settings| {
                settings.set_formatter(Formatter::ALL[index])
            })
        }),
    );

    vec![
        setting_row(
            "Font size",
            "The size of code, in logical pixels.",
            font,
            theme,
        )
        .boxed(),
        setting_row(
            "Tab width",
            "How many spaces the Tab key types.",
            tab,
            theme,
        )
        .boxed(),
        setting_row(
            "Line width",
            "The column that Reformat Code wraps the text of a Markdown file at.",
            width,
            theme,
        )
        .boxed(),
        setting_row(
            "Formatter",
            "How the active file is formatted: try the language server first and fall back, or use one.",
            formatter_way,
            theme,
        )
        .boxed(),
    ]
}

fn saving_rows(
    ctx: &BuildContext,
    store: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> Vec<AnyWidget> {
    let (auto_save, auto_save_delay) =
        ctx.select::<Settings, (AutoSave, u64)>(|settings| {
            (settings.auto_save(), settings.auto_save_delay_ms())
        });

    let save_store = store.clone();
    let save_way = Choice::new(
        AutoSave::ALL.iter().map(|way| way.label()).collect(),
        AutoSave::ALL
            .iter()
            .position(|candidate| *candidate == auto_save)
            .unwrap_or(0),
        Rc::new(move |index| {
            change(&save_store, |settings| {
                settings.set_auto_save(AutoSave::ALL[index])
            })
        }),
    );

    let save_delay = Stepper::new(
        auto_save_delay as i64,
        *Settings::AUTO_SAVE_DELAYS_MS.start() as i64
            ..=*Settings::AUTO_SAVE_DELAYS_MS.end() as i64,
        "ms",
        Rc::new(move |delay| {
            change(&store, |settings| {
                settings.set_auto_save_delay_ms(delay as u64)
            })
        }),
    )
    .step(100);

    vec![
        setting_row(
            "Auto save",
            "Saves a file that was changed, and checks the project when it does: off, a while after the last change, or when the editor loses the focus.",
            save_way,
            theme,
        )
        .boxed(),
        setting_row(
            "Auto save delay",
            "How long after the last change the file is saved, when auto save is after a delay.",
            save_delay,
            theme,
        )
        .boxed(),
    ]
}

fn rust_rows(
    ctx: &BuildContext,
    store: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> Vec<AnyWidget> {
    let visual = ctx.select::<Settings, LinkedErrorVisual>(|settings| settings.linked_error_visual());
    let choice = Choice::new(
        LinkedErrorVisual::ALL.iter().map(|way| way.label()).collect(),
        LinkedErrorVisual::ALL
            .iter()
            .position(|candidate| *candidate == visual)
            .unwrap_or(0),
        Rc::new(move |index| {
            change(&store, |settings| {
                settings.set_linked_error_visual(LinkedErrorVisual::ALL[index])
            })
        }),
    );

    vec![
        setting_row(
            "Linked error visual",
            "How an error about several places, such as a borrow that does not live long enough, is shown while the pointer or the caret is on it.",
            choice,
            theme,
        )
        .boxed(),
    ]
}

fn cargo_rows(
    ctx: &BuildContext,
    store: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> Vec<AnyWidget> {
    let auto_nav = ctx.select::<Settings, bool>(|settings| {
        settings.cargo_auto_navigate_first_error()
    });
    let choice = Choice::new(
        vec!["On", "Off"],
        if auto_nav { 0 } else { 1 },
        Rc::new(move |index| {
            change(&store, |settings| {
                settings.set_cargo_auto_navigate_first_error(index == 0);
            });
        }),
    );

    vec![
        setting_row(
            "Auto-navigate to first error",
            "Automatically jump to the first error in the editor when `cargo check` finishes.",
            choice,
            theme,
        )
        .boxed(),
    ]
}

fn appearance_rows(
    ctx: &BuildContext,
    store: ProviderHandle<Settings>,
    theme: CodeTheme,
) -> Vec<AnyWidget> {
    let mode = ctx.select::<Settings, ThemeMode>(|settings| settings.theme());
    let icons = ThemeMode::ALL
        .iter()
        .map(|candidate| match candidate {
            ThemeMode::Dark => Icons::MOON,
            ThemeMode::Light => Icons::SUN,
        })
        .collect();
    let appearance = Choice::icons(
        icons,
        ThemeMode::ALL
            .iter()
            .position(|candidate| *candidate == mode)
            .unwrap_or(0),
        Rc::new(move |index| {
            change(&store, |settings| {
                settings.set_theme(ThemeMode::ALL[index])
            })
        }),
    );

    vec![
        setting_row(
            "Theme",
            "The colors of the editor and of the window around it.",
            appearance,
            theme,
        )
        .boxed(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_sections_cover_editor_saving_appearance_and_language_servers_in_order() {
        assert_eq!(SettingsSection::default(), SettingsSection::Editor);
        assert_eq!(
            SettingsSection::ALL,
            [
                SettingsSection::Editor,
                SettingsSection::Saving,
                SettingsSection::Rust,
                SettingsSection::Cargo,
                SettingsSection::Appearance,
                SettingsSection::LanguageServers,
            ]
        );
        assert_eq!(
            SettingsSection::ALL.map(SettingsSection::label),
            ["Editor", "Saving", "Rust", "Cargo", "Appearance", "Language Servers"]
        );
    }
}
