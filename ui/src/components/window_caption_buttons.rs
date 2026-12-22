//! Windows-style window caption buttons (minimize, maximize/restore, close) placed at the
//! top-right of the extended titlebar strip, themed with [`CodeTheme`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aimer::input::button::{Button, ButtonVisualState};
use aimer::quiver::WindowId;
use aimer::style::Theme;
use aimer::svg::{Svg, SvgDocument, SvgStyle};
use aimer::{
    AnyElement, AnyWidget, BuildContext, Center, Color, Container, Drawable, Element, EventElement,
    LayoutElement, Rebuildable, ResolvedSize, Row, Size, State, StateView, StatefulWidget,
    VisitorElement, Widget,
};

use crate::theme::CodeTheme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptionIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

struct CachedIcons {
    minimize: SvgDocument,
    maximize: SvgDocument,
    restore: SvgDocument,
    close: SvgDocument,
}

thread_local! {
    static CAPTION_ICONS: RefCell<Option<CachedIcons>> = const { RefCell::new(None) };
}

fn parse_caption_svg(svg: &str) -> SvgDocument {
    SvgDocument::from_svg(svg.as_bytes()).expect("built-in window caption SVG must be valid")
}

fn caption_icon(kind: CaptionIcon) -> SvgDocument {
    CAPTION_ICONS.with(|slot| {
        let mut cache = slot.borrow_mut();
        let icons = cache.get_or_insert_with(|| CachedIcons {
            minimize: parse_caption_svg(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0 5H10" fill="none" stroke="#ffffff" stroke-width="1"/></svg>"##,
            ),
            maximize: parse_caption_svg(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0.5 0.5H9.5V9.5H0.5Z" fill="none" stroke="#ffffff" stroke-width="1"/></svg>"##,
            ),
            restore: parse_caption_svg(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0.5 2.5H7.5V9.5H0.5ZM2.5 2.5V0.5H9.5V7.5H7.5" fill="none" stroke="#ffffff" stroke-width="1"/></svg>"##,
            ),
            close: parse_caption_svg(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0.5 0.5L9.5 9.5M9.5 0.5L0.5 9.5" fill="none" stroke="#ffffff" stroke-width="1"/></svg>"##,
            ),
        });
        match kind {
            CaptionIcon::Minimize => icons.minimize.clone(),
            CaptionIcon::Maximize => icons.maximize.clone(),
            CaptionIcon::Restore => icons.restore.clone(),
            CaptionIcon::Close => icons.close.clone(),
        }
    })
}

/// Top-right minimize, maximize/restore, and close buttons for Windows extended titlebars.
///
/// Tracks [`WindowId::is_maximized`] across resize/snap transitions so the maximize/restore glyph
/// stays in sync even when maximized via titlebar double-click or Aero Snap.
#[derive(Clone, StatefulWidget)]
pub struct WindowCaptionButtons {
    window_id: WindowId,
}

impl WindowCaptionButtons {
    /// Logical width of one Windows 11 caption button.
    pub const BUTTON_WIDTH: f32 = 46.0;
    /// Logical height matching the editor tab bar strip above its 1px bottom divider.
    pub const BUTTON_HEIGHT: f32 = 38.0;
    /// Total logical height of the titlebar strip including its 1px bottom divider.
    pub const TITLEBAR_HEIGHT: f32 = Self::BUTTON_HEIGHT + 1.0;
    /// Total logical width reserved by all three caption buttons.
    pub const TOTAL_WIDTH: f32 = Self::BUTTON_WIDTH * 3.0;
    /// Breathing room reserved to the left of the caption buttons in the tab bar so the last tab
    /// never crowds the minimize button and a right-side drag area remains reachable.
    pub const DRAG_GAP: f32 = 32.0;
    /// Total logical width reserved at the right end of the tab strip on Windows.
    pub const TAB_BAR_RIGHT_INSET: f32 = Self::TOTAL_WIDTH + Self::DRAG_GAP;

    const ICON_SIZE: f32 = 10.0;
    const CLOSE_HOVER_BG: Color = Color::Rgba(196, 43, 28, 255);
    const CLOSE_PRESSED_BG: Color = Color::Rgba(178, 38, 25, 255);

    /// Creates caption controls targeting the main application window.
    #[inline]
    pub fn new() -> Self {
        Self::for_window(WindowId::MAIN)
    }

    /// Creates caption controls targeting `window_id`.
    #[inline]
    pub fn for_window(window_id: WindowId) -> Self {
        Self { window_id }
    }
}

