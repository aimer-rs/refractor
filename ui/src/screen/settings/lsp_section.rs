//! The Language Servers settings section: a master-detail view for inspecting, adding, editing,
//! and removing language servers without leaving the settings screen.

use std::path::PathBuf;

use aimer::decoration::Decoration;
use aimer::input::TextEditingController;
use aimer::input::button::Button;
use aimer::input::input::TextField;
use aimer::style::{
    BorderRadius, BorderSlice, BorderStyle, BoxBorder, LayoutSpacing, TextStyle, Theme,
};
use aimer::{
    AnyWidget, BuildContext, Color, Container, Dimension, Expanded, ProviderContext,
    ProviderHandle, Row, SizedBox, State, StateUpdater, StateView, StatefulWidget, Widget,
};
use refractor_base::settings::{FilePatternMapping, LspServerSetting, Settings};
use refractor_lsp::{ServerConfig, locate};
use refractor_workspace::workspace::{Workspace, notifier};

use super::change;
use super::lsp_detail::{detail_panel, empty_detail_panel};
use super::lsp_list::server_list_panel;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;

/// Tabs shown in the right-hand server detail pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DetailTab {
    #[default]
    General,
    Mappings,
    Configuration,
}

impl DetailTab {
    pub const ALL: [Self; 3] = [Self::General, Self::Mappings, Self::Configuration];

    pub fn label(self, mapping_count: usize) -> String {
        match self {
            Self::General => "General".to_owned(),
            Self::Mappings => format!("Mappings ({mapping_count})"),
            Self::Configuration => "Configuration".to_owned(),
        }
    }
}

/// Origin of a server entry in the list, used for badges and Reset/Disable/Remove actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServerOrigin {
    /// Stock built-in configuration.
    Builtin,
    /// Built-in server overridden by a user entry in `settings.toml`.
    ModifiedBuiltin,
    /// Purely user-defined custom server.
    Custom,
}

/// Resolved display metadata for one configured server in the list.
#[derive(Clone)]
pub(super) struct ServerEntry {
    pub config: ServerConfig,
    pub origin: ServerOrigin,
    pub resolved_path: Option<PathBuf>,
}

/// Master-detail settings view for adding, removing, and configuring language servers.
#[derive(Clone, StatefulWidget)]
pub struct LspSettingsSection;

pub(super) struct LspSettingsSectionState {
    pub selected_id: Option<String>,
    pub is_draft: bool,
    pub tab: DetailTab,
    /// Currently loaded server ID in the form controllers so switching selection reloads them.
    pub loaded_id: Option<String>,
    pub name: TextEditingController,
    pub command: TextEditingController,
    pub args: TextEditingController,
    pub section: TextEditingController,
    pub config_json: TextEditingController,
    /// Editable pattern rows for the currently selected server or draft.
    pub mappings: Vec<FilePatternMapping>,
    pub selected_mapping: Option<usize>,
    pub mapping_pattern: TextEditingController,
    pub mapping_lang: TextEditingController,
    pub error: Option<String>,
    pub notice: Option<String>,
}

impl LspSettingsSectionState {
    pub fn load_from_config(&mut self, cfg: &ServerConfig) {
        self.is_draft = false;
        self.loaded_id = Some(cfg.id.clone());
        self.name.set_text(&cfg.id);
        self.command.set_text(&cfg.program);
        self.args.set_text(&cfg.args.join(" "));
        self.section
            .set_text(cfg.settings_section.as_deref().unwrap_or(""));
        let json_text = cfg
            .settings
            .as_ref()
            .and_then(|v| serde_json::to_string_pretty(v).ok())
            .unwrap_or_default();
        self.config_json.set_text(&json_text);
        self.mappings = cfg.pattern_mappings();
        self.selected_mapping = None;
        self.mapping_pattern.set_text("");
        self.mapping_lang.set_text("");
        self.error = None;
        self.notice = None;
    }

    pub fn start_draft(&mut self, existing_names: &[String]) {
        let draft_name = next_draft_name(existing_names);
        self.is_draft = true;
        self.selected_id = None;
        self.loaded_id = None;
        self.tab = DetailTab::General;
        self.name.set_text(&draft_name);
        self.command.set_text("");
        self.args.set_text("");
        self.section.set_text("");
        self.config_json.set_text("");
        self.mappings.clear();
        self.selected_mapping = None;
        self.mapping_pattern.set_text("");
        self.mapping_lang.set_text("");
        self.error = None;
        self.notice = None;
    }

    pub fn commit_active_mapping_edit(&mut self) {
        if let Some(idx) = self.selected_mapping
            && let Some(row) = self.mappings.get_mut(idx)
        {
            row.pattern = self
                .mapping_pattern
                .value()
                .text()
                .trim()
                .to_owned();
            row.language_id = self
                .mapping_lang
                .value()
                .text()
                .trim()
                .to_owned();
        }
    }

