//! Installs the `refractor` command, and `refrac` as a shorter name for it, so the app opens from the terminal:
//! `refractor .` or `refrac /path/to/project`. It is what `scripts/install-cli.sh` does, for the app to do for itself.

use std::io;
use std::path::{Path, PathBuf};

/// The launcher, which is the `scripts/refractor` of the repository.
pub const LAUNCHER: &str = include_str!("../../scripts/refractor");
/// A line of the launcher by which it is known as this installer's own, and not a command of the same name that something
/// else put there.
pub const MARKER: &str = "refractor-cli-launcher";
/// The line of the launcher that names the app to open.
const DEFAULT_APP_LINE: &str = "DEFAULT_APP=Refractor";

/// The names the command is installed under: the command itself, and the short one that is a link to it.
pub const COMMAND: &str = "refractor";
pub const SHORT: &str = "refrac";

/// The app bundle (`Refractor.app`) that the executable `exe` is in, if it is in one.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "app")
        })
        .map(Path::to_path_buf)
}

/// The launcher, opening `app` (an app bundle) when there is one, and the app called `Refractor` otherwise.
pub fn launcher_for(app: Option<&Path>) -> String {
    let Some(app) = app else {
        return LAUNCHER.to_owned();
    };
    // Single-quoted for the shell, where a quote of the path ends the quoting, is written, and starts it again.
    let quoted = app.to_string_lossy().replace('\'', "'\\''");
    LAUNCHER.replacen(DEFAULT_APP_LINE, &format!("DEFAULT_APP='{quoted}'"), 1)
}

/// Whether what is at `path` is what this installs: the launcher, or the link to it.
pub fn is_ours(path: &Path) -> bool {
    use std::io::Read;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return std::fs::read_link(path).is_ok_and(|target| target == Path::new(COMMAND));
    }
    if !meta.is_file() {
        return false;
    }
    // The marker is in the first lines: no need to read a program of the same name whole to find it is not ours.
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(1024).read_to_end(&mut head))
        .is_ok()
        && String::from_utf8_lossy(&head).contains(MARKER)
}

/// Installs the launcher as `refractor` in `bin_dir`, and `refrac` as a link to it, making the folder if it is not there.
/// What is already there under those names is replaced only when it was installed by this.
///
/// # Errors
///
/// `AlreadyExists` when a `refractor` or `refrac` that is not this one is in the way, in which case nothing is written,
/// and what the file system says when it cannot write.
#[cfg(unix)]
pub fn install_into(bin_dir: &Path, app: Option<&Path>) -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let command = bin_dir.join(COMMAND);
    let short = bin_dir.join(SHORT);
    // Both are looked at before either is written, so that what is in the way leaves nothing half installed.
    for path in [&command, &short] {
        if std::fs::symlink_metadata(path).is_ok() && !is_ours(path) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} exists and was not installed by Refractor",
                    path.display()
                ),
            ));
        }
    }
    std::fs::create_dir_all(bin_dir)?;
    for path in [&command, &short] {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    std::fs::write(&command, launcher_for(app))?;
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755))?;
    // Relative, so the pair can be moved together.
    symlink(COMMAND, &short)
}

/// The folder the command goes in, which needs no administrator: `~/.local/bin`.
pub fn default_bin_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".local").join("bin"))
}

