//! Language server configurations: which program to run, with which arguments, for which files,
//! and what LSP `languageId` and settings each server expects.

use std::path::Path;

use refractor_base::settings::{FilePatternMapping, LspServerSetting, Settings};
use serde_json::Value;

use crate::protocol;

/// Configuration for one language server program.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    /// Stable identifier for this server (e.g. `"rust-analyzer"`, `"pyright"`).
    pub id: String,
    /// Program name or path to spawn.
    pub program: String,
    /// Command-line arguments passed when spawning `program` (e.g. `["--stdio"]`).
    pub args: Vec<String>,
    /// File extensions (lowercase, without leading dot) handled by this server.
    pub extensions: Vec<String>,
    /// Explicit mapping from lowercase file extension to LSP `languageId`.
    /// Extensions not listed here fall back to [`default_language_id`](Self::default_language_id).
    pub language_ids: Vec<(String, String)>,
    /// Fallback LSP `languageId` when an extension is not in [`language_ids`](Self::language_ids).
    pub default_language_id: String,
    /// Static `initializationOptions` sent in the `initialize` request.
    pub initialization_options: Option<Value>,
    /// Experimental client capabilities sent in `initialize.capabilities.experimental`.
    pub experimental_capabilities: Option<Value>,
    /// Configuration section answered for `workspace/configuration` requests.
    pub settings_section: Option<String>,
    /// Static settings returned for [`settings_section`](Self::settings_section).
    pub settings: Option<Value>,
    /// Whether this server is `rust-analyzer`, enabling Cargo target overrides and
    /// `rust-analyzer/reloadWorkspace`.
    pub rust_analyzer: bool,
}