struct WindowCaptionButtonsState {
    window_id: WindowId,
    maximized: bool,
}

impl State<WindowCaptionButtons> for WindowCaptionButtonsState {
    fn create(widget: WindowCaptionButtons) -> Self {
        Self {
            window_id: widget.window_id,
            maximized: widget.window_id.is_maximized(),
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.window_id = new.window_id;
        self.maximized = self.window_id.is_maximized();
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let theme = *CodeTheme::of(ctx);
        let window_id = this.window_id;
        let maximized = this.maximized;

        let min_btn = caption_button(CaptionIcon::Minimize, false, theme, move || {
            window_id.set_minimized(true);
        });
        let max_icon = if maximized {
            CaptionIcon::Restore
        } else {
            CaptionIcon::Maximize
        };
        let max_btn = caption_button(max_icon, false, theme, move || {
            window_id.toggle_maximized();
        });
        let close_btn = caption_button(CaptionIcon::Close, true, theme, move || {
            window_id.close();
        });

        let updater = this.updater();
        MaximizeSync::new(
            window_id,
            maximized,
            move |next| {
                updater.try_set_state(move |state| {
                    state.maximized = next;
                });
                aimer::events::window::request_animation_frame();
            },
            Container::new()
                .width(WindowCaptionButtons::TOTAL_WIDTH)
                .height(WindowCaptionButtons::BUTTON_HEIGHT)
                .child(Row::new().children([min_btn, max_btn, close_btn])),
        )
    }
}

fn caption_button(
    icon_kind: CaptionIcon,
    is_close: bool,
    theme: CodeTheme,
    on_press: impl Fn() + 'static,
) -> AnyWidget {
    Button::new()
        .no_decor()
        .on_press(on_press)
        .build(move |state: ButtonVisualState| {
            let bg = if is_close {
                if state.is_pressed {
                    WindowCaptionButtons::CLOSE_PRESSED_BG
                } else if state.is_hovered {
                    WindowCaptionButtons::CLOSE_HOVER_BG
                } else {
                    Color::Transparent
                }
            } else if state.is_pressed {
                theme.text.with_alpha(0.12)
            } else if state.is_hovered {
                theme.text.with_alpha(0.07)
            } else {
                Color::Transparent
            };
            let fg = if is_close && (state.is_hovered || state.is_pressed) {
                Color::WHITE
            } else if state.is_hovered || state.is_pressed {
                theme.text
            } else {
                theme.text.with_alpha(0.85)
            };
            Container::new()
                .width(WindowCaptionButtons::BUTTON_WIDTH)
                .height(WindowCaptionButtons::BUTTON_HEIGHT)
                .color(bg)
                .child(
                    Center::new().child(
                        Svg::new(caption_icon(icon_kind))
                            .width(WindowCaptionButtons::ICON_SIZE)
                            .height(WindowCaptionButtons::ICON_SIZE)
                            .style("path", SvgStyle::new().stroke(fg).stroke_width(1.0)),
                    ),
                )
        })
        .notype()
}

/// Transparent wrapper element that observes `WindowId::is_maximized()` during layout/paint passes
/// (such as after `WindowEvent::Resized`) and notifies `on_change` only when the state flips.
struct MaximizeSync {
    window_id: WindowId,
    expected: bool,
    on_change: Rc<dyn Fn(bool)>,
    child: AnyWidget,
}

impl MaximizeSync {
    fn new(
        window_id: WindowId,
        expected: bool,
        on_change: impl Fn(bool) + 'static,
        child: impl Widget + 'static,
    ) -> Self {
        Self {
            window_id,
            expected,
            on_change: Rc::new(on_change),
            child: child.notype(),
        }
    }
}

impl Widget for MaximizeSync {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        RawMaximizeSync {
            window_id: self.window_id,
            reported: Cell::new(self.expected),
            on_change: self.on_change,
            child: self.child.to_element(ctx),
        }
        .boxed()
    }

    fn name(&self) -> &'static str {
        "MaximizeSync"
    }
}

struct RawMaximizeSync {
    window_id: WindowId,
    reported: Cell<bool>,
    on_change: Rc<dyn Fn(bool)>,
    child: AnyElement,
}

impl RawMaximizeSync {
    #[inline]
    fn poll(&self) {
        let now = self.window_id.is_maximized();
        if now != self.reported.get() {
            self.reported.set(now);
            (self.on_change)(now);
        }
    }
}

