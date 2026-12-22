use super::*;

/// What `core/src/str/mod.rs` and `pattern.rs` say, as far as it matters.
fn index() -> UnstableStd {
    let mut index = UnstableStd::default();
    index.parse(
        "core::str",
        r#"
#[stable(feature = "rust1", since = "1.0.0")]
pub mod lossy;

#[unstable(feature = "pattern", issue = "27721")]
pub mod pattern;

/// Words.
#[unstable(
    feature = "str_internals",
    issue = "none"
)]
#[doc(hidden)]
pub struct Hidden;

#[stable(feature = "rust1", since = "1.0.0")]
pub struct Stable;

impl Stable {
    #[unstable(feature = "method", issue = "1")]
    pub fn method(&self) {}
}
"#,
    );
    index.parse(
        "core::ffi",
        "#[unstable(feature = \"c_str_module\", issue = \"1\")]\npub use self::c_str::CStr as Cee;\n",
    );
    index.parse(
        "core::task",
        "#![unstable(feature = \"whole_file\", issue = \"1\")]\npub struct Poll;\n",
    );
    index.parse("core::lines", "//! Words.\n\n#![unstable(\n    feature = \"lines\",\n    issue = \"1\"\n)]\npub struct Line;\n");
    index.parse(
        "core",
        "#[unstable(feature = \"simd\", issue = \"1\")]\npub mod simd;\n",
    );
    index
}

#[test]
fn a_module_and_an_item_that_are_unstable_are_found_by_their_path() {
    let index = index();
    assert_eq!(index.feature_of("core::str::pattern"), Some("pattern"));
    assert_eq!(
        index.feature_of("core::str::Hidden"),
        Some("str_internals"),
        "an attribute may take lines"
    );
    assert_eq!(
        index.feature_of("core::ffi::Cee"),
        Some("c_str_module"),
        "a re-export is by the name it is given"
    );
    assert_eq!(
        index.feature_of("core::simd"),
        Some("simd"),
        "a module of the root of a library"
    );
    assert_eq!(
        index.feature_of("core::task"),
        Some("whole_file"),
        "an attribute of the whole file"
    );
    assert_eq!(
        index.feature_of("core::lines::Line"),
        Some("lines"),
        "and one that takes lines"
    );
}

#[test]
fn what_is_in_an_unstable_module_is_unstable_with_it_also_an_enum_and_its_variants() {
    let index = index();
    assert_eq!(
        index.feature_of("core::str::pattern::Pattern"),
        Some("pattern")
    );
    assert_eq!(
        index.feature_of("core::str::pattern::Utf8Pattern::StringPattern"),
        Some("pattern")
    );
}

#[test]
fn the_path_of_std_is_that_of_the_library_that_has_the_item() {
    let index = index();
    // The server says `std::str::pattern::Utf8Pattern::StringPattern` for what `core` has.
    assert_eq!(
        index.feature_of("std::str::pattern::Utf8Pattern::StringPattern"),
        Some("pattern")
    );
    assert_eq!(
        index.feature_of("alloc::str::pattern"),
        None,
        "another library has no such module"
    );
    assert_eq!(index.feature_of("core::str::pattern"), Some("pattern"));
}

#[test]
fn a_stable_module_of_std_is_not_the_unstable_one_of_core_that_has_the_same_name() {
    let mut index = UnstableStd::default();
    // `core::io` is unstable and `std::io` is another module, which is stable and has an item of its own by a name that `core::io` has.
    index.parse(
        "core",
        "#[unstable(feature = \"core_io\", issue = \"1\")]\npub mod io;\n",
    );
    index.parse(
        "core::io",
        "#[unstable(feature = \"core_io\", issue = \"1\")]\npub trait Read {}\n",
    );
    index.parse("std", "pub mod io;\n");
    index.parse("std::io", "pub trait Read {}\n");
    assert_eq!(index.feature_of("std::io"), None);
    assert_eq!(index.feature_of("std::io::Read"), None);
    assert_eq!(index.feature_of("core::io::Read"), Some("core_io"));

    // `str` is the module of two libraries, and the item that is unstable is in one of them.
    index.parse("core", "pub mod str;\n");
    index.parse("alloc", "pub mod str;\n");
    index.parse(
        "core::str",
        "#[unstable(feature = \"pattern\", issue = \"1\")]\npub mod pattern;\n",
    );
    assert_eq!(
        index.feature_of("std::str::pattern::Pattern"),
        Some("pattern")
    );
}

