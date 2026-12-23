//! What a file is written in.

use std::path::Path;

macro_rules! define_languages {
    (
        $(
            $variant:ident => ($id:literal, $label:literal, $comment:expr)
        ),* $(,)?
    ) => {
        /// What a file is written in, which decides how it is colored.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Language {
            $( $variant, )*
            PlainText,
        }

        impl Language {
            /// Every language backed by an `arborium` tree-sitter grammar.
            pub const ARBORIUM: &'static [Self] = &[
                $( Self::$variant, )*
            ];

            /// The canonical `arborium` language identifier, or `None` for plain text.
            pub const fn arborium_id(self) -> Option<&'static str> {
                match self {
                    $( Self::$variant => Some($id), )*
                    Self::PlainText => None,
                }
            }

            /// The language with canonical `arborium` identifier `id`, if one exists.
            pub fn from_arborium_id(id: &str) -> Option<Self> {
                match id {
                    $( $id => Some(Self::$variant), )*
                    _ => None,
                }
            }

            /// What begins a line comment in the language, where it has a line comment that the
            /// commenting shortcut can make.
            pub const fn line_comment(self) -> Option<&'static str> {
                match self {
                    $( Self::$variant => $comment, )*
                    Self::PlainText => None,
                }
            }

            /// The name shown in the status bar.
            pub const fn label(self) -> &'static str {
                match self {
                    $( Self::$variant => $label, )*
                    Self::PlainText => "Plain Text",
                }
            }
        }
    };
}

/// What a comment that is not of one line is written between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockMarks {
    pub open: &'static str,
    pub close: &'static str,
}

impl Language {
    /// What a comment is written between in a language that has no line comment, where the commenting shortcut can make one.
    pub const fn block_comment(self) -> Option<BlockMarks> {
        match self {
            Self::Css => Some(BlockMarks {
                open: "/*",
                close: "*/",
            }),
            Self::Html => Some(BlockMarks {
                open: "<!--",
                close: "-->",
            }),
            _ => None,
        }
    }
}