impl VisitorElement for RawMaximizeSync {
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

impl Element for RawMaximizeSync {
    fn name(&self) -> &'static str {
        "MaximizeSync"
    }
}

impl EventElement for RawMaximizeSync {}

impl LayoutElement for RawMaximizeSync {
    #[inline]
    fn size(&self) -> Option<Size> {
        None
    }

    fn layout(&self, ctx: &BuildContext) -> ResolvedSize {
        self.poll();
        self.child.layout(ctx)
    }

    fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
        self.child.computed_size(ctx)
    }
}

impl Drawable for RawMaximizeSync {
    fn update(&self, ctx: &BuildContext) {
        self.poll();
        self.child.update(ctx);
    }

    #[inline]
    fn can_paint(&self, _ctx: &BuildContext) -> bool {
        true
    }

    fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
        self.window_id.is_maximized() != self.reported.get()
    }

    fn paint(&self, _ctx: &BuildContext) {
        self.poll();
    }

    fn sync_paint_state(&self, ctx: &BuildContext) -> bool {
        self.poll();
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

impl Rebuildable for RawMaximizeSync {}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer::quiver::HeadlessOptions;
    use aimer::quiver::windows::host::{Request, WindowCommand, drain, mark_maximized, mark_open};
    use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
    use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    use aimer::style::AnimatedTheme;
    use aimer::time::Duration;
    use aimer::{AimerApp, SizedBox};

    #[test]
    fn all_caption_button_svgs_parse_cleanly() {
        for kind in [
            CaptionIcon::Minimize,
            CaptionIcon::Maximize,
            CaptionIcon::Restore,
            CaptionIcon::Close,
        ] {
            let _ = caption_icon(kind);
        }
    }

    #[test]
    fn caption_buttons_dispatch_minimize_toggle_maximize_and_close_commands() {
        let widget = AnimatedTheme::new()
            .data(CodeTheme::dark())
            .duration(Duration::ZERO)
            .child(WindowCaptionButtons::new());
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(200, 60),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);
        drain();

        let click_at = |app: &mut aimer::quiver::HeadlessAimerApp<_>, x: f64, y: f64| {
            let device_id = DeviceId::dummy();
            app.send_window_event(WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(x, y),
            });
            for state in [ElementState::Pressed, ElementState::Released] {
                app.send_window_event(WindowEvent::MouseInput {
                    device_id,
                    state,
                    button: MouseButton::Left,
                });
            }
            app.pump_frames(1);
        };

        // Minimize (x=23), Maximize/Restore (x=69), Close (x=115).
        click_at(&mut app, 23.0, 19.0);
        click_at(&mut app, 69.0, 19.0);
        click_at(&mut app, 115.0, 19.0);

        let commands: Vec<WindowCommand> = drain()
            .into_iter()
            .filter_map(|req| match req {
                Request::Command(WindowId::MAIN, cmd) => Some(cmd),
                _ => None,
            })
            .collect();
        assert_eq!(
            commands,
            vec![
                WindowCommand::SetMinimized(true),
                WindowCommand::ToggleMaximized,
                WindowCommand::Close,
            ]
        );
    }

    #[test]
    fn maximize_sync_notifies_when_host_flips_maximized_state_on_resize() {
        mark_open(WindowId::MAIN);
        mark_maximized(WindowId::MAIN, false);

        let observed = Rc::new(RefCell::new(Vec::new()));
        let observed_cb = Rc::clone(&observed);
        let widget = MaximizeSync::new(
            WindowId::MAIN,
            false,
            move |next| observed_cb.borrow_mut().push(next),
            SizedBox::new().width(138.0).height(38.0),
        );
        let mut app = AimerApp::start_headless_with(
            widget,
            HeadlessOptions {
                size: PhysicalSize::new(200, 60),
                scale_factor: 1.0,
            },
        );
        app.pump_frames(2);
        assert!(observed.borrow().is_empty());

        // Simulate host reporting maximize followed by resize.
        mark_maximized(WindowId::MAIN, true);
        app.send_window_event(WindowEvent::Resized(PhysicalSize::new(1920, 1080)));
        app.pump_frames(2);
        assert_eq!(*observed.borrow(), vec![true]);

        // Simulate restoring the window.
        mark_maximized(WindowId::MAIN, false);
        app.send_window_event(WindowEvent::Resized(PhysicalSize::new(1100, 720)));
        app.pump_frames(2);
        assert_eq!(*observed.borrow(), vec![true, false]);
    }
}
