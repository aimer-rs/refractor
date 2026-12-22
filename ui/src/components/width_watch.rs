//! A wrapper that tells the width its child was laid out at, for a widget that words or arranges
//! itself by the room it is given (the conflict resolver's toolbar shortens its labels).

use std::cell::Cell;
use std::rc::Rc;

use aimer::{
    AnyElement, AnyWidget, BuildContext, Drawable, Element, EventElement, LayoutElement,
    Rebuildable, ResolvedSize, Size, VisitorElement, Widget,
};

/// Lays out its child as if it were not there, and calls `on_width` with the child's width, in
/// logical pixels, in the first frame it is walked and in each one after that finds it changed.
///
/// It is called while the frame is walked, so `on_width` must not rebuild in place: it records the
/// width, or schedules a rebuild for the next frame (a `StateUpdater` does that). A rebuild of this
/// widget reports the width again, once.
pub struct WidthWatch {
    on_width: Rc<dyn Fn(f32)>,
    child: AnyWidget,
}

impl WidthWatch {
    pub fn new(on_width: Rc<dyn Fn(f32)>, child: impl Widget + 'static) -> Self {
        Self {
            on_width,
            child: child.notype(),
        }
    }
}

impl Widget for WidthWatch {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawWidthWatch {
            reported: Cell::new(None),
            on_width: self.on_width,
            child: self.child.to_element(ctx),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        "WidthWatch"
    }
}

struct RawWidthWatch {
    reported: Cell<Option<f32>>,
    on_width: Rc<dyn Fn(f32)>,
    child: AnyElement,
}

impl VisitorElement for RawWidthWatch {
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

impl Element for RawWidthWatch {
    fn name(&self) -> &'static str {
        "WidthWatch"
    }
}

impl EventElement for RawWidthWatch {}

impl LayoutElement for RawWidthWatch {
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

impl RawWidthWatch {
    /// Tells the child's width under `ctx` if it is not the one told last. Asked where the frame's
    /// context is final (a parent may measure with other constraints before it lays out).
    fn report(&self, ctx: &BuildContext) {
        // Layout sizes are in device pixels; what is told is in logical ones, as widgets are sized.
        let width = self.child.computed_size(ctx).width / ctx.scale;
        if self.reported.get() != Some(width) {
            self.reported.set(Some(width));
            (self.on_width)(width);
        }
    }
}

impl Drawable for RawWidthWatch {
    fn update(&self, ctx: &BuildContext) {
        self.report(ctx);
        self.child.update(ctx);
    }

    #[inline]
    fn paints_nothing(&self) -> bool {
        true
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.report(ctx);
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

impl Rebuildable for RawWidthWatch {}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::quiver::winit::event::WindowEvent;
    use aimer::{AimerApp, Dimension, SizedBox};

    #[test]
    fn tells_the_width_the_child_got_once_and_again_when_it_changes() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let record = Rc::clone(&seen);
        let widget = WidthWatch::new(
            Rc::new(move |width| record.borrow_mut().push(width)),
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(20.0),
        );
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(300, 60),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(3);
        assert_eq!(*seen.borrow(), vec![300.0], "once, however many frames");

        app.send_window_event(WindowEvent::Resized(PhysicalSize::new(520, 60)));
        app.pump_frames(3);
        assert_eq!(*seen.borrow(), vec![300.0, 520.0]);
    }

    #[test]
    fn the_width_is_in_logical_pixels_on_a_high_density_screen() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let record = Rc::clone(&seen);
        let widget = WidthWatch::new(
            Rc::new(move |width| record.borrow_mut().push(width)),
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(20.0),
        );
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(1600, 120),
                scale_factor: 2.0,
            },
        );
        app.pump_frames(3);
        assert_eq!(*seen.borrow(), vec![800.0], "1600 device pixels at 2x");
    }
}