impl ServerConfig {
    /// Creates a minimal configuration for a standard LSP server.
    pub fn new(
        id: impl Into<String>,
        program: impl Into<String>,
        args: &[&str],
        extensions: &[&str],
        default_language_id: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            program: program.into(),
            args: args
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect(),
            extensions: extensions
                .iter()
                .map(|ext| ext.to_ascii_lowercase())
                .collect(),
            language_ids: Vec::new(),
            default_language_id: default_language_id.into(),
            initialization_options: None,
            experimental_capabilities: None,
            settings_section: None,
            settings: None,
            rust_analyzer: false,
        }
    }

    /// Adds explicit extension-to-`languageId` overrides.
    pub fn with_language_ids(mut self, pairs: &[(&str, &str)]) -> Self {
        self.language_ids = pairs
            .iter()
            .map(|(ext, lang)| (ext.to_ascii_lowercase(), (*lang).to_owned()))
            .collect();
        self
    }

    /// Sets the `workspace/configuration` section name and optional static settings.
    pub fn with_settings(mut self, section: impl Into<String>, settings: Option<Value>) -> Self {
        self.settings_section = Some(section.into());
        self.settings = settings;
        self
    }

    /// Sets `initializationOptions` sent in `initialize`.
    pub fn with_initialization_options(mut self, options: Value) -> Self {
        self.initialization_options = Some(options);
        self
    }

    /// Whether this server handles the file at `path`, matched case-insensitively by extension.
    pub fn matches_path(&self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            return false;
        };
        self.extensions
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(ext))
    }

    /// The LSP `languageId` to send in `textDocument/didOpen` for `path`.
    pub fn language_id(&self, path: &Path) -> &str {
        if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
            if let Some((_, lang)) = self
                .language_ids
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(ext))
            {
                return lang.as_str();
            }
        }
        &self.default_language_id
    }

    /// The built-in configuration for `rust-analyzer`.
    pub fn rust_analyzer() -> Self {
        Self {
            id: "rust-analyzer".to_owned(),
            program: "rust-analyzer".to_owned(),
            args: Vec::new(),
            extensions: vec!["rs".to_owned()],
            language_ids: Vec::new(),
            default_language_id: "rust".to_owned(),
            initialization_options: Some(protocol::rust_analyzer_options(None)),
            experimental_capabilities: Some(protocol::rust_analyzer_experimental()),
            settings_section: Some("rust-analyzer".to_owned()),
            settings: None,
            rust_analyzer: true,
        }
    }

    /// Returns the `*.ext` -> `languageId` mappings for display/editing in the Settings UI.
    pub fn pattern_mappings(&self) -> Vec<FilePatternMapping> {
        self.extensions
            .iter()
            .map(|ext| {
                let language_id = self
                    .language_ids
                    .iter()
                    .find(|(candidate, _)| candidate.eq_ignore_ascii_case(ext))
                    .map(|(_, lang)| lang.clone())
                    .unwrap_or_else(|| self.default_language_id.clone());
                FilePatternMapping {
                    pattern: format!("*.{ext}"),
                    language_id,
                }
            })
            .collect()
    }

    /// Converts this config into a persistable [`LspServerSetting`] (for editing a built-in server).
    pub fn to_setting(&self) -> LspServerSetting {
        LspServerSetting {
            name: self.id.clone(),
            command: self.program.clone(),
            args: self.args.clone(),
            extensions: self.extensions.clone(),
            language_id: self.default_language_id.clone(),
            mappings: self.pattern_mappings(),
            settings_section: self.settings_section.clone(),
            settings_json: self
                .settings
                .as_ref()
                .and_then(|val| serde_json::to_string_pretty(val).ok()),
        }
    }

    /// Converts a user-configured [`LspServerSetting`] into a [`ServerConfig`].
    pub fn from_setting(setting: &LspServerSetting) -> Self {
        let is_ra = setting
            .name
            .eq_ignore_ascii_case("rust-analyzer")
            || setting
                .name
                .eq_ignore_ascii_case("Rust Language Server")
            || setting.command.ends_with("rust-analyzer");
        let mut extensions: Vec<String> = Vec::new();
        let mut language_ids: Vec<(String, String)> = Vec::new();

        if !setting.mappings.is_empty() {
            for mapping in &setting.mappings {
                let ext = mapping
                    .pattern
                    .trim()
                    .trim_start_matches('*')
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                if ext.is_empty() {
                    continue;
                }
                if !extensions
                    .iter()
                    .any(|existing| existing == &ext)
                {
                    extensions.push(ext.clone());
                }
                let lang = mapping.language_id.trim();
                if !lang.is_empty() {
                    language_ids.push((ext, lang.to_owned()));
                }
            }
        } else {
            extensions = setting
                .extensions
                .iter()
                .map(|ext| {
                    ext.trim()
                        .trim_start_matches('.')
                        .to_ascii_lowercase()
                })
                .filter(|ext| !ext.is_empty())
                .collect();
        }

        let default_language_id = if !setting.language_id.trim().is_empty() {
            setting.language_id.trim().to_owned()
        } else if let Some((_, lang)) = language_ids.first() {
            lang.clone()
        } else {
            extensions
                .first()
                .cloned()
                .unwrap_or_else(|| setting.name.clone())
        };

        let parsed_settings = setting
            .settings_json
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .and_then(|text| serde_json::from_str::<Value>(text).ok());

        Self {
            id: setting.name.clone(),
            program: setting.command.clone(),
            args: setting.args.clone(),
            extensions,
            language_ids,
            default_language_id,
            initialization_options: if is_ra {
                Some(protocol::rust_analyzer_options(None))
            } else {
                parsed_settings.clone()
            },
            experimental_capabilities: is_ra.then(protocol::rust_analyzer_experimental),
            settings_section: setting
                .settings_section
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| is_ra.then(|| "rust-analyzer".to_owned())),
            settings: parsed_settings,
            rust_analyzer: is_ra,
        }
    }

    /// Merges built-in defaults with user overrides from [`Settings`], filtering out disabled
    /// built-in servers and applying user-defined servers (replacing built-ins with the same id).
    pub fn from_settings(settings: &Settings) -> Vec<Self> {
        let mut configs: Vec<Self> = Self::defaults()
            .into_iter()
            .filter(|cfg| {
                !settings
                    .disabled_lsp_servers()
                    .iter()
                    .any(|disabled| disabled.eq_ignore_ascii_case(&cfg.id))
            })
            .collect();
        for user in settings.lsp_servers() {
            let cfg = Self::from_setting(user);
            if let Some(existing) = configs
                .iter_mut()
                .find(|item| item.id.eq_ignore_ascii_case(&cfg.id))
            {
                *existing = cfg;
            } else {
                configs.push(cfg);
            }
        }
        configs
    }

    /// Built-in language server configurations supported out of the box.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::rust_analyzer(),
            Self::new(
                "typescript-language-server",
                "typescript-language-server",
                &["--stdio"],
                &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"],
                "typescript",
            )
            .with_language_ids(&[
                ("ts", "typescript"),
                ("mts", "typescript"),
                ("cts", "typescript"),
                ("tsx", "typescriptreact"),
                ("js", "javascript"),
                ("mjs", "javascript"),
                ("cjs", "javascript"),
                ("jsx", "javascriptreact"),
            ]),
            Self::new(
                "pyright",
                "pyright-langserver",
                &["--stdio"],
                &["py", "pyi"],
                "python",
            )
            .with_settings("python", None),
            Self::new("gopls", "gopls", &[], &["go"], "go").with_settings("gopls", None),
            Self::new(
                "clangd",
                "clangd",
                &[],
                &["c", "h", "cpp", "cc", "cxx", "hpp", "hh", "hxx"],
                "cpp",
            )
            .with_language_ids(&[("c", "c")]),
            Self::new("zls", "zls", &[], &["zig"], "zig"),
            Self::new(
                "lua-language-server",
                "lua-language-server",
                &[],
                &["lua"],
                "lua",
            )
            .with_settings("Lua", None),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_extensions_case_insensitively_and_resolves_language_ids() {
        let defaults = ServerConfig::defaults();
        let ts = defaults
            .iter()
            .find(|cfg| cfg.id == "typescript-language-server")
            .expect("typescript server in defaults");
        assert!(ts.matches_path(Path::new("/app/index.ts")));
        assert!(ts.matches_path(Path::new("/app/App.TSX")));
        assert!(!ts.matches_path(Path::new("/app/main.rs")));
        assert_eq!(ts.language_id(Path::new("/app/index.ts")), "typescript");
        assert_eq!(ts.language_id(Path::new("/app/App.tsx")), "typescriptreact");
        assert_eq!(ts.language_id(Path::new("/app/util.js")), "javascript");
        assert_eq!(
            ts.language_id(Path::new("/app/View.JSX")),
            "javascriptreact"
        );

        let clangd = defaults
            .iter()
            .find(|cfg| cfg.id == "clangd")
            .expect("clangd in defaults");
        assert_eq!(clangd.language_id(Path::new("/app/main.c")), "c");
        assert_eq!(clangd.language_id(Path::new("/app/main.cpp")), "cpp");
        assert_eq!(clangd.language_id(Path::new("/app/main.h")), "cpp");
    }

    #[test]
    fn rust_analyzer_profile_has_rust_flag_and_options() {
        let ra = ServerConfig::rust_analyzer();
        assert!(ra.rust_analyzer);
        assert!(ra.matches_path(Path::new("src/main.rs")));
        assert_eq!(ra.language_id(Path::new("src/main.rs")), "rust");
        assert!(ra.initialization_options.is_some());
        assert!(ra.experimental_capabilities.is_some());
        assert_eq!(ra.settings_section.as_deref(), Some("rust-analyzer"));
    }

    #[test]
    fn non_rust_defaults_do_not_send_rust_analyzer_options() {
        for cfg in ServerConfig::defaults()
            .into_iter()
            .filter(|cfg| !cfg.rust_analyzer)
        {
            assert!(
                cfg.experimental_capabilities.is_none(),
                "{} should not send rust-analyzer experimental capabilities",
                cfg.id
            );
            assert!(
                cfg.initialization_options.is_none(),
                "{} should not send rust-analyzer initializationOptions",
                cfg.id
            );
        }
    }

    #[test]
    fn from_settings_merges_custom_overrides_and_filters_disabled_builtins() {
        let mut settings = Settings::default();
        settings.disable_lsp_server("gopls");
        settings.add_lsp_server(LspServerSetting {
            name: "pyright".into(),
            command: "/custom/pyright".into(),
            args: vec!["--stdio".into()],
            extensions: vec!["py".into()],
            language_id: "python".into(),
            mappings: Vec::new(),
            settings_section: None,
            settings_json: None,
        });
        settings.add_lsp_server(LspServerSetting {
            name: "elixir-ls".into(),
            command: "elixir-ls".into(),
            args: vec![],
            extensions: vec!["ex".into(), "exs".into()],
            language_id: "elixir".into(),
            mappings: Vec::new(),
            settings_section: None,
            settings_json: None,
        });

        let configs = ServerConfig::from_settings(&settings);
        assert!(configs.iter().all(|cfg| cfg.id != "gopls"));
        let py = configs
            .iter()
            .find(|cfg| cfg.id == "pyright")
            .expect("overridden pyright");
        assert_eq!(py.program, "/custom/pyright");
        let ex = configs
            .iter()
            .find(|cfg| cfg.id == "elixir-ls")
            .expect("added custom server");
        assert!(ex.matches_path(Path::new("/app/lib/mod.ex")));
        assert_eq!(ex.language_id(Path::new("/app/lib/mod.exs")), "elixir");
    }
}