    pub fn select_mapping_row(&mut self, index: Option<usize>) {
        self.selected_mapping = index;
        if let Some(idx) = index
            && let Some(row) = self.mappings.get(idx)
        {
            self.mapping_pattern.set_text(&row.pattern);
            self.mapping_lang.set_text(&row.language_id);
        } else {
            self.mapping_pattern.set_text("");
            self.mapping_lang.set_text("");
        }
    }
}

impl State<LspSettingsSection> for LspSettingsSectionState {
    fn create(_widget: LspSettingsSection) -> Self {
        let mut state = Self {
            selected_id: None,
            is_draft: false,
            tab: DetailTab::default(),
            loaded_id: None,
            name: TextEditingController::new(),
            command: TextEditingController::new(),
            args: TextEditingController::new(),
            section: TextEditingController::new(),
            config_json: TextEditingController::new(),
            mappings: Vec::new(),
            selected_mapping: None,
            mapping_pattern: TextEditingController::new(),
            mapping_lang: TextEditingController::new(),
            error: None,
            notice: None,
        };
        let initial = Settings::load();
        if let Some(first) = ServerConfig::from_settings(&initial).first() {
            state.selected_id = Some(first.id.clone());
            state.load_from_config(first);
        }
        state
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let settings_store = ProviderHandle::<Settings>::of(ctx);
        let workspace_store = ProviderHandle::<Workspace>::of(ctx);
        let (custom_servers, disabled_builtins) = ctx
            .select::<Settings, (Vec<LspServerSetting>, Vec<String>)>(|settings| {
                (
                    settings.lsp_servers().to_vec(),
                    settings.disabled_lsp_servers().to_vec(),
                )
            });

        let snapshot = settings_store.read().clone();
        let entries = resolve_entries(&snapshot, &custom_servers);

        let selected_entry = if this.is_draft {
            None
        } else {
            this.selected_id
                .as_deref()
                .and_then(|id| {
                    entries
                        .iter()
                        .find(|entry| entry.config.id.eq_ignore_ascii_case(id))
                })
                .or_else(|| entries.first())
                .cloned()
        };

        // Sync form controllers whenever selection switches to another server (e.g. after removal or reset).
        if !this.is_draft
            && let Some(entry) = &selected_entry
            && this.loaded_id.as_deref() != Some(entry.config.id.as_str())
            && let Some(venus) = aimer::Venus::current()
        {
            let cfg_clone = entry.config.clone();
            let updater = this.updater();
            venus.spawn(async move {
                updater.try_set_state(move |state| {
                    if !state.is_draft {
                        state.selected_id = Some(cfg_clone.id.clone());
                        state.load_from_config(&cfg_clone);
                    }
                });
            });
        }

        let left_panel = server_list_panel(
            &entries,
            this.is_draft,
            selected_entry
                .as_ref()
                .map(|e| e.config.id.as_str()),
            disabled_builtins.len(),
            this.updater(),
            settings_store,
            workspace_store,
            theme,
        );

        let existing_names: Vec<String> = entries
            .iter()
            .map(|e| e.config.id.clone())
            .collect();
        let right_panel: AnyWidget = if this.is_draft {
            detail_panel(
                &this,
                None,
                &existing_names,
                this.updater(),
                settings_store,
                workspace_store,
                theme,
            )
            .boxed()
        } else if let Some(entry) = selected_entry {
            detail_panel(
                &this,
                Some(&entry),
                &existing_names,
                this.updater(),
                settings_store,
                workspace_store,
                theme,
            )
            .boxed()
        } else {
            empty_detail_panel(theme).boxed()
        };

        SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .box_child(Row::new().children([
                left_panel.boxed(),
                rule::vertical(theme.divider).boxed(),
                Expanded::new().child(right_panel).boxed(),
            ]))
    }
}

/// Resolves active server configs with their origin (built-in, overridden, custom) and `PATH` lookup.
fn resolve_entries(settings: &Settings, custom_servers: &[LspServerSetting]) -> Vec<ServerEntry> {
    let defaults = ServerConfig::defaults();
    let path_env = std::env::var_os("PATH");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    ServerConfig::from_settings(settings)
        .into_iter()
        .map(|config| {
            let is_builtin = defaults
                .iter()
                .any(|d| d.id.eq_ignore_ascii_case(&config.id));
            let is_custom = custom_servers
                .iter()
                .any(|u| u.name.eq_ignore_ascii_case(&config.id));
            let origin = match (is_builtin, is_custom) {
                (true, true) => ServerOrigin::ModifiedBuiltin,
                (true, false) => ServerOrigin::Builtin,
                (false, _) => ServerOrigin::Custom,
            };
            let resolved_path = (!config.program.trim().is_empty())
                .then(|| locate::find(&config.program, path_env.clone(), home.as_deref()))
                .flatten();
            ServerEntry {
                config,
                origin,
                resolved_path,
            }
        })
        .collect()
}

