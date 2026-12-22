use super::zoom_controls::{self, ButtonZoom, ZoomControls};
use crate::components::pad::pad;
use crate::components::rule;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::image::Image;
use aimer::style::{BoxFit, LayoutSpacing, Theme};
use aimer::text::Text;
use aimer::{
    BoxAlignment, BuildContext, Column, Container, Dimension, Expanded, Key, PanController,
    PanListener, PanRegion, Row, SizedBox, State, StateUpdater, StateView, StatefulWidget, Widget,
    ZeroSizedBox,
};
use refractor_base::image_file;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// How far a picture is kept from the edges of the pane when it is fitted.
pub const MARGIN: u32 = 24;
/// How tall the line under the picture is.
pub const FOOTER_HEIGHT: u32 = 24;

/// A picture file, in the place of the text of the tab: the picture as large as fits and no larger than it is, on the color of the
/// editor, and under it what the file says of it and the buttons to zoom. A pinch zooms it, and a drag or a scroll moves it. It is
/// read-only, because there is no text to edit. Keyed by the document.
#[derive(Clone, StatefulWidget)]
pub struct ImagePreview {
    key: Option<Key>,
    path: PathBuf,
}

impl ImagePreview {
    pub fn new(id: u64, path: PathBuf) -> Self {
        Self {
            key: Some(Key::from(("image-preview", id))),
            path,
        }
    }

    /// What the footer says: how the picture is stored, how large it is, and how large its file is, as far as they are known.
    fn describe(path: &Path) -> String {
        let header = image_file::header_at(path);
        let mut parts = Vec::new();
        match header {
            Some(header) => parts.push(header.format.to_string()),
            None => {
                if let Some(extension) = path.extension() {
                    parts.push(extension.to_string_lossy().to_uppercase());
                }
            }
        }
        if let Some(header) = header {
            parts.push(format!("{} \u{d7} {}", header.width, header.height));
        }
        if let Ok(metadata) = std::fs::metadata(path) {
            parts.push(image_file::human_size(metadata.len()));
        }
        parts.join("  \u{b7}  ")
    }
}

struct ImagePreviewState {
    path: PathBuf,
    /// What the footer says, read once and not at each frame of a zoom.
    info: String,
    controller: PanController,
    /// Says when the zoom is made by a button, which gives no tick.
    buttons: ButtonZoom,
    /// Keeps the footer's zoom following the controller, for as long as the picture is on screen.
    listener: Option<PanListener>,
    /// Counts the changes of the zoom, which is what makes a build differ from the one before.
    changes: u32,
}

impl State<ImagePreview> for ImagePreviewState {
    fn create(widget: ImagePreview) -> Self {
        Self {
            info: ImagePreview::describe(&widget.path),
            path: widget.path,
            controller: zoom_controls::controller(),
            buttons: ButtonZoom::default(),
            listener: None,
            changes: 0,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.listener = Some(zoom_controls::follow(
            &self.controller,
            &self.buttons,
            move || {
                updater.try_set_state(|state| state.changes += 1);
            },
        ));
    }

    fn adopt_config_from(&mut self, _new: Self) {
        // The same document, shown again: nothing here changes.
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let small = fonts::ui().font_size(12).color(theme.muted);
        // The picture as it is when fitted: as large as its box, and not cut by it. Zooming makes the box larger.
        let picture = Container::new()
            .padding(LayoutSpacing::all(MARGIN))
            .child(
                Image::file(&this.path)
                    .width(Dimension::Percent(100.0))
                    .height(Dimension::Percent(100.0))
                    .fit(BoxFit::Contain),
            );
        Column::new().children([
            Expanded::new()
                .child(
                    Container::new()
                        .color(theme.editor)
                        .child(PanRegion::new(this.controller.clone()).child(picture)),
                )
                .boxed(),
            rule::horizontal(theme.divider).boxed(),
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(FOOTER_HEIGHT)
                .box_child(
                    Container::new()
                        .color(theme.bar)
                        .padding(pad(0, 14, 0, 14))
                        .child(
                            Row::new()
                                .vertical_alignment(BoxAlignment::Center)
                                .children([
                                    Text::new(this.info.clone())
                                        .text_style(small)
                                        .boxed(),
                                    Expanded::new().child(ZeroSizedBox).boxed(),
                                    ZoomControls::new(
                                        this.controller.clone(),
                                        this.buttons.clone(),
                                    )
                                    .boxed(),
                                ]),
                        ),
                )
                .boxed(),
        ])
    }
}
