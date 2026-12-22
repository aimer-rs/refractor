//! Opens the links of the app: `refractor://open?file=/work/App.vue&line=12&column=5` shows the file at that place. It is what a tool that
//! knows where something on a page comes from (the inspector of Vue, for one) opens to take the person to the source. What a link may be
//! is [`refractor_base::place`]'s to say, and which workspace shows the file is [`OpenWorkspaces::open_place`]'s; this takes the link from
//! the platform to them, and says why when one cannot be shown.
//!
//! The system hands the app a link only for a scheme its bundle declares (`CFBundleURLTypes` in `builds/macos/refractor/Info.plist`).

use aimer::ProviderHandle;
use aimer::events::link::LinkHandler;
use refractor_base::place::Place;
use refractor_base::settings::Settings;
use refractor_workspace::open_workspaces::OpenWorkspaces;

/// Takes the links of the app and no others, so that whatever else is registered still gets its own.
pub(super) struct PlaceLinks {
    windows: ProviderHandle<OpenWorkspaces>,
    settings: ProviderHandle<Settings>,
}

impl PlaceLinks {
    pub(super) fn new(
        windows: ProviderHandle<OpenWorkspaces>,
        settings: ProviderHandle<Settings>,
    ) -> Self {
        Self { windows, settings }
    }

    /// Opens `url` if it is a link of the app, and returns whether it is one. A link of the app that cannot be shown is taken too, and
    /// the reason is told in the workspace that is shown: nothing else could do better with it.
    pub(super) fn open(&self, url: &str) -> bool {
        if !Place::is_link(url) {
            return false;
        }
        let result = Place::from_url(url)
            .map_err(str::to_owned)
            .and_then(|place| {
                OpenWorkspaces::open_place(&self.windows, &self.settings.read(), &place)
            });
        if let Err(message) = result {
            // The workspace that is shown, which is the one that is looked at.
            self.windows
                .read()
                .shown()
                .update(|space| space.notify_error(message));
        }
        true
    }
}

impl LinkHandler for PlaceLinks {
    fn on_link(&self, url: &str) -> bool {
        self.open(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::ProviderStore;
    use refractor_base::scratch::Scratch;
    use refractor_workspace::workspace::Workspace;

    /// A window with one workspace, on a scratch folder with `a.vue` of two lines, and the handler of the links of the app for it.
    fn window() -> (
        Scratch,
        ProviderStore<OpenWorkspaces>,
        ProviderStore<Settings>,
        PlaceLinks,
    ) {
        let scratch = Scratch::new("link-opener");
        scratch.file("a.vue", "one\ntwo\n");
        let root = std::fs::canonicalize(&scratch.0).expect("the folder is there");
        let windows = ProviderStore::new(OpenWorkspaces::new(Workspace::empty()));
        OpenWorkspaces::adopt(
            &windows.handle(),
            root.clone(),
            ProviderStore::new(Workspace::new(root)),
        );
        let settings = ProviderStore::new(Settings::default());
        let links = PlaceLinks::new(windows.handle(), settings.handle());
        (scratch, windows, settings, links)
    }

    fn messages(windows: &ProviderStore<OpenWorkspaces>) -> Vec<String> {
        let shown = windows.read().shown();
        let space = shown.read();
        space
            .notifications
            .items()
            .iter()
            .map(|item| item.message.clone())
            .collect()
    }

    #[test]
    fn a_link_of_the_app_shows_the_place_and_one_that_is_no_editors_is_left_alone() {
        let (scratch, windows, _settings, links) = window();
        let file = std::fs::canonicalize(&scratch.0)
            .expect("there")
            .join("a.vue");
        assert!(links.on_link(&format!(
            "refractor://open?file={}&line=2&column=3",
            file.display()
        )));
        let shown = windows.read().shown();
        let space = shown.read();
        assert_eq!(space.documents.len(), 1);
        assert_eq!(
            space.documents[0]
                .controller
                .value()
                .selection()
                .focus(),
            "one\ntw".len()
        );
        drop(space);
        assert!(messages(&windows).is_empty());

        assert!(
            !links.on_link("https://example.com/a.vue"),
            "so that what else is registered gets it"
        );
        assert!(!links.on_link("mailto:someone@example.com"));
        assert_eq!(shown.read().documents.len(), 1);
    }

    #[test]
    fn a_link_of_another_editor_shows_the_place_it_names() {
        let (scratch, windows, _settings, links) = window();
        let file = std::fs::canonicalize(&scratch.0)
            .expect("there")
            .join("a.vue");
        assert!(links.on_link(&format!("vscode://file{}:2:2", file.display())));
        let shown = windows.read().shown();
        assert_eq!(
            shown.read().documents[0]
                .controller
                .value()
                .selection()
                .focus(),
            "one
t"
            .len()
        );
        assert!(links.on_link(&format!(
            "txmt://open?url=file://{}&line=1&column=3",
            file.display()
        )));
        assert_eq!(
            shown.read().documents[0]
                .controller
                .value()
                .selection()
                .focus(),
            "on".len()
        );
        assert!(messages(&windows).is_empty());
    }

    #[test]
    fn a_link_of_the_app_that_cannot_be_shown_is_taken_and_says_why() {
        let (scratch, windows, _settings, links) = window();
        let gone = scratch.0.join("gone.vue");
        assert!(
            links.on_link(&format!("refractor://open?file={}", gone.display())),
            "taken: nothing else could do better"
        );
        assert!(links.on_link("refractor://open?file=relative.vue"));
        assert!(links.on_link("refractor://nowhere"));
        let said = messages(&windows);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[0].contains("gone.vue"), "{said:?}");
        assert!(said[1].contains("not absolute"), "{said:?}");
        assert!(said[2].contains("refractor://open"), "{said:?}");
        assert!(
            windows
                .read()
                .shown()
                .read()
                .documents
                .is_empty()
        );
    }
}