define_languages! {
    Ada => ("ada", "Ada", Some("--")),
    Agda => ("agda", "Agda", Some("--")),
    Asciidoc => ("asciidoc", "AsciiDoc", Some("//")),
    Asm => ("asm", "Assembly", Some(";")),
    Awk => ("awk", "AWK", Some("#")),
    Bash => ("bash", "Bash", Some("#")),
    Batch => ("batch", "Batch", Some("REM")),
    C => ("c", "C", Some("//")),
    CSharp => ("c-sharp", "C#", Some("//")),
    Caddy => ("caddy", "Caddyfile", Some("#")),
    Capnp => ("capnp", "Cap'n Proto", Some("#")),
    Cedar => ("cedar", "Cedar", Some("//")),
    CedarSchema => ("cedarschema", "Cedar Schema", Some("//")),
    Clojure => ("clojure", "Clojure", Some(";")),
    Cmake => ("cmake", "CMake", Some("#")),
    Cobol => ("cobol", "COBOL", Some("*>")),
    CommonLisp => ("commonlisp", "Common Lisp", Some(";")),
    Cpp => ("cpp", "C++", Some("//")),
    Css => ("css", "CSS", None),
    D => ("d", "D", Some("//")),
    Dart => ("dart", "Dart", Some("//")),
    Devicetree => ("devicetree", "Device Tree", Some("//")),
    Diff => ("diff", "Diff", None),
    Dockerfile => ("dockerfile", "Dockerfile", Some("#")),
    Dot => ("dot", "DOT/Graphviz", Some("//")),
    Elisp => ("elisp", "Emacs Lisp", Some(";")),
    Elixir => ("elixir", "Elixir", Some("#")),
    Elm => ("elm", "Elm", Some("--")),
    Erlang => ("erlang", "Erlang", Some("%")),
    Fish => ("fish", "Fish", Some("#")),
    FSharp => ("fsharp", "F#", Some("//")),
    Gitattributes => ("gitattributes", ".gitattributes", Some("#")),
    Gleam => ("gleam", "Gleam", Some("//")),
    Glsl => ("glsl", "GLSL", Some("//")),
    Go => ("go", "Go", Some("//")),
    Graphql => ("graphql", "GraphQL", Some("#")),
    Groovy => ("groovy", "Groovy", Some("//")),
    Haskell => ("haskell", "Haskell", Some("--")),
    Hcl => ("hcl", "HCL", Some("#")),
    Hlsl => ("hlsl", "HLSL", Some("//")),
    Html => ("html", "HTML", None),
    Idris => ("idris", "Idris", Some("--")),
    Ini => ("ini", "INI", Some(";")),
    Java => ("java", "Java", Some("//")),
    Javascript => ("javascript", "JavaScript", Some("//")),
    Jinja2 => ("jinja2", "Jinja2", None),
    Jq => ("jq", "jq", Some("#")),
    Jsdoc => ("jsdoc", "JSDoc", None),
    Json => ("json", "JSON", None),
    Julia => ("julia", "Julia", Some("#")),
    Just => ("just", "Just", Some("#")),
    Kconfig => ("kconfig", "Kconfig", Some("#")),
    Kdl => ("kdl", "KDL", Some("//")),
    Kotlin => ("kotlin", "Kotlin", Some("//")),
    Lean => ("lean", "Lean", Some("--")),
    Lua => ("lua", "Lua", Some("--")),
    Make => ("make", "Make", Some("#")),
    Markdown => ("markdown", "Markdown", None),
    Matlab => ("matlab", "MATLAB", Some("%")),
    Meson => ("meson", "Meson", Some("#")),
    Nginx => ("nginx", "nginx", Some("#")),
    Ninja => ("ninja", "Ninja", Some("#")),
    Nix => ("nix", "Nix", Some("#")),
    Objc => ("objc", "Objective-C", Some("//")),
    Ocaml => ("ocaml", "OCaml", None),
    Odin => ("odin", "Odin", Some("//")),
    Perl => ("perl", "Perl", Some("#")),
    Php => ("php", "PHP", Some("//")),
    Postscript => ("postscript", "PostScript", Some("%")),
    Powershell => ("powershell", "PowerShell", Some("#")),
    Prolog => ("prolog", "Prolog", Some("%")),
    Proto => ("proto", "Protocol Buffers", Some("//")),
    Python => ("python", "Python", Some("#")),
    Query => ("query", "Tree-sitter Query", Some(";")),
    R => ("r", "R", Some("#")),
    Regex => ("regex", "Regular Expression", None),
    Rego => ("rego", "Rego", Some("#")),
    Rescript => ("rescript", "ReScript", Some("//")),
    Ron => ("ron", "RON", Some("//")),
    Ruby => ("ruby", "Ruby", Some("#")),
    Rust => ("rust", "Rust", Some("//")),
    Scala => ("scala", "Scala", Some("//")),
    Scheme => ("scheme", "Scheme", Some(";")),
    Scss => ("scss", "SCSS", Some("//")),
    Solidity => ("solidity", "Solidity", Some("//")),
    Sparql => ("sparql", "SPARQL", Some("#")),
    Sql => ("sql", "SQL", Some("--")),
    SshConfig => ("ssh-config", "SSH Config", Some("#")),
    Starlark => ("starlark", "Starlark", Some("#")),
    Styx => ("styx", "Styx", Some("//")),
    Svelte => ("svelte", "Svelte", None),
    Swift => ("swift", "Swift", Some("//")),
    Textproto => ("textproto", "Text Proto", Some("#")),
    Thrift => ("thrift", "Thrift", Some("//")),
    Tlaplus => ("tlaplus", "TLA+", Some("\\*")),
    Toml => ("toml", "TOML", Some("#")),
    Tsx => ("tsx", "TSX", Some("//")),
    Typescript => ("typescript", "TypeScript", Some("//")),
    Typst => ("typst", "Typst", Some("//")),
    Uiua => ("uiua", "Uiua", Some("#")),
    Vb => ("vb", "Visual Basic", Some("'")),
    Verilog => ("verilog", "Verilog", Some("//")),
    Vhdl => ("vhdl", "VHDL", Some("--")),
    Vim => ("vim", "Vimscript", Some("\"")),
    Vue => ("vue", "Vue", None),
    Wit => ("wit", "WIT", Some("//")),
    X86Asm => ("x86asm", "x86 Assembly", Some(";")),
    Xml => ("xml", "XML", None),
    Yaml => ("yaml", "YAML", Some("#")),
    Yuri => ("yuri", "Yuri", Some("//")),
    Zig => ("zig", "Zig", Some("//")),
    Zsh => ("zsh", "Zsh", Some("#")),
}