pub(super) fn next_draft_name(existing_names: &[String]) -> String {
    let mut idx = 1usize;
    loop {
        let candidate = if idx == 1 {
            "New Language Server".to_owned()
        } else {
            format!("New Language Server {idx}")
        };
        if !existing_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        idx += 1;
    }
}

pub(super) fn apply_settings_and_reload(
    settings_store: &ProviderHandle<Settings>,
    workspace_store: &ProviderHandle<Workspace>,
    edit: impl FnOnce(&mut Settings),
) {
    change(settings_store, edit);
    let updated = settings_store.read().clone();
    let notify = notifier(workspace_store);
    workspace_store.update(|space| space.reconfigure_lsp(&updated, notify));
}

pub(super) fn validate_and_build_setting(
    is_draft: bool,
    existing_names: &[String],
    name_raw: &str,
    command_raw: &str,
    args_raw: &str,
    section_raw: &str,
    json_raw: &str,
    mappings: Vec<FilePatternMapping>,
) -> Result<(LspServerSetting, Vec<FilePatternMapping>), String> {
    let name = name_raw.trim().to_owned();
    if name.is_empty() {
        return Err("Server name cannot be empty.".to_owned());
    }
    if is_draft
        && existing_names
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&name))
    {
        return Err(format!("A server named \"{name}\" already exists."));
    }

    let command = command_raw.trim().to_owned();
    if command.is_empty() {
        return Err("Executable command cannot be empty.".to_owned());
    }

    let args: Vec<String> = args_raw
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let section_trimmed = section_raw.trim();
    let settings_section = (!section_trimmed.is_empty()).then(|| section_trimmed.to_owned());

    let json_trimmed = json_raw.trim();
    if !json_trimmed.is_empty() && serde_json::from_str::<serde_json::Value>(json_trimmed).is_err()
    {
        return Err("Settings JSON is not valid JSON.".to_owned());
    }
    let settings_json = (!json_trimmed.is_empty()).then(|| json_trimmed.to_owned());

    let cleaned_mappings: Vec<FilePatternMapping> = mappings
        .into_iter()
        .filter(|m| !m.pattern.trim().is_empty())
        .collect();
    let extensions: Vec<String> = cleaned_mappings
        .iter()
        .map(|m| {
            m.pattern
                .trim()
                .trim_start_matches('*')
                .trim_start_matches('.')
                .to_ascii_lowercase()
        })
        .filter(|e| !e.is_empty())
        .collect();
    let language_id = cleaned_mappings
        .first()
        .map(|m| m.language_id.clone())
        .unwrap_or_default();

    let entry = LspServerSetting {
        name,
        command,
        args,
        extensions,
        language_id,
        mappings: cleaned_mappings.clone(),
        settings_section,
        settings_json,
    };
    Ok((entry, cleaned_mappings))
}

pub(super) fn save_current_server(
    original_id: Option<&str>,
    is_draft: bool,
    existing_names: &[String],
    name_ctrl: &TextEditingController,
    cmd_ctrl: &TextEditingController,
    args_ctrl: &TextEditingController,
    section_ctrl: &TextEditingController,
    json_ctrl: &TextEditingController,
    mut mappings: Vec<FilePatternMapping>,
    selected_mapping: Option<usize>,
    map_pat_ctrl: &TextEditingController,
    map_lang_ctrl: &TextEditingController,
    updater: &StateUpdater<LspSettingsSectionState>,
    settings_store: &ProviderHandle<Settings>,
    workspace_store: &ProviderHandle<Workspace>,
) {
    if let Some(idx) = selected_mapping
        && let Some(row) = mappings.get_mut(idx)
    {
        row.pattern = map_pat_ctrl.value().text().trim().to_owned();
        row.language_id = map_lang_ctrl.value().text().trim().to_owned();
    }

    let (entry, cleaned_mappings) = match validate_and_build_setting(
        is_draft,
        existing_names,
        &name_ctrl.value().text(),
        &cmd_ctrl.value().text(),
        &args_ctrl.value().text(),
        &section_ctrl.value().text(),
        &json_ctrl.value().text(),
        mappings,
    ) {
        Ok(result) => result,
        Err(message) => {
            updater.set_state(move |state| {
                state.error = Some(message);
                state.notice = None;
            });
            return;
        }
    };

    let saved_name = entry.name.clone();
    let renamed_from = original_id
        .filter(|old| !old.eq_ignore_ascii_case(&saved_name))
        .map(str::to_owned);

    apply_settings_and_reload(settings_store, workspace_store, move |settings| {
        if let Some(old_id) = renamed_from {
            let removed = settings.remove_lsp_server(&old_id);
            if !removed
                || ServerConfig::defaults()
                    .iter()
                    .any(|d| d.id.eq_ignore_ascii_case(&old_id))
            {
                settings.disable_lsp_server(&old_id);
            }
        }
        settings.add_lsp_server(entry);
    });

    let notice_text = if is_draft {
        format!("Added \"{saved_name}\" and reloaded language servers.")
    } else {
        "Saved changes and reloaded language servers.".to_owned()
    };
    updater.set_state(move |state| {
        state.is_draft = false;
        state.selected_id = Some(saved_name.clone());
        state.loaded_id = Some(saved_name);
        state.mappings = cleaned_mappings;
        state.error = None;
        state.notice = Some(notice_text);
    });
}

