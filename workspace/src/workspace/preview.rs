//! What is shown of a file instead of its text, or beside it: a picture in a tab of its own, and the picture an SVG file draws.

use super::Workspace;

impl Workspace {
    /// Whether the SVG document tab `id` shows its picture beside the text. Every SVG file starts with it shown.
    pub fn svg_preview_open(&self, id: u64) -> bool {
        self.svg_previews.contains(&id)
    }

    /// Shows the picture of the SVG document tab `id` beside the text, or takes it away.
    /// Does nothing for a tab that is not an SVG file.
    pub fn toggle_svg_preview(&mut self, id: u64) {
        let is_svg = self.documents.iter().any(|document| {
            document.id == id && refractor_base::image_file::is_svg(&document.path)
        });
        if !is_svg {
            return;
        }
        if !self.svg_previews.remove(&id) {
            self.svg_previews.insert(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_base::scratch::Scratch;
    use std::rc::Rc;

    fn notify() -> Rc<dyn Fn()> {
        Rc::new(|| {})
    }

    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0xff, 0xfe, 0x00, 1, 2, 3, 4, 5];

    #[test]
    fn a_picture_opens_in_a_tab_of_its_own_that_is_shown_and_opens_once() {
        let scratch = Scratch::new("ws-picture");
        let picture = scratch.0.join("logo.png");
        std::fs::write(&picture, PNG).unwrap();
        let text = scratch.file("a.rs", "fn a() {}\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&text, notify()).unwrap();
        space.open(&picture, notify()).unwrap();
        space.open(&text, notify()).unwrap();
        space.open(&picture, notify()).unwrap();
        assert_eq!(space.documents.len(), 2, "each file is one tab");
        let active = space
            .active_document()
            .expect("the picture is shown");
        assert!(active.is_image());
        assert_eq!(active.path, picture);
        assert!(!space.documents[0].is_image());
        assert!(
            !space.lsp().supports(&picture),
            "a picture is not told to a language server"
        );
    }

    #[test]
    fn closing_and_saving_a_picture_leave_the_file_as_it_was() {
        let scratch = Scratch::new("ws-picture-close");
        let picture = scratch.0.join("logo.png");
        std::fs::write(&picture, PNG).unwrap();
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&picture, notify()).unwrap();
        let id = space.documents[0].id;
        space.documents[0].save().unwrap();
        assert!(!space.documents[0].is_dirty());
        space.request_close(id);
        assert!(
            space.documents.is_empty(),
            "nothing to lose, so it closes at once"
        );
        assert_eq!(std::fs::read(&picture).unwrap(), PNG);
    }

    #[test]
    fn a_picture_that_is_not_there_is_not_opened_and_says_so() {
        let scratch = Scratch::new("ws-picture-missing");
        let mut space = Workspace::new(scratch.0.clone());
        assert!(
            space
                .open(&scratch.0.join("gone.png"), notify())
                .is_err()
        );
        assert!(space.documents.is_empty());
    }

    #[test]
    fn a_picture_that_is_renamed_is_still_shown_as_one() {
        let scratch = Scratch::new("ws-picture-rename");
        let picture = scratch.0.join("logo.png");
        std::fs::write(&picture, PNG).unwrap();
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&picture, notify()).unwrap();
        let renamed = space
            .rename_path(&picture, "mark.png", notify())
            .unwrap();
        let active = space.active_document().expect("still shown");
        assert!(active.is_image());
        assert_eq!(active.path, renamed);
        assert_eq!(std::fs::read(&renamed).unwrap(), PNG);
    }

    #[test]
    fn an_svg_file_opens_as_text_with_its_picture_beside_it_which_can_be_taken_away_and_put_back() {
        let scratch = Scratch::new("ws-svg");
        let svg = scratch.file("logo.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n");
        let text = scratch.file("a.rs", "fn a() {}\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&svg, notify()).unwrap();
        space.open(&text, notify()).unwrap();
        let (svg_id, text_id) = (space.documents[0].id, space.documents[1].id);
        assert!(
            !space.documents[0].is_image(),
            "an SVG is text, and is edited"
        );
        assert!(space.svg_preview_open(svg_id));
        assert!(!space.svg_preview_open(text_id));
        space.toggle_svg_preview(svg_id);
        assert!(!space.svg_preview_open(svg_id));
        space.toggle_svg_preview(svg_id);
        assert!(space.svg_preview_open(svg_id));
        space.toggle_svg_preview(text_id);
        assert!(
            !space.svg_preview_open(text_id),
            "only an SVG has a picture"
        );
        // The choice goes with the tab.
        space.toggle_svg_preview(svg_id);
        space.close(svg_id);
        assert!(!space.svg_preview_open(svg_id));
    }

    #[test]
    fn an_svg_that_is_renamed_keeps_its_picture_as_it_was_chosen() {
        let scratch = Scratch::new("ws-svg-rename");
        let svg = scratch.file("logo.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n");
        let mut space = Workspace::new(scratch.0.clone());
        space.open(&svg, notify()).unwrap();
        let first = space.documents[0].id;
        space.toggle_svg_preview(first);
        let renamed = space
            .rename_path(&svg, "mark.svg", notify())
            .unwrap();
        let id = space.active_document().expect("shown").id;
        assert_eq!(space.active_document().unwrap().path, renamed);
        assert!(!space.svg_preview_open(id), "taken away, and still");
        space.toggle_svg_preview(id);
        let again = space
            .rename_path(&renamed, "logo.svg", notify())
            .unwrap();
        let id = space.active_document().expect("shown").id;
        assert_eq!(space.active_document().unwrap().path, again);
        assert!(space.svg_preview_open(id), "shown, and still");
    }
}
