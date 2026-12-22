use std::rc::Rc;

use super::search_popup::SearchPopup;
use crate::components::popup::Popup;
use aimer::animation::{
    AnimatedPaint, AnimationController, AnimationStatus, PaintPresentation, curves,
};
use aimer::canvas::Mat3;
use aimer::shortcut::ChordMods;
use aimer::{
    AnyWidget, BuildContext, ChildBuilder, ProviderHandle, ResolvedSize, Shortcuts, Stack, State,
    StateView, StatefulWidget, Widget, ZeroSizedBox,
};
use refractor_search::Search;
use refractor_workspace::workspace::Workspace;

/// Puts the search over its child: pressing `Shift` twice opens it with a compositor-driven
/// scale-and-opacity transition, and what it needs is made then and not before, so a window that
/// never searches pays nothing for it. While it is open the `Shift` that is held shows the preview
/// of the hit.
///
/// `Cmd` (`Ctrl` elsewhere) held while `Shift` is pressed twice opens it for the folder of the file that is shown: the query
/// starts as `in:src/body `. The menu of the file tree opens it for a folder the same way, through the workspace's
/// [`SearchLauncher`](refractor_workspace::search_launch::SearchLauncher).
///
/// The child is always the first of the layers, and the enter/exit animation runs through
/// [`AnimatedPaint`] on the retained render node so animating frames never rebuild the editor tree.
#[derive(Clone, StatefulWidget)]
pub struct SearchLayer {
    child: ChildBuilder,
}

impl SearchLayer {
    /// Initial render scale for Search Anything on enter (interpolating `1.2 -> 1.0`).
    const SCALE_FROM: f32 = 1.2;

    /// The gesture for the search over the whole project, and the one for the folder of the file that is shown.
    const GLOBAL_CHORD: &'static str = "DoubleShift";
    const FOLDER_CHORD: &'static str = "CmdOrCtrl+DoubleShift";

    pub fn new(child: impl Widget + 'static) -> Self {
        Self {
            child: ChildBuilder::from_widget(child),
        }
    }
}

/// Computes the centered scale-and-opacity [`PaintPresentation`] for an overlay at `progress`
/// (`0.0..=1.0`), interpolating scale from `scale_from` (hidden) to `1.0` (visible).
pub(super) fn overlay_presentation(
    progress: f32,
    size: ResolvedSize,
    scale_from: f32,
) -> PaintPresentation {
    let progress = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let scale = scale_from + (1.0 - scale_from) * progress;
    let transform = if (scale - 1.0).abs() < f32::EPSILON {
        Mat3::identity()
    } else {
        let cx = size.width * 0.5;
        let cy = size.height * 0.5;
        Mat3::translate(cx, cy)
            .mul(&Mat3::scale(scale, scale))
            .mul(&Mat3::translate(-cx, -cy))
    };
    PaintPresentation {
        transform,
        opacity: progress,
        ..PaintPresentation::IDENTITY_OPAQUE
    }
}

struct SearchLayerState {
    child: ChildBuilder,
    /// The search that is open (or fading out while closing).
    search: Option<Rc<Search>>,
    controller: AnimationController,
}