impl Language {
    /// The marker of a line comment in Rust.
    pub const RUST_LINE_COMMENT: &'static str = "//";
    /// What begins a comment in TOML.
    pub const TOML_LINE_COMMENT: &'static str = "#";

    /// The language of a file called `path`, by its well-known filename or extension.
    pub fn of_path(path: &Path) -> Self {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if let Some(lang) = Self::of_filename(name, path) {
                return lang;
            }
        }
        let Some(extension) = path
            .extension()
            .and_then(|extension| extension.to_str())
        else {
            return Self::PlainText;
        };
        Self::of_extension(extension)
    }

    /// Matches well-known filenames and dotfiles that either have no extension or whose whole name
    /// determines the language.
    fn of_filename(name: &str, path: &Path) -> Option<Self> {
        let parent_name = || {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|p| p.to_str())
        };
        match name {
            "Cargo.lock" | "rust-toolchain" => return Some(Self::Toml),
            "config" if parent_name() == Some(".cargo") => return Some(Self::Toml),
            "config" if parent_name() == Some(".ssh") => return Some(Self::SshConfig),
            "Makefile" | "makefile" | "GNUmakefile" => return Some(Self::Make),
            "Dockerfile" | "dockerfile" | "Containerfile" | "containerfile" => {
                return Some(Self::Dockerfile);
            }
            "CMakeLists.txt" => return Some(Self::Cmake),
            "Justfile" | "justfile" | ".justfile" => return Some(Self::Just),
            "Caddyfile" | "caddyfile" => return Some(Self::Caddy),
            ".gitattributes" => return Some(Self::Gitattributes),
            "meson.build" | "meson_options.txt" | "meson.options" => return Some(Self::Meson),
            "Kconfig" => return Some(Self::Kconfig),
            "BUILD" | "BUILD.bazel" | "WORKSPACE" | "WORKSPACE.bazel" => {
                return Some(Self::Starlark);
            }
            "ssh_config" | "sshd_config" => return Some(Self::SshConfig),
            "nginx.conf" => return Some(Self::Nginx),
            ".bashrc" | ".bash_profile" | ".bash_aliases" | ".profile" => {
                return Some(Self::Bash);
            }
            ".zshrc" | ".zprofile" | ".zshenv" | ".zlogin" | ".zlogout" => {
                return Some(Self::Zsh);
            }
            _ => {}
        }
        if name.starts_with("Dockerfile.") || name.starts_with("Containerfile.") {
            return Some(Self::Dockerfile);
        }
        None
    }

    /// Matches a file extension (case-insensitively) to a language.
    fn of_extension(extension: &str) -> Self {
        let lower = extension.to_ascii_lowercase();
        match lower.as_str() {
            "ada" | "adb" | "ads" => Self::Ada,
            "agda" => Self::Agda,
            "adoc" | "asciidoc" => Self::Asciidoc,
            "asm" | "assembly" | "s" => Self::Asm,
            "awk" => Self::Awk,
            "bash" | "sh" | "shell" | "bats" => Self::Bash,
            "bat" | "batch" | "cmd" => Self::Batch,
            "c" | "h" => Self::C,
            "c-sharp" | "cs" | "csharp" | "csx" => Self::CSharp,
            "caddy" => Self::Caddy,
            "capnp" => Self::Capnp,
            "cedar" => Self::Cedar,
            "cedarschema" => Self::CedarSchema,
            "clj" | "cljc" | "cljs" | "clojure" | "edn" => Self::Clojure,
            "cmake" => Self::Cmake,
            "cbl" | "cob" | "cobol" | "cpy" => Self::Cobol,
            "cl" | "commonlisp" | "lisp" => Self::CommonLisp,
            "c++" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "ipp" | "tpp" => Self::Cpp,
            "css" => Self::Css,
            "d" | "dlang" => Self::D,
            "dart" => Self::Dart,
            "devicetree" | "dts" | "dtsi" => Self::Devicetree,
            "diff" | "patch" => Self::Diff,
            "docker" | "dockerfile" => Self::Dockerfile,
            "dot" | "gv" => Self::Dot,
            "el" | "elisp" | "emacs-lisp" => Self::Elisp,
            "elixir" | "ex" | "exs" => Self::Elixir,
            "elm" => Self::Elm,
            "erl" | "erlang" | "hrl" => Self::Erlang,
            "fish" => Self::Fish,
            "f#" | "fs" | "fsharp" | "fsi" | "fsx" => Self::FSharp,
            "gitattributes" => Self::Gitattributes,
            "gleam" => Self::Gleam,
            "comp" | "frag" | "geom" | "glsl" | "tesc" | "tese" | "vert" => Self::Glsl,
            "go" | "golang" => Self::Go,
            "gql" | "graphql" => Self::Graphql,
            "groovy" | "gsh" | "gvy" | "gy" => Self::Groovy,
            "haskell" | "hs" | "lhs" => Self::Haskell,
            "hcl" | "terraform" | "tf" | "tfvars" => Self::Hcl,
            "fx" | "hlsl" | "hlsli" => Self::Hlsl,
            "htm" | "html" => Self::Html,
            "idr" | "idris" => Self::Idris,
            "cfg" | "conf" | "ini" => Self::Ini,
            "java" => Self::Java,
            "cjs" | "javascript" | "js" | "jsx" | "mjs" => Self::Javascript,
            "j2" | "jinja" | "jinja2" => Self::Jinja2,
            "jq" => Self::Jq,
            "jsdoc" => Self::Jsdoc,
            "geojson" | "json" | "json5" | "jsonc" | "jsonl" => Self::Json,
            "jl" | "julia" => Self::Julia,
            "just" => Self::Just,
            "kconfig" => Self::Kconfig,
            "kdl" => Self::Kdl,
            "kotlin" | "kt" | "kts" => Self::Kotlin,
            "lean" => Self::Lean,
            "lua" => Self::Lua,
            "mak" | "make" | "mk" => Self::Make,
            "markdown" | "md" | "mdx" => Self::Markdown,
            "m" | "matlab" => Self::Matlab,
            "meson" => Self::Meson,
            "nginx" => Self::Nginx,
            "ninja" => Self::Ninja,
            "nix" => Self::Nix,
            "mm" | "objc" | "objective-c" => Self::Objc,
            "ml" | "mli" | "ocaml" => Self::Ocaml,
            "odin" => Self::Odin,
            "perl" | "pl" | "pm" => Self::Perl,
            "php" => Self::Php,
            "postscript" | "ps" => Self::Postscript,
            "powershell" | "ps1" | "psd1" | "psm1" | "pwsh" => Self::Powershell,
            "pro" | "prolog" => Self::Prolog,
            "proto" | "protobuf" => Self::Proto,
            "py" | "py3" | "pyi" | "python" | "python3" | "pyw" => Self::Python,
            "query" | "scm" => Self::Query,
            "r" | "rlang" => Self::R,
            "regex" => Self::Regex,
            "opa" | "rego" => Self::Rego,
            "res" | "rescript" => Self::Rescript,
            "ron" => Self::Ron,
            "gemspec" | "rake" | "rb" | "ruby" => Self::Ruby,
            "rs" | "rust" => Self::Rust,
            "sbt" | "sc" | "scala" => Self::Scala,
            "rkt" | "scheme" | "ss" => Self::Scheme,
            "sass" | "scss" => Self::Scss,
            "sol" | "solidity" => Self::Solidity,
            "rq" | "sparql" => Self::Sparql,
            "mysql" | "postgres" | "postgresql" | "sql" | "sqlite" => Self::Sql,
            "ssh-config" => Self::SshConfig,
            "bazel" | "bzl" | "starlark" => Self::Starlark,
            "styx" => Self::Styx,
            "svelte" => Self::Svelte,
            "swift" => Self::Swift,
            "pbtxt" | "textpb" | "textproto" => Self::Textproto,
            "thrift" => Self::Thrift,
            "tla" | "tlaplus" => Self::Tlaplus,
            "toml" => Self::Toml,
            "tsx" => Self::Tsx,
            "cts" | "mts" | "ts" | "typescript" => Self::Typescript,
            "typ" | "typst" => Self::Typst,
            "ua" | "uiua" => Self::Uiua,
            "vb" | "vbnet" | "visualbasic" => Self::Vb,
            "sv" | "systemverilog" | "v" | "verilog" => Self::Verilog,
            "vhd" | "vhdl" => Self::Vhdl,
            "vim" | "viml" | "vimscript" => Self::Vim,
            "vue" => Self::Vue,
            "wasm-interface" | "wit" => Self::Wit,
            "nasm" | "x86" | "x86asm" => Self::X86Asm,
            "csproj" | "fsproj" | "plist" | "props" | "svg" | "targets" | "vbproj" | "xhtml"
            | "xml" | "xsl" | "xslt" => Self::Xml,
            "yaml" | "yml" => Self::Yaml,
            "yuri" => Self::Yuri,
            "zig" => Self::Zig,
            "zsh" => Self::Zsh,
            _ => Self::PlainText,
        }
    }

    /// Matches a language name, canonical `arborium` id, or common alias/extension
    /// (case-insensitively), returning `None` for unknown names.
    pub fn from_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(lang) = Self::from_arborium_id(trimmed) {
            return Some(lang);
        }
        match Self::of_extension(trimmed) {
            Self::PlainText => None,
            lang => Some(lang),
        }
    }

    /// Whether the language has items to complete a word with.
    pub fn has_completions(self) -> bool {
        matches!(self, Self::Rust | Self::Toml)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_arborium_language_has_an_id_label_and_roundtrips() {
        assert_eq!(Language::ARBORIUM.len(), 112);
        for &lang in Language::ARBORIUM {
            let id = lang
                .arborium_id()
                .expect("every arborium language has an id");
            assert_eq!(Language::from_arborium_id(id), Some(lang), "{id}");
            assert!(!lang.label().is_empty(), "{lang:?}");
        }
        assert_eq!(Language::PlainText.arborium_id(), None);
        assert_eq!(Language::from_arborium_id("not-a-language"), None);
    }

    #[test]
    fn well_known_filenames_and_extensions_resolve_to_their_languages() {
        let cases = [
            ("src/main.rs", Language::Rust),
            ("Cargo.toml", Language::Toml),
            ("Cargo.lock", Language::Toml),
            (".cargo/config", Language::Toml),
            ("Makefile", Language::Make),
            ("GNUmakefile", Language::Make),
            ("rules.mk", Language::Make),
            ("Dockerfile", Language::Dockerfile),
            ("Dockerfile.prod", Language::Dockerfile),
            ("CMakeLists.txt", Language::Cmake),
            ("Justfile", Language::Just),
            (".gitattributes", Language::Gitattributes),
            ("app.py", Language::Python),
            ("stubs.pyi", Language::Python),
            ("index.ts", Language::Typescript),
            ("App.tsx", Language::Tsx),
            ("script.js", Language::Javascript),
            ("main.go", Language::Go),
            ("lib.cc", Language::Cpp),
            ("header.h", Language::C),
            ("index.html", Language::Html),
            ("style.css", Language::Css),
            ("data.json", Language::Json),
            ("config.yaml", Language::Yaml),
            ("schema.sql", Language::Sql),
            ("build.zig", Language::Zig),
            ("init.lua", Language::Lua),
            (".ssh/config", Language::SshConfig),
            ("notes.txt", Language::PlainText),
            ("LICENSE", Language::PlainText),
            ("rs", Language::PlainText),
        ];
        for (path, expected) in cases {
            assert_eq!(Language::of_path(Path::new(path)), expected, "{path}");
        }
    }
}
