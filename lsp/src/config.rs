//! Language server configurations: which program to run, with which arguments, for which files,
//! and what LSP `languageId` and settings each server expects.

use std::path::Path;

use refractor_base::settings::{FilePatternMapping, LspServerSetting, Settings};
use serde_json::{Value, json};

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
    /// Settings of the other sections the server asks for, answered where [`settings_section`](Self::settings_section)
    /// is not the one that is asked: a server that has several, and fails on one that is not there.
    pub sections: Vec<(String, Value)>,
    /// Whether the server is told that the client takes snippets. Some offer no completion to a client that does not. An
    /// item is still put in as plain text, with the caret at its first stop.
    pub snippets: bool,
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
            sections: Vec::new(),
            snippets: false,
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

    /// Adds the settings of a section that the server asks for.
    pub fn with_section(mut self, section: impl Into<String>, settings: Value) -> Self {
        self.sections.push((section.into(), settings));
        self
    }

    /// Tells the server that the client takes snippets.
    pub fn with_snippets(mut self) -> Self {
        self.snippets = true;
        self
    }

    /// What is answered when the server asks for the settings of `section`: what the user wrote for it, else what is
    /// built in, else nothing.
    pub fn section_settings(&self, section: Option<&str>) -> Value {
        let Some(section) = section else {
            return Value::Null;
        };
        let own = (self.settings_section.as_deref() == Some(section))
            .then(|| self.settings.clone())
            .flatten();
        own.or_else(|| {
            self.sections
                .iter()
                .find(|(name, _)| name == section)
                .map(|(_, settings)| settings.clone())
        })
        .unwrap_or(Value::Null)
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
            sections: Vec::new(),
            snippets: false,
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
            sections: Vec::new(),
            snippets: false,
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
            let mut cfg = Self::from_setting(user);
            if let Some(existing) = configs
                .iter_mut()
                .find(|item| item.id.eq_ignore_ascii_case(&cfg.id))
            {
                // What the server needs to work is not something the settings say, and is not lost by changing another thing.
                cfg.snippets = existing.snippets;
                cfg.sections = std::mem::take(&mut existing.sections);
                if cfg.initialization_options.is_none() {
                    cfg.initialization_options = existing.initialization_options.take();
                }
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
            Self::vscode_html(),
            Self::vscode_css(),
        ]
    }

    /// The HTML server of VS Code, which knows the CSS and the JavaScript that is written in a page too.
    fn vscode_html() -> Self {
        Self::new(
            "vscode-html-language-server",
            "vscode-html-language-server",
            &["--stdio"],
            &["html", "htm"],
            "html",
        )
        .with_snippets()
        .with_initialization_options(json!({
            "provideFormatter": true,
            "embeddedLanguages": {"css": true, "javascript": true},
        }))
        // It asks for these four at once, and says nothing of a page where one of them is missing.
        .with_section(
            "html",
            json!({
                "validate": {"scripts": true, "styles": true},
                "suggest": {"html5": true},
                // A gap is one blank line, however many there were.
                "format": {
                    "wrapLineLength": 120,
                    "indentInnerHtml": true,
                    "contentUnformatted": "pre,code,textarea",
                    "preserveNewLines": true,
                    "maxPreserveNewLines": 1,
                },
            }),
        )
        .with_section("css", Self::stylesheet_settings())
        .with_section("javascript", json!({"validate": {"enable": true}, "format": Self::script_format()}))
        .with_section(
            "js/ts",
            json!({"implicitProjectConfig": {"strictNullChecks": false, "experimentalDecorators": false}}),
        )
    }

    /// How a script in a page is formatted. The server takes what is not said for `false`, and takes away the blanks that are there:
    /// `a = b` becomes `a=b`.
    fn script_format() -> Value {
        json!({
            "insertSpaceAfterCommaDelimiter": true,
            "insertSpaceAfterSemicolonInForStatements": true,
            "insertSpaceBeforeAndAfterBinaryOperators": true,
            "insertSpaceAfterKeywordsInControlFlowStatements": true,
            "insertSpaceAfterFunctionKeywordForAnonymousFunctions": true,
            "insertSpaceAfterOpeningAndBeforeClosingNonemptyBraces": true,
            "insertSpaceAfterOpeningAndBeforeClosingEmptyBraces": true,
        })
    }

    /// The CSS server of VS Code, which knows SCSS and Less too.
    fn vscode_css() -> Self {
        Self::new(
            "vscode-css-language-server",
            "vscode-css-language-server",
            &["--stdio"],
            &["css", "scss", "less"],
            "css",
        )
        .with_language_ids(&[("css", "css"), ("scss", "scss"), ("less", "less")])
        .with_snippets()
        .with_initialization_options(json!({"provideFormatter": true}))
        .with_section("css", Self::stylesheet_settings())
        .with_section("scss", Self::stylesheet_settings())
        .with_section("less", Self::stylesheet_settings())
    }

    /// The settings of a stylesheet: it is checked, with the server's own choice of what is wrong.
    fn stylesheet_settings() -> Value {
        json!({"validate": true, "lint": {}, "suggest": {}, "format": {}})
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
            let options = cfg
                .initialization_options
                .unwrap_or(Value::Null);
            assert!(
                ["cargo", "checkOnSave", "lens"]
                    .iter()
                    .all(|key| options.get(key).is_none()),
                "{} should not send rust-analyzer initializationOptions",
                cfg.id
            );
        }
    }

    fn built_in(id: &str) -> ServerConfig {
        ServerConfig::defaults()
            .into_iter()
            .find(|cfg| cfg.id == id)
            .expect("a built-in server")
    }

    #[test]
    fn html_and_css_have_their_servers_and_each_file_its_language() {
        let html = built_in("vscode-html-language-server");
        assert_eq!(html.language_id(Path::new("/site/index.HTM")), "html");
        assert!(html.matches_path(Path::new("/site/index.html")));
        assert!(!html.matches_path(Path::new("/site/style.css")));
        let css = built_in("vscode-css-language-server");
        for (file, language) in [("a.css", "css"), ("a.scss", "scss"), ("a.less", "less")] {
            assert!(css.matches_path(Path::new(file)));
            assert_eq!(css.language_id(Path::new(file)), language);
        }
        assert!(html.snippets && css.snippets, "they complete nothing without");
        assert!(!built_in("rust-analyzer").snippets);
    }

    #[test]
    fn each_section_that_is_asked_for_is_answered_and_what_the_user_wrote_is_before_what_is_built_in() {
        let mut html = built_in("vscode-html-language-server");
        for section in ["css", "html", "javascript", "js/ts"] {
            assert!(html.section_settings(Some(section)).is_object(), "{section}");
        }
        assert_eq!(html.section_settings(Some("other")), Value::Null);
        assert_eq!(html.section_settings(None), Value::Null);
        html = html.with_settings("html", Some(json!({"mine": 1})));
        assert_eq!(html.section_settings(Some("html")), json!({"mine": 1}));
        html = html.with_settings("html", None);
        assert!(html.section_settings(Some("html")).get("validate").is_some());
    }

    #[test]
    fn a_built_in_server_that_the_user_changes_keeps_what_it_needs_to_work() {
        let mut settings = Settings::default();
        let mut mine = built_in("vscode-css-language-server").to_setting();
        mine.command = "/mine/css".into();
        settings.add_lsp_server(mine);
        let css = ServerConfig::from_settings(&settings)
            .into_iter()
            .find(|cfg| cfg.id == "vscode-css-language-server")
            .expect("the server");
        assert_eq!(css.program, "/mine/css");
        assert!(css.snippets);
        assert!(css.section_settings(Some("css")).is_object());
        assert!(css.initialization_options.is_some());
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