#[test]
fn what_is_stable_is_not_found_and_neither_is_what_is_not_the_standard_library() {
    let index = index();
    assert_eq!(index.feature_of("std::str::Stable"), None);
    assert_eq!(index.feature_of("std::str::lossy"), None);
    assert_eq!(
        index.feature_of("std::str::Stable::method"),
        None,
        "a method of a type is not at the top of a file"
    );
    assert_eq!(index.feature_of("std::str"), None);
    assert_eq!(index.feature_of("my_crate::str::pattern"), None);
    assert_eq!(index.feature_of("pattern"), None);
    assert_eq!(index.feature_of(""), None);
    assert!(!index.is_empty());
}

#[test]
fn a_whole_library_is_read_from_the_folders_of_its_modules() {
    let scratch = refractor_base::scratch::Scratch::new("unstable-std");
    let write = |file: &str, text: &str| {
        scratch.file(&format!("library/{file}"), text);
    };
    write(
        "core/src/lib.rs",
        "#[unstable(feature = \"simd\", issue = \"1\")]\npub mod simd;\npub mod str;\n",
    );
    write(
        "core/src/str/mod.rs",
        "#[unstable(feature = \"pattern\", issue = \"1\")]\npub mod pattern;\n",
    );
    write(
        "alloc/src/vec/spare.rs",
        "#[unstable(feature = \"spare\", issue = \"1\")]\npub struct Spare;\n",
    );
    write(
        "std/src/sys/nothing.rs",
        "#[unstable(feature = \"sys\", issue = \"1\")]\npub struct Sys;\n",
    );
    let library = scratch.0.join("library");
    let index = UnstableStd::scan(&library);
    assert_eq!(index.feature_of("std::simd"), Some("simd"));
    assert_eq!(
        index.feature_of("core::str::pattern"),
        Some("pattern"),
        "a `mod.rs` is the module of its folder"
    );
    assert_eq!(index.feature_of("alloc::vec::spare::Spare"), Some("spare"));
    assert_eq!(
        index.feature_of("std::sys::nothing::Sys"),
        None,
        "the platform's own code is not told"
    );
}

#[test]
fn the_features_a_file_enables_are_those_of_its_feature_attributes() {
    let lines = [
        "// a crate",
        "#![feature(pattern, str_internals)]",
        "#![feature(",
        "    simd,",
        ")]",
        "#![allow(dead_code)]",
        "fn main() {}",
        "#![feature(late)]",
    ];
    let enabled = enabled_features(lines.iter().map(|line| line.to_string()));
    let mut found: Vec<_> = enabled.iter().map(String::as_str).collect();
    found.sort_unstable();
    assert_eq!(
        found,
        ["pattern", "simd", "str_internals"],
        "the lines after the first item are not looked at"
    );
    assert!(enabled_features(std::iter::empty()).is_empty());
}

#[test]
fn the_sources_of_the_toolchain_tell_the_item_that_was_offered_in_error_and_not_the_ones_that_are_fine()
 {
    let Some(sysroot) = refractor_lsp::cfg_target::sysroot(Path::new(env!("CARGO_MANIFEST_DIR")))
    else {
        return;
    };
    let started = std::time::Instant::now();
    let Some(index) = UnstableStd::in_toolchain(&sysroot) else {
        // Where the toolchain has no sources there is nothing to read, and nothing is hidden.
        return;
    };
    eprintln!(
        "{} unstable items read in {:?}",
        index.len(),
        started.elapsed()
    );
    assert_eq!(
        index.feature_of("std::str::pattern::Utf8Pattern::StringPattern"),
        Some("pattern")
    );
    assert_eq!(
        index.feature_of("std::str::pattern::Pattern"),
        Some("pattern")
    );
    for stable in [
        "std::sync::Mutex",
        "std::sync::Arc",
        "std::collections::HashMap",
        "std::collections::hash_map::Entry",
        "std::fmt::Display",
        "std::str::FromStr",
        "std::str::from_utf8",
        "std::io::Read",
        "std::path::PathBuf",
        "std::cell::RefCell",
        "std::vec::Vec",
        "std::string::String",
        "std::time::Duration",
        "std::thread::spawn",
    ] {
        assert_eq!(index.feature_of(stable), None, "{stable}");
    }
}