pub(super) fn divider_border(theme: CodeTheme) -> BoxBorder {
    BoxBorder::all(
        BorderSlice::new()
            .color(theme.divider)
            .style(BorderStyle::Solid)
            .stroke(1.0),
    )
}

pub(super) fn code_style(size: u32, color: Color) -> TextStyle {
    TextStyle::new()
        .font_family(fonts::code_family())
        .font_size(size)
        .color(color)
}

pub(super) fn input_box(
    controller: TextEditingController,
    theme: CodeTheme,
    monospace: bool,
) -> impl Widget + use<> {
    let style = if monospace {
        code_style(12, theme.text)
    } else {
        fonts::ui().font_size(12).color(theme.text)
    };
    SizedBox::new()
        .width(Dimension::Percent(100.0))
        .height(32)
        .box_child(
            Container::new()
                .decoration([
                    BorderRadius::all(6).notype(),
                    theme.sidebar.notype(),
                    divider_border(theme).notype(),
                ])
                .child(
                    TextField::new()
                        .controller(controller)
                        .text_style(style)
                        .decoration(Color::Transparent)
                        .padding(LayoutSpacing::new().left(10).right(10).top(7)),
                ),
        )
}

pub(super) fn subtle_button(
    child_builder: impl Fn(bool) -> AnyWidget + 'static,
    border: Option<BoxBorder>,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> impl Widget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state| {
            let bg = if state.is_hovered {
                theme.hover
            } else {
                Color::Transparent
            };
            let mut decs = vec![BorderRadius::all(6).notype(), bg.notype()];
            if let Some(border) = border {
                decs.push(border.notype());
            }
            Container::new()
                .padding(crate::components::pad::pad(5, 10, 5, 10))
                .decoration(decs)
                .child(child_builder(state.is_hovered))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_draft_name_avoids_existing_names_case_insensitively() {
        assert_eq!(next_draft_name(&[]), "New Language Server");
        assert_eq!(
            next_draft_name(&["new language server".to_owned()]),
            "New Language Server 2"
        );
        assert_eq!(
            next_draft_name(&[
                "New Language Server".to_owned(),
                "New Language Server 2".to_owned(),
            ]),
            "New Language Server 3"
        );
    }

    #[test]
    fn validation_rejects_empty_name_empty_command_duplicates_and_bad_json() {
        let existing = vec!["rust-analyzer".to_owned()];

        assert!(
            validate_and_build_setting(true, &existing, "  ", "pylsp", "", "", "", vec![]).is_err()
        );
        assert!(
            validate_and_build_setting(
                true,
                &existing,
                "RUST-ANALYZER",
                "rust-analyzer",
                "",
                "",
                "",
                vec![],
            )
            .is_err()
        );
        assert!(
            validate_and_build_setting(true, &existing, "my-lsp", "   ", "", "", "", vec![])
                .is_err()
        );
        assert!(
            validate_and_build_setting(
                true,
                &existing,
                "my-lsp",
                "my-lsp-bin",
                "",
                "",
                "{not json",
                vec![],
            )
            .is_err()
        );

        let (entry, cleaned) = validate_and_build_setting(
            true,
            &existing,
            "my-py",
            "pyright-langserver",
            "--stdio --verbose",
            "python",
            r#"{"analysis": true}"#,
            vec![
                FilePatternMapping {
                    pattern: "*.py".to_owned(),
                    language_id: "python".to_owned(),
                },
                FilePatternMapping {
                    pattern: "  ".to_owned(),
                    language_id: "ignored".to_owned(),
                },
            ],
        )
        .expect("valid custom server");
        assert_eq!(entry.name, "my-py");
        assert_eq!(entry.command, "pyright-langserver");
        assert_eq!(entry.args, vec!["--stdio", "--verbose"]);
        assert_eq!(entry.extensions, vec!["py"]);
        assert_eq!(entry.language_id, "python");
        assert_eq!(entry.settings_section.as_deref(), Some("python"));
        assert_eq!(cleaned.len(), 1);
    }
}
