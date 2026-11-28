//! Tree-sitter grammars and cached highlight queries for every language provided by `arborium`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use arborium::tree_sitter::{Language as TsLanguage, Query};
use refractor_base::language::Language;

/// A compiled tree-sitter language and its highlights (and optional injections) queries, shared
/// across highlighters so a language's queries are compiled at most once per process.
pub(crate) struct CompiledGrammar {
    pub(crate) app_language: Language,
    pub(crate) language: TsLanguage,
    pub(crate) query: Query,
    pub(crate) injections: Option<CompiledInjections>,
}

/// Compiled `injections.scm` query with pre-computed capture indices for `@injection.content` and
/// `@injection.language`.
pub(crate) struct CompiledInjections {
    pub(crate) query: Query,
    pub(crate) content_idx: Option<u32>,
    pub(crate) language_idx: Option<u32>,
}

static CACHE: OnceLock<RwLock<HashMap<Language, Option<Arc<CompiledGrammar>>>>> = OnceLock::new();

/// Returns the cached compiled grammar for `language`, compiling its highlights query on first use.
/// Returns `None` for [`Language::PlainText`] or if an upstream `arborium` highlights query fails
/// to compile against its grammar.
pub(crate) fn compiled(language: Language) -> Option<Arc<CompiledGrammar>> {
    let cache = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(found) = cache
        .read()
        .expect("grammar cache lock is not poisoned")
        .get(&language)
    {
        return found.clone();
    }

    let entry = raw(language).and_then(|(ts_language, highlights, injections_src)| {
        let query = Query::new(&ts_language, highlights).ok()?;
        let injections = (!injections_src.is_empty())
            .then(|| compile_injections(&ts_language, injections_src))
            .flatten();
        Some(Arc::new(CompiledGrammar {
            app_language: language,
            language: ts_language,
            query,
            injections,
        }))
    });

    let mut guard = cache
        .write()
        .expect("grammar cache lock is not poisoned");
    guard.entry(language).or_insert(entry).clone()
}

fn compile_injections(ts_language: &TsLanguage, source: &str) -> Option<CompiledInjections> {
    let query = Query::new(ts_language, source).ok()?;
    let mut content_idx = None;
    let mut language_idx = None;
    for (i, name) in query.capture_names().iter().enumerate() {
        match *name {
            "injection.content" => content_idx = Some(i as u32),
            "injection.language" => language_idx = Some(i as u32),
            _ => {}
        }
    }
    content_idx?;
    Some(CompiledInjections {
        query,
        content_idx,
        language_idx,
    })
}

