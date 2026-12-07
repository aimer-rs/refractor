//! A transparent overlay widget that records the latest pointer window coordinates without
//! consuming any events. Used so gutter marker callbacks (which carry no coordinates of their own)
//! can anchor a popup menu at the clicked position.

use std::cell::Cell;
use std::rc::Rc;

use aimer::events::element::{ElementEvent, Modifiers};
use aimer::input::input::HoverSpot;
use aimer::{
    AnyElement, BuildContext, Dimension, Drawable, Element, EventElement, EventResult,
    EventTreeRole, InteractionBounds, InteractionDisagreement, InteractionSource, LayoutElement,
    Rebuildable, ResolvedSize, Size, SizedBox, Vec2d, VisitorElement, Widget,
};

/// Transparent pass-through widget that fills its parent's constraints, writes the pointer window
/// position of every pointer event into `pointer`, and optionally observes modifier key changes.
pub struct PointerTrack {
    pointer: Rc<Cell<Vec2d>>,
    frame: Option<Rc<Cell<(Vec2d, Vec2d)>>>,
    on_modifiers: Option<Rc<dyn Fn(Modifiers)>>,
    on_move: Option<Rc<dyn Fn(Vec2d, (Vec2d, Vec2d))>>,
}

impl PointerTrack {
    /// Creates a tracker that stores pointer coordinates in `pointer`.
    pub fn new(pointer: Rc<Cell<Vec2d>>) -> Self {
        Self {
            pointer,
            frame: None,
            on_modifiers: None,
            on_move: None,
        }
    }

    /// Also writes where the tracker is in the window, its two far corners, into `frame` at each pointer event.
    pub fn frame(mut self, frame: Rc<Cell<(Vec2d, Vec2d)>>) -> Self {
        self.frame = Some(frame);
        self
    }

    /// The place of a name that the pointer rests on, in the terms of the pane that `frame` bounds, for a name of a
    /// text within the pane whose own place in it is not known: the box of `spot`, centered on the pointer.
    pub fn beside(pointer: Vec2d, frame: (Vec2d, Vec2d), spot: HoverSpot) -> HoverSpot {
        let (start, end) = frame;
        HoverSpot {
            x: pointer.x - start.x - spot.width / 2.0,
            y: pointer.y - start.y - spot.height / 2.0,
            extent: Some((end.x - start.x, end.y - start.y)),
            ..spot
        }
    }

    /// Registers a non-consuming callback invoked whenever keyboard modifiers change.
    pub fn on_modifiers(mut self, callback: Rc<dyn Fn(Modifiers)>) -> Self {
        self.on_modifiers = Some(callback);
        self
    }

    /// Registers a non-consuming callback invoked with `(pointer_pos, frame_bounds)` on pointer events.
    pub fn on_move(mut self, callback: Rc<dyn Fn(Vec2d, (Vec2d, Vec2d))>) -> Self {
        self.on_move = Some(callback);
        self
    }
}

impl Widget for PointerTrack {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let child = SizedBox::new()
            .width(Dimension::Percent(100.0))
            .height(Dimension::Percent(100.0))
            .to_element(ctx);
        AnyElement::new(RawPointerTrack {
            pointer: self.pointer,
            frame: self.frame,
            on_modifiers: self.on_modifiers,
            on_move: self.on_move,
            child,
            bounds: InteractionBounds::new(),
        })
    }
}

struct RawPointerTrack {
    pointer: Rc<Cell<Vec2d>>,
    frame: Option<Rc<Cell<(Vec2d, Vec2d)>>>,
    on_modifiers: Option<Rc<dyn Fn(Modifiers)>>,
    on_move: Option<Rc<dyn Fn(Vec2d, (Vec2d, Vec2d))>>,
    child: AnyElement,
    bounds: InteractionBounds,
}

impl VisitorElement for RawPointerTrack {
    fn visit_children<'a>(&'a self, visitor: &mut dyn FnMut(&'a dyn Element)) {
        visitor(self.child.as_ref());
    }

    fn visit_retained_children<'a>(&'a self, visitor: &mut dyn FnMut(usize, &'a dyn Element)) {
        visitor(0, self.child.as_ref());
    }
}

impl Element for RawPointerTrack {
    fn name(&self) -> &'static str {
        "PointerTrack"
    }
}

impl EventElement for RawPointerTrack {
    fn event_tree_role(&self) -> EventTreeRole {
        EventTreeRole::IndexedTarget
    }

    fn on_event(&self, event: &ElementEvent) -> EventResult {
        match event {
            ElementEvent::ModifiersChanged(mods) => {
                if let Some(callback) = &self.on_modifiers {
                    callback(*mods);
                }
            }
            _ => {
                if let Some(pos) = event.get_pointer_pos() {
                    self.pointer.set(pos);
                    if let Some(bounds) = self.bounds.pos_start_end() {
                        if let Some(frame) = &self.frame {
                            frame.set(bounds);
                        }
                        if let Some(on_move) = &self.on_move {
                            on_move(pos, bounds);
                        }
                    }
                }
            }
        }
        EventResult::ignored()
    }
}

impl LayoutElement for RawPointerTrack {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        let size = self.child.layout(ctx);
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
        size
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }

    fn pos_start_end(&self) -> Option<(Vec2d, Vec2d)> {
        self.bounds.pos_start_end()
    }
}

impl Drawable for RawPointerTrack {
    #[inline]
    fn interaction_size(&self, ctx: &BuildContext) -> Option<ResolvedSize> {
        Some(self.child.computed_size(ctx))
    }

    #[inline]
    fn adopt_interaction_source(&self, source: InteractionSource) {
        self.bounds.adopt(source);
    }

    #[inline]
    fn interaction_disagreement(&self) -> Option<InteractionDisagreement> {
        self.bounds.disagreement("PointerTrack")
    }

    fn update(&self, ctx: &BuildContext) {
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
        self.child.update(ctx);
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        false
    }

    #[inline]
    fn paint(&self, _ctx: &BuildContext) {}

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        let (abs_x, abs_y) = ctx.canvas.get_transform_translation();
        let size = self.child.computed_size(ctx);
        self.bounds
            .save(ctx.scale, abs_x, abs_y, size.width, size.height);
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

impl Rebuildable for RawPointerTrack {}
