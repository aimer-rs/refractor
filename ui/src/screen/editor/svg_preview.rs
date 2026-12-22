use super::image_preview::{FOOTER_HEIGHT, MARGIN};
use super::zoom_controls::{self, ButtonZoom, ZoomControls};
use crate::components::pad::pad;
use crate::fonts;
use crate::theme::CodeTheme;
use aimer::input::{ControllerListener, TextEditingController};
use aimer::style::{LayoutSpacing, TextAlign, Theme};
use aimer::svg::{Svg, SvgDocument};
use aimer::text::Text;
use aimer::time::Duration;
use aimer::{
    AnyWidget, BoxAlignment, BuildContext, Column, Container, Dimension, Expanded, Key,
    PanController, PanListener, PanRegion, Row, SizedBox, State, StateUpdater, StateView,
    StatefulWidget, Venus, Widget, ZeroSizedBox,
};
use refractor_text::document::Document;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The picture an SVG file draws, beside its text.
///
/// It follows the text of the document itself and draws the picture again once the typing has settled, so that a keystroke costs
/// the editor and not a parse of the file. While the text is not a picture that can be drawn, the last one that could stays, with
/// what is wrong with the text under it. Keyed by the document.
#[derive(Clone, StatefulWidget)]
pub struct SvgPreview {
    key: Option<Key>,
    document: Rc<Document>,
}

impl SvgPreview {
    /// How long the text must be left alone before the picture is made again.
    const SETTLE: Duration = Duration::from_millis(150);

    pub fn new(document: Rc<Document>) -> Self {
        Self {
            key: Some(Key::from(("svg-preview", document.id))),
            document,
        }
    }
}

struct SvgPreviewState {
    document: Rc<Document>,
    /// The last text that could be drawn.
    shown: Option<SvgDocument>,
    /// What is wrong with the text as it is now: nothing when `shown` is the text.
    error: Option<String>,
    /// Counts the changes of the text, so that only the last of a burst makes the picture again.
    generation: Rc<Cell<u64>>,
    /// Keeps the picture following the controller for as long as it is on screen.
    listener: Option<ControllerListener>,
    /// How far the picture is zoomed and moved.
    controller: PanController,
    /// Says when the zoom is made by a button, which gives no tick.
    buttons: ButtonZoom,
    /// Keeps the footer's zoom following the controller, for as long as the picture is on screen.
    zoom_listener: Option<PanListener>,
    /// Counts the changes of the zoom, which is what makes a build differ from the one before.
    changes: u32,
}

impl SvgPreviewState {
    fn parse(controller: &TextEditingController) -> Result<SvgDocument, String> {
        SvgDocument::from_svg(controller.value().text().as_bytes())
            .map_err(|error| error.to_string())
    }
}

impl State<SvgPreview> for SvgPreviewState {
    fn create(widget: SvgPreview) -> Self {
        let (shown, error) = match Self::parse(&widget.document.controller) {
            Ok(picture) => (Some(picture), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            document: widget.document,
            shown,
            error,
            generation: Rc::default(),
            listener: None,
            controller: zoom_controls::controller(),
            buttons: ButtonZoom::default(),
            zoom_listener: None,
            changes: 0,
        }
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        let redraw = updater.clone();
        self.zoom_listener = Some(zoom_controls::follow(
            &self.controller,
            &self.buttons,
            move || {
                redraw.try_set_state(|state| state.changes += 1);
            },
        ));
        let controller = self.document.controller.clone();
        let generation = Rc::clone(&self.generation);
        let last = RefCell::new(controller.value());
        let watched = controller.clone();
        self.listener = Some(controller.listen(move |_| {
            // Only a change of the text is one: a move of the caret changes what the controller holds too.
            let now = watched.value();
            if now.same_text(&last.borrow()) {
                return;
            }
            *last.borrow_mut() = now;
            let wanted = generation.get() + 1;
            generation.set(wanted);
            let Some(venus) = Venus::current() else {
                return;
            };
            let (generation, controller, updater) =
                (Rc::clone(&generation), watched.clone(), updater.clone());
            let waited = venus.sleep(SvgPreview::SETTLE);
            venus.spawn(async move {
                // A runtime that has no timers answers at once.
                let _ = waited.await;
                if generation.get() != wanted {
                    return;
                }
                let parsed = Self::parse(&controller);
                updater.try_set_state(move |state| match parsed {
                    Ok(picture) => {
                        state.shown = Some(picture);
                        state.error = None;
                    }
                    Err(error) => state.error = Some(error),
                });
            });
        }));
    }

    fn adopt_config_from(&mut self, _new: Self) {
        // The same document, shown again: nothing here changes.
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let small = fonts::ui().font_size(12).color(theme.muted);
        let picture: AnyWidget = match &this.shown {
            Some(picture) => PanRegion::new(this.controller.clone()).box_child(
                Container::new()
                    .padding(LayoutSpacing::all(MARGIN))
                    .child(
                        Svg::new(picture.clone())
                            .width(Dimension::Percent(100.0))
                            .height(Dimension::Percent(100.0)),
                    ),
            ),
            None => Container::new()
                .padding(LayoutSpacing::all(24))
                .child(
                    Text::new("Nothing to show yet")
                        .text_align(TextAlign::MidCenter)
                        .text_style(small),
                )
                .notype(),
        };
        // What is wrong with the text, if anything, and the buttons to zoom.
        let message = this.error.clone().unwrap_or_default();
        Column::new().children([
            Expanded::new()
                .child(
                    Container::new()
                        .color(theme.editor)
                        .child(picture),
                )
                .boxed(),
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
                                    Expanded::new()
                                        .child(Text::new(message).text_style(
                                            fonts::ui().font_size(12).color(theme.warning),
                                        ))
                                        .boxed(),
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