/// The raw tree-sitter language, highlights query, and injections query bundled by `arborium` for
/// `language`.
fn raw(language: Language) -> Option<(TsLanguage, &'static str, &'static str)> {
    macro_rules! lang {
        ($module:ident) => {
            Some((
                arborium::$module::language().into(),
                &arborium::$module::HIGHLIGHTS_QUERY,
                &arborium::$module::INJECTIONS_QUERY,
            ))
        };
    }

    match language {
        // Language::Ada => lang!(lang_ada),
        // Language::Agda => lang!(lang_agda),
        // Language::Asciidoc => lang!(lang_asciidoc),
        // Language::Asm => lang!(lang_asm),
        // Language::Awk => lang!(lang_awk),
        // Language::Bash => lang!(lang_bash),
        // Language::Batch => lang!(lang_batch),
        // Language::C => lang!(lang_c),
        // Language::CSharp => lang!(lang_c_sharp),
        // Language::Caddy => lang!(lang_caddy),
        // Language::Capnp => lang!(lang_capnp),
        // Language::Cedar => lang!(lang_cedar),
        // Language::CedarSchema => lang!(lang_cedarschema),
        // Language::Clojure => lang!(lang_clojure),
        // Language::Cmake => lang!(lang_cmake),
        // Language::Cobol => lang!(lang_cobol),
        // Language::CommonLisp => lang!(lang_commonlisp),
        // Language::Cpp => lang!(lang_cpp),
        // Language::Css => lang!(lang_css),
        // Language::D => lang!(lang_d),
        // Language::Dart => lang!(lang_dart),
        // Language::Devicetree => lang!(lang_devicetree),
        // Language::Diff => lang!(lang_diff),
        // Language::Dockerfile => lang!(lang_dockerfile),
        // Language::Dot => lang!(lang_dot),
        // Language::Elisp => lang!(lang_elisp),
        // Language::Elixir => lang!(lang_elixir),
        // Language::Elm => lang!(lang_elm),
        // Language::Erlang => lang!(lang_erlang),
        // Language::Fish => lang!(lang_fish),
        // Language::FSharp => lang!(lang_fsharp),
        // Language::Gitattributes => lang!(lang_gitattributes),
        // Language::Gleam => lang!(lang_gleam),
        // Language::Glsl => lang!(lang_glsl),
        // Language::Go => lang!(lang_go),
        // Language::Graphql => lang!(lang_graphql),
        // Language::Groovy => lang!(lang_groovy),
        // Language::Haskell => lang!(lang_haskell),
        // Language::Hcl => lang!(lang_hcl),
        // Language::Hlsl => lang!(lang_hlsl),
        // Language::Html => lang!(lang_html),
        // Language::Idris => lang!(lang_idris),
        // Language::Ini => lang!(lang_ini),
        // Language::Java => lang!(lang_java),
        // Language::Javascript => lang!(lang_javascript),
        // Language::Jinja2 => lang!(lang_jinja2),
        // Language::Jq => lang!(lang_jq),
        // Language::Jsdoc => lang!(lang_jsdoc),
        // Language::Json => lang!(lang_json),
        // Language::Julia => lang!(lang_julia),
        // Language::Just => lang!(lang_just),
        // Language::Kconfig => lang!(lang_kconfig),
        // Language::Kdl => lang!(lang_kdl),
        // Language::Kotlin => lang!(lang_kotlin),
        // Language::Lean => lang!(lang_lean),
        // Language::Lua => lang!(lang_lua),
        // Language::Make => lang!(lang_make),
        // Language::Markdown => lang!(lang_markdown),
        // Language::Matlab => lang!(lang_matlab),
        // Language::Meson => lang!(lang_meson),
        // Language::Nginx => lang!(lang_nginx),
        // Language::Ninja => lang!(lang_ninja),
        // Language::Nix => lang!(lang_nix),
        // Language::Objc => lang!(lang_objc),
        // Language::Ocaml => lang!(lang_ocaml),
        // Language::Odin => lang!(lang_odin),
        // Language::Perl => lang!(lang_perl),
        // Language::Php => lang!(lang_php),
        // Language::Postscript => lang!(lang_postscript),
        // Language::Powershell => lang!(lang_powershell),
        // Language::Prolog => lang!(lang_prolog),
        // Language::Proto => lang!(lang_proto),
        // Language::Python => lang!(lang_python),
        // Language::Query => lang!(lang_query),
        // Language::R => lang!(lang_r),
        Language::Regex => lang!(lang_regex),
        // Language::Rego => lang!(lang_rego),
        // Language::Rescript => lang!(lang_rescript),
        // Language::Ron => lang!(lang_ron),
        // Language::Ruby => lang!(lang_ruby),
        Language::Rust => lang!(lang_rust),
        // Language::Scala => lang!(lang_scala),
        // Language::Scheme => lang!(lang_scheme),
        // Language::Scss => lang!(lang_scss),
        // Language::Solidity => lang!(lang_solidity),
        // Language::Sparql => lang!(lang_sparql),
        // Language::Sql => lang!(lang_sql),
        // Language::SshConfig => lang!(lang_ssh_config),
        // Language::Starlark => lang!(lang_starlark),
        // Language::Styx => lang!(lang_styx),
        // Language::Svelte => lang!(lang_svelte),
        // Language::Swift => lang!(lang_swift),
        // Language::Textproto => lang!(lang_textproto),
        // Language::Thrift => lang!(lang_thrift),
        // Language::Tlaplus => lang!(lang_tlaplus),
        Language::Toml => lang!(lang_toml),
        // Language::Tsx => lang!(lang_tsx),
        // Language::Typescript => lang!(lang_typescript),
        // Language::Typst => lang!(lang_typst),
        // Language::Uiua => lang!(lang_uiua),
        // Language::Vb => lang!(lang_vb),
        // Language::Verilog => lang!(lang_verilog),
        // Language::Vhdl => lang!(lang_vhdl),
        // Language::Vim => lang!(lang_vim),
        // Language::Vue => lang!(lang_vue),
        // Language::Wit => lang!(lang_wit),
        // Language::X86Asm => lang!(lang_x86asm),
        // Language::Xml => lang!(lang_xml),
        // Language::Yaml => lang!(lang_yaml),
        // Language::Yuri => lang!(lang_yuri),
        // Language::Zig => lang!(lang_zig),
        // Language::Zsh => lang!(lang_zsh),
        _ => None,
    }
}
