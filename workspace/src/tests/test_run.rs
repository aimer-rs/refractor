use std::path::{Path, PathBuf};

use refractor_base::scratch::Scratch;

use super::*;

fn words(words: &[&str]) -> Vec<String> {
    words
        .iter()
        .map(|word| (*word).to_owned())
        .collect()
}

fn runnable(module: bool, root: &str, cargo: &[&str], test: &[&str]) -> Runnable {
    Runnable {
        line: 0,
        module,
        workspace_root: PathBuf::from(root),
        cargo_args: words(cargo),
        test_args: words(test),
    }
}

/// The line for `runnable`, in the folder `/p`, with nothing ticked.
fn line(runner: TestRunner, runnable: &Runnable) -> String {
    TestCommand::of_runnable(runnable, Path::new("/p")).line(runner)
}

#[test]
fn cargo_is_given_what_the_server_says_and_nextest_the_same_after_its_own_subcommand() {
    let one = runnable(
        false,
        "/p",
        &["test", "--package", "a", "--lib"],
        &["tests::é", "--exact", "--nocapture", "--include-ignored"],
    );
    assert_eq!(
        line(TestRunner::Cargo, &one),
        "cargo test --package a --lib -- 'tests::é' --exact --nocapture --include-ignored"
    );
    assert_eq!(
        line(TestRunner::Nextest, &one),
        "cargo nextest run --package a --lib -- 'tests::é' --exact --nocapture --include-ignored"
    );
}

#[test]
fn a_module_runs_what_is_inside_it_and_not_what_only_starts_with_its_name() {
    let module = runnable(
        true,
        "/p",
        &["test", "--test", "it"],
        &["tests", "--nocapture"],
    );
    assert_eq!(
        line(TestRunner::Cargo, &module),
        "cargo test --test it -- tests:: --nocapture"
    );
    // The module that is the crate has no path: everything runs, and no empty word is given.
    let root = runnable(true, "/p", &["test"], &["", "--nocapture"]);
    assert_eq!(line(TestRunner::Cargo, &root), "cargo test -- --nocapture");
    let nothing_after = runnable(true, "/p", &["test"], &[]);
    assert_eq!(line(TestRunner::Cargo, &nothing_after), "cargo test");
}

#[test]
fn a_flag_that_nextest_does_not_know_is_said_its_way() {
    let one = runnable(
        false,
        "/p",
        &["test", "--lib"],
        &["a", "--exact", "--show-output"],
    );
    assert_eq!(
        line(TestRunner::Cargo, &one),
        "cargo test --lib -- a --exact --show-output"
    );
    assert_eq!(
        line(TestRunner::Nextest, &one),
        "cargo nextest run --lib --success-output immediate -- a --exact"
    );
}

#[test]
fn a_cargo_workspace_that_is_not_the_open_folder_is_named_by_its_manifest() {
    let one = runnable(false, "/p/inner dir", &["test", "--lib"], &["a"]);
    assert_eq!(
        line(TestRunner::Cargo, &one),
        "cargo test --manifest-path 'inner dir/Cargo.toml' --lib -- a"
    );
    let outside = runnable(false, "/q/it's", &["test"], &["a"]);
    assert_eq!(
        line(TestRunner::Cargo, &outside),
        "cargo test --manifest-path '/q/it'\\''s/Cargo.toml' -- a"
    );
}

#[test]
fn the_ticked_features_of_the_package_are_asked_for_unless_the_server_already_has() {
    let features = words(&["a/x", "a/y"]);
    let mut command = TestCommand::of_runnable(
        &runnable(false, "/p", &["test", "--lib"], &["t"]),
        Path::new("/p"),
    );
    command.ask_features(&features);
    assert_eq!(
        command.line(TestRunner::Cargo),
        "cargo test --lib --features a/x,a/y -- t"
    );
    let mut said = TestCommand::of_runnable(
        &runnable(false, "/p", &["test", "--all-features"], &["t"]),
        Path::new("/p"),
    );
    said.ask_features(&features);
    assert_eq!(
        said.line(TestRunner::Cargo),
        "cargo test --all-features -- t"
    );
}

#[test]
fn without_the_server_a_test_is_run_by_its_name_in_the_package_of_its_file() {
    let scratch = Scratch::new("test-run-by-name");
    let root = scratch.0.clone();
    scratch.file("a/Cargo.toml", "[package]\nname = \"a\"\n");
    let file = scratch.file("a/src/tests/x.rs", "#[test]\nfn é() {}\n");
    let spot = TestSpot {
        line: 1,
        module: false,
        name: "é".to_owned(),
    };
    assert_eq!(
        TestCommand::by_name(&spot, &file, &root).line(TestRunner::Cargo),
        "cargo test --manifest-path a/Cargo.toml -- 'é' --nocapture --include-ignored"
    );
    let module = TestSpot {
        line: 0,
        module: true,
        name: "tests".to_owned(),
    };
    assert_eq!(
        TestCommand::by_name(&module, &file, &root).line(TestRunner::Nextest),
        "cargo nextest run --manifest-path a/Cargo.toml -- tests:: --nocapture"
    );
}

#[test]
fn the_answer_of_the_server_for_the_line_and_the_kind_is_the_one_run() {
    let mut test = runnable(false, "/p", &["test"], &["t"]);
    test.line = 4;
    let mut module = runnable(true, "/p", &["test"], &["m"]);
    module.line = 4;
    let all = [module.clone(), test.clone()];
    let spot = |line, module| TestSpot {
        line,
        module,
        name: String::new(),
    };
    assert_eq!(spot(4, false).among(&all), Some(&test));
    assert_eq!(spot(4, true).among(&all), Some(&module));
    assert_eq!(spot(3, false).among(&all), None);
    assert_eq!(spot(4, false).among(&[]), None);
}
