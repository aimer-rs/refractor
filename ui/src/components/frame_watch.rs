//! A wrapper that records where its child is in the window, for something drawn elsewhere that has
//! to line up with it (a tooltip under a toolbar button that moves as the labels before it change).

use std::cell::Cell;
use std::rc::Rc;

use aimer::{
    AnyElement, AnyWidget, BuildContext, Drawable, Element, EventElement, InteractionBounds,
    LayoutElement, Rebuildable, ResolvedSize, Size, Vec2d, VisitorElement, Widget,
};

/// Where a [`FrameWatch`]'s child is: its top-left and bottom-right corners in the window, in
/// logical pixels, as pointer events give positions. `None` until it has been laid out.
pub type Frame = Rc<Cell<Option<(Vec2d, Vec2d)>>>;

/// The scale of the display a [`FrameWatch`] is drawn on: device pixels to a logical one.
pub type Scale = Rc<Cell<f32>>;

/// Lays out its child as if it were not there, and writes where the child is into `frame` each
/// frame it is walked. Reading `frame` costs nothing and wakes nothing: it is for a callback (a
/// hover) that wants to know where its widget was drawn last.
pub struct FrameWatch {
    frame: Frame,
    scale: Option<Scale>,
    child: AnyWidget,
}

impl FrameWatch {
    pub fn new(frame: Frame, child: impl Widget + 'static) -> Self {
        Self {
            frame,
            scale: None,
            child: child.notype(),
        }
    }

    /// Also writes the scale of the display into `scale`, for a painter that lines up its drawing
    /// with the device pixels: it reads `scale` when it paints, so a move to another display is
    /// seen by the next recording.
    pub fn scale(mut self, scale: Scale) -> Self {
        self.scale = Some(scale);
        self
    }
}

impl Widget for FrameWatch {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawFrameWatch {
            frame: self.frame,
            scale: self.scale,
            bounds: InteractionBounds::new(),
            child: self.child.to_element(ctx),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        "FrameWatch"
    }
}

struct RawFrameWatch {
    frame: Frame,
    scale: Option<Scale>,
    bounds: InteractionBounds,
    child: AnyElement,
}

impl VisitorElement for RawFrameWatch {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }

    fn event_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }
}

impl Element for RawFrameWatch {
    fn name(&self) -> &'static str {
        "FrameWatch"
    }
}

impl EventElement for RawFrameWatch {}

impl LayoutElement for RawFrameWatch {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.layout(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
}

impl RawFrameWatch {
    /// Records where the child is under `ctx`, whose canvas is translated to it, as
    /// [`InteractionBounds`] measures a pointer target.
    fn record(&self, ctx: &BuildContext) {
        let (x, y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(ctx.scale, x, y, size.width, size.height);
        self.frame.set(self.bounds.pos_start_end());
        if let Some(scale) = &self.scale {
            scale.set(ctx.scale);
        }
    }
}

impl Drawable for RawFrameWatch {
    fn update(&self, ctx: &BuildContext) {
        self.record(ctx);
        self.child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.record(ctx);
        self.child.sync_paint_geometry(ctx);
        true
    }

    fn child_context<'a>(
        &self,
        ctx: &BuildContext<'a>,
        child: &dyn Element,
    ) -> Option<BuildContext<'a>> {
        std::ptr::eq(child, self.child.as_ref()).then(|| ctx.clone())
    }
}

impl Rebuildable for RawFrameWatch {}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::{AimerApp, Row, SizedBox, list};

    /// Where a 40 by 20 box after a 100 pixel wide one is found, at `scale`.
    fn frame_after_100(scale: f64) -> Option<(Vec2d, Vec2d)> {
        let frame: Frame = Rc::default();
        let widget = Row::new().children(list![
            SizedBox::new().width(100.0).height(20.0),
            FrameWatch::new(Rc::clone(&frame), SizedBox::new().width(40.0).height(20.0)),
        ]);
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new((400.0 * scale) as u32, (60.0 * scale) as u32),
                scale_factor: scale,
            },
        );
        app.pump_frames(3);
        frame.get()
    }

    #[test]
    fn records_the_scale_of_the_display_it_is_drawn_on() {
        for scale in [1.0, 2.0] {
            let recorded: Scale = Rc::new(Cell::new(0.0));
            let widget = FrameWatch::new(Rc::default(), SizedBox::new().width(40.0).height(20.0))
                .scale(Rc::clone(&recorded));
            let mut app = AimerApp::start_headless_with(
                widget,
                HeadlessOptions {
                    size: PhysicalSize::new((400.0 * scale) as u32, (60.0 * scale) as u32),
                    scale_factor: scale,
                },
            );
            app.pump_frames(3);
            assert_eq!(recorded.get(), scale as f32);
        }
    }

    #[test]
    fn records_where_the_child_is_in_logical_pixels() {
        for scale in [1.0, 2.0] {
            let (start, end) = frame_after_100(scale).expect("laid out");
            assert_eq!((start.x, start.y), (100.0, 0.0), "at {scale}x");
            assert_eq!((end.x, end.y), (140.0, 20.0), "at {scale}x");
        }
    }
}