impl State<SearchLayer> for SearchLayerState {
    fn create(widget: SearchLayer) -> Self {
        Self {
            child: widget.child,
            search: None,
            controller: AnimationController::new(Popup::ENTER_DURATION, curves::EASE_OUT),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.child = new.child;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let store = ProviderHandle::<Workspace>::of(ctx);
        let updater = this.updater();
        // `initial` is what is typed when it opens: nothing, or the folder to look in. A search that is open stays as it is, and one that is fading
        // out is brought back as it was: it is the one that was shut a moment ago.
        let open = move |initial: String| {
            // Read here and not in the update: what the search needs of the workspace is a folder and the server.
            let (root, lsp) = {
                let space = store.read();
                (space.root.clone(), space.lsp())
            };
            updater.set_state(move |state| {
                if state.search.is_none() {
                    let search = Search::new(root, lsp);
                    search.set_query(&initial);
                    state.search = Some(search);
                    state.controller.reset();
                    state.controller.forward_from_first_tick();
                } else {
                    state.controller.forward();
                }
            });
            aimer::events::window::request_animation_frame();
        };
        let popup: AnyWidget = match &this.search {
            Some(search) => {
                let close_controller = this.controller.clone();
                let card = SearchPopup::new(
                    Rc::clone(search),
                    Rc::new(move || {
                        if !matches!(
                            close_controller.status(),
                            AnimationStatus::Reverse | AnimationStatus::Dismissed
                        ) {
                            close_controller.reverse();
                            aimer::events::window::request_animation_frame();
                        }
                    }),
                );
                let dismiss_controller = this.controller.clone();
                let dismiss_updater = this.updater();
                AnimatedPaint::new(this.controller.clone(), card)
                    .geometry_effect(move |progress, size, _origin| {
                        if dismiss_controller.status() == AnimationStatus::Dismissed {
                            dismiss_updater.try_set_state(|state| {
                                if state.controller.status() == AnimationStatus::Dismissed {
                                    state.search = None;
                                }
                            });
                        }
                        overlay_presentation(progress, size, SearchLayer::SCALE_FROM)
                    })
                    .boxed()
            }
            None => ZeroSizedBox.boxed(),
        };
        let watched = this.search.clone();
        // What the menu of the file tree opens the search through: set each time, as what it opens is made with this build.
        let for_menu = open.clone();
        store
            .read()
            .search_launcher()
            .set(Rc::new(move |query| for_menu(query)));
        let for_folder = open.clone();
        Shortcuts::new()
            .window(true)
            .bind_str(SearchLayer::GLOBAL_CHORD, move || open(String::new()))
            .bind_str(SearchLayer::FOLDER_CHORD, move || {
                for_folder(store.read().search_query_for_active_directory())
            })
            .on_modifiers(move |held| {
                if let Some(search) = &watched {
                    search.set_shift(held.contains(ChordMods::SHIFT));
                }
            })
            .child(
                Stack::new()
                    .add_child(AnyWidget::from(this.child.clone().boxed()))
                    .add_child(popup),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_presentation_interpolates_opacity_and_centered_scale() {
        let size = ResolvedSize {
            width: 800.0,
            height: 600.0,
        };

        let start = overlay_presentation(0.0, size, SearchLayer::SCALE_FROM);
        assert_eq!(start.opacity, 0.0);
        assert!(start.is_finite());
        let (cx, cy) = start.transform.transform_point(400.0, 300.0);
        assert!((cx - 400.0).abs() < 1e-4 && (cy - 300.0).abs() < 1e-4);
        let (x0, y0) = start.transform.transform_point(0.0, 0.0);
        assert!((x0 - (-80.0)).abs() < 1e-4 && (y0 - (-60.0)).abs() < 1e-4);

        let mid = overlay_presentation(0.5, size, SearchLayer::SCALE_FROM);
        assert!((mid.opacity - 0.5).abs() < 1e-6);
        let (mx, my) = mid.transform.transform_point(400.0, 300.0);
        assert!((mx - 400.0).abs() < 1e-4 && (my - 300.0).abs() < 1e-4);

        let end = overlay_presentation(1.0, size, SearchLayer::SCALE_FROM);
        assert_eq!(end.opacity, 1.0);
        assert_eq!(end.transform, Mat3::identity());
    }

    #[test]
    fn overlay_presentation_clamps_out_of_range_and_non_finite_progress() {
        let size = ResolvedSize {
            width: 0.0,
            height: 0.0,
        };
        assert_eq!(
            overlay_presentation(-0.5, size, SearchLayer::SCALE_FROM).opacity,
            0.0
        );
        let over = overlay_presentation(1.5, size, SearchLayer::SCALE_FROM);
        assert_eq!(over.opacity, 1.0);
        assert_eq!(over.transform, Mat3::identity());
        let nan = overlay_presentation(f32::NAN, size, SearchLayer::SCALE_FROM);
        assert_eq!(nan.opacity, 1.0);
        assert_eq!(nan.transform, Mat3::identity());
    }
}
