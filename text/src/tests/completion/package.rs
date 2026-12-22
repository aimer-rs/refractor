use super::*;
use refractor_base::scratch::Scratch;
use std::fs::File;
use std::time::{Duration, SystemTime};

/// Sets when `file` was written, as seconds after a fixed time.
fn written_at(scratch: &Scratch, file: &str, seconds: u64) {
    File::options()
        .write(true)
        .open(scratch.0.join(file))
        .expect("the file")
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + seconds))
        .expect("a time");
}

#[test]
fn the_package_is_that_of_the_nearest_manifest_with_one() {
    let scratch = Scratch::new("package");
    scratch.file(
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\"]\n[workspace.package]\nname = \"no\"\n",
    );
    scratch.file(
        "app/Cargo.toml",
        "[package] # the app\r\nedition = \"2024\"\r\nname = 'my-app'\r\n[lib]\r\nname = \"other\"\r\n",
    );
    scratch.file("app/src/deep/a.rs", "");
    assert_eq!(
        Package::of(&scratch.0.join("app/src/deep/a.rs")),
        Some(Package {
            folder: scratch.0.join("app"),
            name: "my-app".to_owned()
        })
    );
    assert_eq!(
        Package::of(&scratch.0.join("loose.rs")),
        None,
        "a workspace is no package"
    );
}

fn package(scratch: &Scratch) -> Package {
    Package {
        folder: scratch.0.join("app"),
        name: "my-app".to_owned(),
    }
}

#[test]
fn the_output_folder_is_that_of_the_run_that_was_last() {
    let scratch = Scratch::new("out-dir");
    for file in [
        // A compiled unit has an `out` too, and is no run of the build script.
        "target/debug/build/my-app/aaaa/out/libmy_app.rlib",
        "target/debug/build/my-app/bbbb/run/stdout",
        "target/debug/build/my-app/bbbb/out/old.rs",
        "target/aarch64-apple-darwin/release/build/my-app/cccc/run/stdout",
        "target/aarch64-apple-darwin/release/build/my-app/cccc/out/new.rs",
        "target/debug/build/my-app-extra/dddd/run/stdout",
        "target/debug/build/my-app-extra/dddd/out/x.rs",
    ] {
        scratch.file(file, "");
    }
    written_at(&scratch, "target/debug/build/my-app/bbbb/run/stdout", 1);
    written_at(
        &scratch,
        "target/aarch64-apple-darwin/release/build/my-app/cccc/run/stdout",
        2,
    );
    written_at(
        &scratch,
        "target/debug/build/my-app-extra/dddd/run/stdout",
        3,
    );
    assert_eq!(
        package(&scratch).out_dir(None),
        Some(
            scratch
                .0
                .join("target/aarch64-apple-darwin/release/build/my-app/cccc/out")
        )
    );
}

#[test]
fn the_layout_of_an_older_cargo_and_a_target_folder_that_is_given_are_read() {
    let scratch = Scratch::new("out-dir-old");
    for file in [
        "elsewhere/debug/build/my-app-0123456789abcdef/output",
        "elsewhere/debug/build/my-app-0123456789abcdef/out/gen.rs",
        // The build of the build script itself, which has not an `output`.
        "elsewhere/debug/build/my-app-fedcba9876543210/build-script-build",
        // Another package whose name begins with this one's.
        "elsewhere/debug/build/my-app-extra-0123456789abcdef/output",
        "elsewhere/debug/build/my-app-extra-0123456789abcdef/out/x.rs",
    ] {
        scratch.file(file, "");
    }
    written_at(
        &scratch,
        "elsewhere/debug/build/my-app-extra-0123456789abcdef/output",
        9,
    );
    assert_eq!(
        package(&scratch).out_dir(Some(&scratch.0.join("elsewhere"))),
        Some(
            scratch
                .0
                .join("elsewhere/debug/build/my-app-0123456789abcdef/out")
        )
    );
    assert_eq!(
        package(&scratch).out_dir(None),
        None,
        "it has not been built"
    );
}
