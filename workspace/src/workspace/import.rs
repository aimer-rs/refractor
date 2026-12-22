//! Files that come from outside the workspace: what is done with those dropped on the file tree.

use std::io;
use std::path::{Path, PathBuf};

use super::Workspace;
use super::tree_actions::collect_watch_paths;
use crate::tree_ops;

/// What importing files into the workspace did.
#[derive(Debug, Default)]
pub struct Imported {
    /// The copies that were made, in the order of what they were copied from.
    pub copied: Vec<PathBuf>,
    /// What could not be copied, and why.
    pub failed: Vec<(PathBuf, io::Error)>,
}

impl Workspace {
    /// Copies `sources`, which are anywhere on the machine, into the folder `dest_dir` of the workspace, as the file tree's paste does:
    /// a name that is taken gets `copy` after it, a folder is copied with what is in it, and what is copied is selected and shown.
    /// Something that cannot be copied does not stop the others. The user is told what was done.
    pub fn import_dropped(&mut self, sources: &[PathBuf], dest_dir: &Path) -> Imported {
        let mut imported = Imported::default();
        if sources.is_empty() {
            return imported;
        }
        // A folder and a file inside it are the folder, once.
        let sources = tree_ops::prune_descendants(sources);
        if !dest_dir.starts_with(&self.root) || !dest_dir.is_dir() {
            // Not a folder of the workspace: nothing is written there.
            for source in sources {
                let reason = io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "it is not a folder of this workspace",
                );
                imported.failed.push((source, reason));
            }
        } else {
            let mut watch_events = Vec::new();
            for source in sources {
                match tree_ops::copy_entry(&source, dest_dir) {
                    Ok(copy) => {
                        watch_events.extend(
                            collect_watch_paths(&copy)
                                .into_iter()
                                .map(|path| (path, refractor_lsp::WatchEventKind::Created)),
                        );
                        imported.copied.push(copy);
                    }
                    Err(error) => imported.failed.push((source, error)),
                }
            }
            self.lsp.notify_watched_files(watch_events);
            if !imported.copied.is_empty() {
                self.expand(dest_dir);
                self.selected_entries.clear();
                self.selected_entries
                    .extend(imported.copied.iter().cloned());
                if let Some(last) = imported.copied.last() {
                    self.selected_entry = Some((last.clone(), last.is_dir()));
                }
                self.refresh();
            }
        }
        self.report_import(&imported, dest_dir);
        imported
    }

    /// Tells the user what an import did: one line for what was copied, and one for each that was not.
    fn report_import(&mut self, imported: &Imported, dest_dir: &Path) {
        let name = |path: &Path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        };
        let place = self.relative(dest_dir);
        let place = if place.as_os_str().is_empty() {
            "the workspace".to_string()
        } else {
            place.display().to_string()
        };
        match imported.copied.as_slice() {
            [] => {}
            [only] => self.notify_success(format!("Copied {} into {place}", name(only))),
            many => self.notify_success(format!("Copied {} items into {place}", many.len())),
        }
        for (path, error) in &imported.failed {
            self.notify_error(format!("Could not copy {}: {error}", name(path)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;

    /// A workspace in `workspace` of `scratch`, and a folder beside it that stands for the rest of the machine.
    fn setup(scratch: &Scratch) -> (Workspace, PathBuf, PathBuf) {
        let workspace = scratch.0.join("project");
        let outside = scratch.0.join("downloads");
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        (Workspace::new(workspace.clone()), workspace, outside)
    }

    fn messages(space: &Workspace) -> Vec<String> {
        space
            .notifications
            .items()
            .iter()
            .map(|n| n.message.clone())
            .collect()
    }

    #[test]
    fn a_file_from_outside_is_copied_into_the_folder_and_the_original_is_left() {
        let scratch = Scratch::new("import-file");
        let (mut space, workspace, outside) = setup(&scratch);
        let original = outside.join("notes.txt");
        std::fs::write(&original, "hello").unwrap();
        let imported = space.import_dropped(&[original.clone()], &workspace.join("src"));
        let copy = workspace.join("src").join("notes.txt");
        assert_eq!(imported.copied, vec![copy.clone()]);
        assert!(imported.failed.is_empty());
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "hello");
        assert!(original.is_file(), "the original is not moved");
        assert!(space.is_selected(&copy), "what is copied is selected");
        assert!(
            space.rows().iter().any(|row| row.path == copy),
            "and shown in the tree, which opens the folder for it"
        );
    }

    #[test]
    fn a_name_that_is_taken_is_not_overwritten_and_the_copy_is_named_after_it() {
        let scratch = Scratch::new("import-taken");
        let (mut space, workspace, outside) = setup(&scratch);
        std::fs::write(workspace.join("a.txt"), "mine").unwrap();
        std::fs::write(outside.join("a.txt"), "theirs").unwrap();
        let imported = space.import_dropped(&[outside.join("a.txt")], &workspace);
        assert_eq!(imported.copied, vec![workspace.join("a copy.txt")]);
        assert_eq!(
            std::fs::read_to_string(workspace.join("a.txt")).unwrap(),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("a copy.txt")).unwrap(),
            "theirs"
        );
    }

    #[test]
    fn a_folder_is_copied_with_what_is_in_it_and_a_file_inside_a_dropped_folder_is_not_copied_twice()
     {
        let scratch = Scratch::new("import-folder");
        let (mut space, workspace, outside) = setup(&scratch);
        std::fs::create_dir_all(outside.join("assets/deep")).unwrap();
        std::fs::write(outside.join("assets/a.png"), [1, 2, 3]).unwrap();
        std::fs::write(outside.join("assets/deep/b.txt"), "b").unwrap();
        let imported = space.import_dropped(
            &[outside.join("assets/a.png"), outside.join("assets")],
            &workspace,
        );
        assert_eq!(
            imported.copied,
            vec![workspace.join("assets")],
            "the folder, once"
        );
        assert!(
            !workspace.join("a.png").exists(),
            "its file was copied with it and not on its own"
        );
        assert_eq!(
            std::fs::read(workspace.join("assets/a.png")).unwrap(),
            [1, 2, 3]
        );
        assert_eq!(
            std::fs::read_to_string(workspace.join("assets/deep/b.txt")).unwrap(),
            "b"
        );
    }

    #[test]
    fn what_cannot_be_copied_is_told_and_does_not_stop_the_rest() {
        let scratch = Scratch::new("import-partial");
        let (mut space, workspace, outside) = setup(&scratch);
        std::fs::write(outside.join("good.txt"), "ok").unwrap();
        let imported = space.import_dropped(
            &[outside.join("missing.txt"), outside.join("good.txt")],
            &workspace,
        );
        assert_eq!(imported.copied, vec![workspace.join("good.txt")]);
        assert_eq!(imported.failed.len(), 1);
        assert_eq!(imported.failed[0].0, outside.join("missing.txt"));
        let said = messages(&space);
        assert!(said.iter().any(|m| m.contains("missing.txt")), "{said:?}");
        assert!(
            said.iter()
                .any(|m| m.contains("good.txt") || m.contains("Copied")),
            "{said:?}"
        );
    }

    #[test]
    fn a_folder_is_not_copied_into_itself() {
        let scratch = Scratch::new("import-self");
        let (mut space, workspace, _outside) = setup(&scratch);
        let imported = space.import_dropped(&[workspace.join("src")], &workspace.join("src"));
        assert!(imported.copied.is_empty());
        assert_eq!(imported.failed.len(), 1);
        assert_eq!(
            std::fs::read_dir(workspace.join("src"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn nothing_is_copied_outside_the_workspace_or_into_a_file() {
        let scratch = Scratch::new("import-outside");
        let (mut space, workspace, outside) = setup(&scratch);
        std::fs::write(outside.join("a.txt"), "a").unwrap();
        std::fs::write(workspace.join("file.txt"), "f").unwrap();
        for dest in [
            outside.clone(),
            workspace.join("file.txt"),
            workspace.join("missing"),
        ] {
            let imported = space.import_dropped(&[outside.join("a.txt")], &dest);
            assert!(imported.copied.is_empty(), "{dest:?}");
            assert_eq!(imported.failed.len(), 1, "{dest:?}");
        }
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            1,
            "nothing was written beside the original"
        );
    }

    #[test]
    fn an_empty_drop_does_nothing_and_says_nothing() {
        let scratch = Scratch::new("import-empty");
        let (mut space, workspace, _outside) = setup(&scratch);
        let imported = space.import_dropped(&[], &workspace);
        assert!(imported.copied.is_empty() && imported.failed.is_empty());
        assert!(messages(&space).is_empty());
    }

    #[test]
    fn names_that_are_not_text_and_long_names_are_copied_as_they_are() {
        let scratch = Scratch::new("import-names");
        let (mut space, workspace, outside) = setup(&scratch);
        let name = format!("{}\u{e9}\u{4e2d}\u{1f600}.bin", "x".repeat(100));
        std::fs::write(outside.join(&name), [0xff, 0xfe, 0x00]).unwrap();
        let imported = space.import_dropped(&[outside.join(&name)], &workspace);
        assert_eq!(imported.copied, vec![workspace.join(&name)]);
        assert_eq!(
            std::fs::read(workspace.join(&name)).unwrap(),
            [0xff, 0xfe, 0x00]
        );
    }
}