/// Installs the command for the app that is running, in [`default_bin_dir`]. Returns the folder.
///
/// # Errors
///
/// `Unsupported` anywhere but macOS, which is the only system the launcher is for, and the errors of [`install_into`].
pub fn install() -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let dir = default_bin_dir()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no home folder"))?;
        // The app that is running is the one the command opens, wherever it was put.
        let app = std::env::current_exe()
            .ok()
            .and_then(|exe| bundle_of(&exe));
        install_into(&dir, app.as_deref())?;
        Ok(dir)
    }
    #[cfg(not(target_os = "macos"))]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the shell script is for macOS only",
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::scratch::Scratch;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_launcher_is_the_one_of_the_script_and_is_marked() {
        assert!(LAUNCHER.starts_with("#!/bin/sh"));
        assert!(LAUNCHER.contains(MARKER));
        assert!(
            LAUNCHER.contains(DEFAULT_APP_LINE),
            "the line that is replaced is there"
        );
    }

    #[test]
    fn the_bundle_is_the_app_the_executable_is_in() {
        let exe = Path::new("/Applications/Refractor.app/Contents/MacOS/Refractor");
        assert_eq!(
            bundle_of(exe),
            Some(PathBuf::from("/Applications/Refractor.app"))
        );
        assert_eq!(bundle_of(Path::new("/usr/local/bin/refractor")), None);
        assert_eq!(bundle_of(Path::new("")), None);
    }

    #[test]
    fn the_launcher_opens_the_app_that_installed_it() {
        assert_eq!(launcher_for(None), LAUNCHER);
        let with = launcher_for(Some(Path::new("/Applications/Refractor.app")));
        assert!(with.contains("DEFAULT_APP='/Applications/Refractor.app'"));
        assert!(!with.contains(DEFAULT_APP_LINE));
        assert!(with.contains(MARKER), "it is still known as this one's");
        // A name with a quote and a space stays one word for the shell.
        let odd = launcher_for(Some(Path::new("/My Apps/It's/Refractor.app")));
        assert!(odd.contains(r"DEFAULT_APP='/My Apps/It'\''s/Refractor.app'"));
    }

    #[test]
    fn the_command_and_its_short_name_are_installed_and_run() {
        let dir = Scratch::new("cli-install");
        let bin = dir.0.join("nested").join("bin");
        install_into(&bin, Some(Path::new("/Applications/Refractor.app"))).expect("installed");
        let command = bin.join(COMMAND);
        let text = std::fs::read_to_string(&command).expect("the command");
        assert!(text.contains("DEFAULT_APP='/Applications/Refractor.app'"));
        let mode = std::fs::metadata(&command)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "it can be run");
        assert_eq!(
            std::fs::read_link(bin.join(SHORT)).expect("a link"),
            Path::new(COMMAND),
            "the short name is a link to it, in the same folder"
        );
        assert!(is_ours(&command) && is_ours(&bin.join(SHORT)));
    }

    #[test]
    fn installing_again_updates_what_it_installed() {
        let dir = Scratch::new("cli-reinstall");
        install_into(&dir.0, Some(Path::new("/one/Refractor.app"))).expect("installed");
        install_into(&dir.0, Some(Path::new("/two/Refractor.app"))).expect("installed again");
        let text = std::fs::read_to_string(dir.0.join(COMMAND)).expect("the command");
        assert!(text.contains("/two/Refractor.app") && !text.contains("/one/Refractor.app"));
        assert!(dir.0.join(SHORT).exists());
    }

    #[test]
    fn what_is_not_ours_is_never_replaced() {
        for name in [COMMAND, SHORT] {
            let dir = Scratch::new(&format!("cli-foreign-{name}"));
            let foreign = dir.file(name, "#!/bin/sh\necho mine\n");
            let error = install_into(&dir.0, None).expect_err("in the way");
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert!(error.to_string().contains(name), "it says which: {error}");
            assert_eq!(
                std::fs::read_to_string(&foreign).expect("kept"),
                "#!/bin/sh\necho mine\n"
            );
            // Nothing of it was written either.
            let other = if name == COMMAND { SHORT } else { COMMAND };
            assert!(!dir.0.join(other).exists(), "nothing is half installed");
        }
        let dir = Scratch::new("cli-foreign-link");
        std::os::unix::fs::symlink("/bin/ls", dir.0.join(SHORT)).expect("a link");
        assert!(
            install_into(&dir.0, None).is_err(),
            "a link to something else is not ours"
        );
        assert!(!is_ours(&dir.0.join("missing")));
    }

    /// Runs the installed `refrac` in `cwd` with a stand-in for `open`, and returns what it was asked to open.
    #[cfg(target_os = "macos")]
    fn opened_by(bin: &Path, cwd: &Path, args: &[&str]) -> String {
        let fake = cwd.join("fake-bin");
        std::fs::create_dir_all(&fake).expect("a folder");
        let open = fake.join("open");
        std::fs::write(
            &open,
            "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]' \"$a\"; done\n",
        )
        .expect("written");
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
        let path = format!("{}:/usr/bin:/bin", fake.display());
        let output = std::process::Command::new(bin.join(SHORT))
            .args(args)
            .current_dir(cwd)
            .env("PATH", path)
            .env_remove("REFRACTOR_APP")
            .output()
            .expect("the command runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("text")
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_installed_short_name_opens_the_app_that_installed_it_with_the_folder_made_absolute() {
        let dir = Scratch::new("cli-run");
        let app = dir.0.join("Here.app");
        std::fs::create_dir_all(&app).expect("an app");
        let bin = dir.0.join("bin");
        install_into(&bin, Some(&app)).expect("installed");
        let project = dir.0.join("project");
        std::fs::create_dir_all(&project).expect("a folder");
        let project = project.canonicalize().expect("it exists");
        let said = opened_by(&bin, &project, &["."]);
        assert_eq!(
            said,
            format!("[-a][{}][{}]", app.display(), project.display())
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_has_gone_is_looked_for_by_its_name() {
        let dir = Scratch::new("cli-gone");
        let bin = dir.0.join("bin");
        install_into(&bin, Some(&dir.0.join("Gone.app"))).expect("installed");
        let here = dir.0.canonicalize().expect("it exists");
        assert_eq!(opened_by(&bin, &here, &[]), "[-a][Refractor]");
    }
    /// What `refrac` hands `open` for `args`, run in a folder `project` that holds `src/App.vue` and `my app/a b.vue`.
    #[cfg(target_os = "macos")]
    fn opened_in_project(test: &str, args: &[&str]) -> (PathBuf, String) {
        let dir = Scratch::new(test);
        let app = dir.0.join("Here.app");
        std::fs::create_dir_all(&app).expect("an app");
        let bin = dir.0.join("bin");
        install_into(&bin, Some(&app)).expect("installed");
        let project = dir.0.join("project");
        for file in ["src/App.vue", "my app/a b.vue", "src/odd:name.vue"] {
            let file = project.join(file);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
            std::fs::write(&file, "").expect("a file");
        }
        let project = project.canonicalize().expect("it exists");
        let said = opened_by(&bin, &project, args);
        let said = said
            .strip_prefix(&format!("[-a][{}]", app.display()))
            .expect("opens the app")
            .to_owned();
        (project, said)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_with_a_line_and_a_column_is_opened_as_a_link_that_names_them() {
        let (project, said) = opened_in_project(
            "cli-place",
            &[
                "src/App.vue:12:5",
                "src/App.vue:7",
                "--goto",
                "src/App.vue:3:1",
                "-g",
                "src/App.vue:2",
            ],
        );
        let file = project.join("src/App.vue");
        let file = file.display();
        assert_eq!(
            said,
            format!(
                "[refractor://open?file={file}&line=12&column=5][refractor://open?file={file}&line=7]\
                 [refractor://open?file={file}&line=3&column=1][refractor://open?file={file}&line=2]"
            ),
            "`--goto` and `-g` are what other editors ask for a place with, and say nothing more"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_name_with_a_space_or_a_colon_is_encoded_in_the_link_and_a_file_that_has_the_colon_in_its_name_is_found_first()
     {
        let (project, said) = opened_in_project(
            "cli-encode",
            &[
                "my app/a b.vue:4:2",
                "src/odd:name.vue",
                "src/odd:name.vue:9",
            ],
        );
        let root = project.display();
        assert_eq!(
            said,
            format!(
                "[refractor://open?file={root}/my%20app/a%20b.vue&line=4&column=2]\
                 [{root}/src/odd:name.vue][refractor://open?file={root}/src/odd%3Aname.vue&line=9]"
            )
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_without_a_place_is_opened_as_a_file_and_the_links_of_other_editors_as_they_are() {
        let (project, said) = opened_in_project(
            "cli-links",
            &[
                "src/App.vue",
                "vscode://file/work/App.vue:12:5",
                "txmt://open?url=file:///work/App.vue&line=3",
                "refractor://open?file=/work/App.vue&line=1",
            ],
        );
        assert_eq!(
            said,
            format!(
                "[{}][vscode://file/work/App.vue:12:5][txmt://open?url=file:///work/App.vue&line=3]\
                 [refractor://open?file=/work/App.vue&line=1]",
                project.join("src/App.vue").display()
            ),
            "the app reads them: a link is not a file of this machine to look for"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_place_in_a_file_that_is_not_there_opens_nothing_and_says_which() {
        let dir = Scratch::new("cli-place-missing");
        let bin = dir.0.join("bin");
        install_into(&bin, Some(&dir.0)).expect("installed");
        let output = std::process::Command::new(bin.join(SHORT))
            .args(["gone.vue:3:4", "a:b:c"])
            .current_dir(&dir.0)
            .output()
            .expect("runs");
        assert!(!output.status.success());
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            said.contains("gone.vue:3:4: no such file or folder"),
            "{said}"
        );
        assert!(said.contains("a:b:c: no such file or folder"), "{said}");
    }
}
