//! The popup's window: a panel that never takes the keyboard from the terminal,
//! and the view that draws a scene in it and passes the mouse on.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::{Retained, autoreleasepool};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability};
use objc2_app_kit::{
    NSAppearanceCustomization as _, NSAppearanceNameDarkAqua, NSAppearanceNameVibrantDark, NSApplication,
    NSBackingStoreType, NSColor, NSEvent, NSFloatingWindowLevel, NSPanel, NSScreen, NSView, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSPoint, NSRect, NSSize, NSString};

use crate::draw::{Clock, Resources, draw};
use crate::scene::{Rect, Scene};

/// Names the popup's window, so that its level can follow the terminal's.
const OVERLAY_WINDOW_TITLE: &str = "Fastab Autocomplete";

/// What the view draws. AppKit may ask for it at any time, so it never needs the
/// application's state.
#[derive(Default)]
pub(crate) struct Canvas {
    scene: RefCell<Rc<Scene>>,
    pub(crate) resources: Resources,
    pub(crate) clock: Clock,
    on_mouse: RefCell<Option<MouseHandler>>,
}

type MouseHandler = Rc<dyn Fn(Mouse)>;

/// Points from the top left of the window.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Mouse {
    Down((f32, f32)),
    Up((f32, f32)),
    Wheel { at: (f32, f32), delta: (f32, f32) },
}

/// Being made of AppKit objects that belong to the main thread, it cannot leave
/// that thread either.
pub(crate) struct Panel {
    window: Retained<NSPanel>,
    view: Retained<PopupView>,
    pub(crate) canvas: Rc<Canvas>,
    frame: Option<[f64; 4]>,
}

impl Panel {
    /// `None` off the main thread. The panel starts out hidden.
    pub(crate) fn open(on_mouse: impl Fn(Mouse) + 'static) -> Option<Self> {
        let mtm = MainThreadMarker::new();
        debug_assert!(mtm.is_some(), "the popup's window belongs to the main thread");
        let mtm = mtm?;
        let canvas = Rc::new(Canvas::default());
        *canvas.on_mouse.borrow_mut() = Some(Rc::new(on_mouse));
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let window = unsafe {
            NSPanel::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                frame,
                // It takes clicks without making this app the active one.
                NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::NSBackingStoreBuffered,
                false,
            )
        };
        window.setTitle(&NSString::from_str(OVERLAY_WINDOW_TITLE));
        window.setLevel(NSFloatingWindowLevel);
        window.setHasShadow(false);
        window.setOpaque(false);
        // Saying so explicitly also keeps clicks on its transparent margin.
        window.setIgnoresMouseEvents(false);
        unsafe {
            window.setReleasedWhenClosed(false);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    // In Mission Control.
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            window.setAnimationBehavior(NSWindowAnimationBehavior::None);
            window.setHidesOnDeactivate(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
        }
        let view = PopupView::new(mtm, frame, canvas.clone());
        window.setContentView(Some(&view));
        Some(Self {
            window,
            view,
            canvas,
            frame: None,
        })
    }

    pub(crate) fn scene(&self) -> Rc<Scene> {
        self.canvas.scene.borrow().clone()
    }

    pub(crate) fn set_scene(&self, scene: Scene) {
        self.canvas.clock.follow(&scene);
        self.canvas.resources.follow(&scene);
        *self.canvas.scene.borrow_mut() = Rc::new(scene);
        unsafe { self.view.setNeedsDisplay(true) };
    }

    pub(crate) fn redraw(&self, rect: Rect) {
        // A point more on each side, for what antialiasing touches.
        let rect = NSRect::new(
            NSPoint::new(f64::from(rect.x) - 1.0, f64::from(rect.y) - 1.0),
            NSSize::new(f64::from(rect.width) + 2.0, f64::from(rect.height) + 2.0),
        );
        unsafe { self.view.setNeedsDisplayInRect(rect) };
    }

    /// Shows the panel with its top left corner at a global Quartz point. False
    /// for a place or a size no window can have, which AppKit raises over.
    pub(crate) fn show_at(&mut self, (x, y): (f64, f64), (width, height): (f64, f64)) -> bool {
        if !is_showable(x, y, width, height) {
            return false;
        }
        let (origin_y, primary_height) = screens()
            .first()
            .map(|screen| screen.frame())
            .map_or((0.0, 0.0), |frame| (frame.origin.y, frame.size.height));
        let y = quartz_y_to_cocoa_frame_y(y, height, origin_y, primary_height);
        let next = [x, y, width, height];
        if self.frame != Some(next) {
            self.frame = Some(next);
            // Size and place change together, with the new scene drawn.
            let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
            self.window.setFrame_display(frame, true);
        }
        if !self.window.isVisible() {
            unsafe { self.window.orderFrontRegardless() };
        }
        true
    }

    /// Lets go of the rows and their pictures too; showing draws a new scene.
    pub(crate) fn hide(&self) {
        self.window.orderOut(None);
        let nothing = Rc::<Scene>::default();
        self.canvas.resources.follow(&nothing);
        *self.canvas.scene.borrow_mut() = nothing;
    }
}

fn is_showable(x: f64, y: f64, width: f64, height: f64) -> bool {
    [x, y, width, height].iter().all(|value| value.is_finite()) && width > 0.0 && height > 0.0
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.canvas.on_mouse.borrow_mut().take();
        self.window.orderOut(None);
        self.window.close();
    }
}

declare_class!(
    struct PopupView;

    // SAFETY: NSView only asks that its subclasses stay on the main thread, and
    // this has no `Drop`.
    unsafe impl ClassType for PopupView {
        type Super = NSView;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "FastabPopupView";
    }

    impl DeclaredClass for PopupView {
        type Ivars = Rc<Canvas>;
    }

    unsafe impl PopupView {
        #[method(isFlipped)]
        fn is_flipped(&self) -> bool {
            true
        }

        /// The panel is never key, so every click is a first one.
        #[method(acceptsFirstMouse:)]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[method(drawRect:)]
        fn draw_rect(&self, dirty: NSRect) {
            let canvas = self.ivars();
            let scene = canvas.scene.borrow().clone();
            let dirty = Rect::new(
                dirty.origin.x as f32,
                dirty.origin.y as f32,
                dirty.size.width as f32,
                dirty.size.height as f32,
            );
            draw(&scene, &canvas.resources, &canvas.clock, dirty);
        }

        #[method(mouseDown:)]
        fn mouse_down(&self, event: &NSEvent) {
            self.pass_on(Mouse::Down(self.point_of(event)));
        }

        #[method(mouseUp:)]
        fn mouse_up(&self, event: &NSEvent) {
            self.pass_on(Mouse::Up(self.point_of(event)));
        }

        #[method(scrollWheel:)]
        fn scroll_wheel(&self, event: &NSEvent) {
            /// What one notch of an ordinary wheel stands for.
            const LINE: f64 = 20.0;
            let delta = unsafe {
                let unit = if event.hasPreciseScrollingDeltas() { 1.0 } else { LINE };
                (
                    (event.scrollingDeltaX() * unit) as f32,
                    (event.scrollingDeltaY() * unit) as f32,
                )
            };
            self.pass_on(Mouse::Wheel {
                at: self.point_of(event),
                delta,
            });
        }
    }
);

impl PopupView {
    fn new(mtm: MainThreadMarker, frame: NSRect, canvas: Rc<Canvas>) -> Retained<Self> {
        let this = mtm.alloc().set_ivars(canvas);
        unsafe { msg_send_id![super(this), initWithFrame: frame] }
    }

    fn point_of(&self, event: &NSEvent) -> (f32, f32) {
        let point = self.convertPoint_fromView(unsafe { event.locationInWindow() }, None);
        (point.x as f32, point.y as f32)
    }

    fn pass_on(&self, mouse: Mouse) {
        // The handler may close the window this came from.
        let handler = self.ivars().on_mouse.borrow().clone();
        if let Some(handler) = handler {
            handler(mouse);
        }
    }
}

/// The popup floats just above the terminal, which may float itself. Has to be
/// called on the main thread.
pub fn set_overlay_window_level(level: i64) {
    let mtm = MainThreadMarker::new();
    debug_assert!(mtm.is_some(), "the popup's window belongs to the main thread");
    let Some(mtm) = mtm else { return };
    autoreleasepool(|_| {
        let wanted = NSString::from_str(OVERLAY_WINDOW_TITLE);
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.title() == wanted {
                window.setLevel(level as isize);
            }
        }
    });
}

/// Convert a global Quartz (top-left, origin at the top of the primary display)
/// Y into a Cocoa `NSWindow` frame origin Y (bottom-left of the primary display).
pub fn quartz_y_to_cocoa_frame_y(quartz_y: f64, height: f64, primary_origin_y: f64, primary_height: f64) -> f64 {
    primary_origin_y + primary_height - quartz_y - height
}

/// The first is the display that anchors the global coordinate space, the one
/// carrying the menu bar, whose Cocoa origin is `(0, 0)` and whose top edge is
/// Quartz `y = 0`.
///
/// Deliberately **not** `NSScreen.mainScreen`, which is whichever display holds
/// the key window and therefore moves with focus. On a single display the two
/// agree; with an external monitor `mainScreen` shifts the flip anchor by the
/// difference between the two screens' top edges and the overlay lands at the
/// wrong height.
///
/// The binding asks for the main thread, which reading the list does not need.
fn screens() -> Retained<NSArray<NSScreen>> {
    unsafe { msg_send_id![NSScreen::class(), screens] }
}

/// Flip one Cocoa screen frame (bottom-left origin) into the Quartz rect space
/// that Accessibility caret coordinates use (top-left origin, `y` growing down
/// from the primary display's top edge).
fn cocoa_screen_to_quartz(frame: (f64, f64, f64, f64), primary_top: f64) -> (f64, f64, f64, f64) {
    let (x, y, width, height) = frame;
    (x, primary_top - (y + height), width, height)
}

/// Screens as Quartz rects `(x, y, width, height)` with origin at the top-left of
/// the primary display — the same space Accessibility caret coordinates use.
pub fn screens_quartz() -> Vec<(f64, f64, f64, f64)> {
    autoreleasepool(|_| {
        let screens = screens();
        let Some(primary) = screens.first().map(|screen| screen.frame()) else {
            return Vec::new();
        };
        let primary_top = primary.origin.y + primary.size.height;
        // The primary display stays first. IME caret coordinates arrive in
        // Cocoa's global bottom-left space, whose Y conversion is anchored to
        // this screen rather than whichever display holds the caret, and callers
        // read `screens[0]` for that anchor.
        screens
            .iter()
            .map(|screen| {
                let NSRect { origin, size } = screen.frame();
                cocoa_screen_to_quartz((origin.x, origin.y, size.width, size.height), primary_top)
            })
            .collect()
    })
}

/// Best-effort read of the process-wide AppKit appearance. Defaults to dark when
/// NSApplication is not ready yet (common during early startup).
pub fn system_appearance_is_dark() -> bool {
    autoreleasepool(|_| unsafe {
        // As for the screens, any thread may ask.
        let app: Option<Retained<NSApplication>> = msg_send_id![NSApplication::class(), sharedApplication];
        app.is_none_or(|app| {
            let name = app.effectiveAppearance().name();
            *name == *NSAppearanceNameDarkAqua || *name == *NSAppearanceNameVibrantDark
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{cocoa_screen_to_quartz, is_showable, quartz_y_to_cocoa_frame_y};

    #[test]
    fn only_a_real_place_and_size_can_be_shown() {
        assert!(is_showable(-1920.0, -450.0, 320.0, 140.0));
        assert!(!is_showable(f64::NAN, 0.0, 320.0, 140.0));
        assert!(!is_showable(0.0, f64::INFINITY, 320.0, 140.0));
        assert!(!is_showable(0.0, 0.0, f64::NAN, 140.0));
        assert!(!is_showable(0.0, 0.0, 0.0, 140.0));
        assert!(!is_showable(0.0, 0.0, 320.0, -1.0));
    }

    #[test]
    fn quartz_to_cocoa_uses_primary_display_height() {
        // 900px primary, caret 100px from the top, 140px overlay → Cocoa origin 660.
        assert_eq!(quartz_y_to_cocoa_frame_y(100.0, 140.0, 0.0, 900.0), 660.0);
    }

    #[test]
    fn quartz_to_cocoa_top_left_matches_tao_set_frame_top_left() {
        // Quartz y=100 on a 900px primary → Cocoa top-left y=800.
        assert_eq!(quartz_y_to_cocoa_frame_y(100.0, 0.0, 0.0, 900.0), 800.0);
    }

    #[test]
    fn quartz_to_cocoa_accounts_for_primary_origin() {
        assert_eq!(quartz_y_to_cocoa_frame_y(50.0, 20.0, 200.0, 800.0), 930.0);
    }

    #[test]
    fn primary_screen_maps_onto_quartz_origin() {
        let primary = (0.0, 0.0, 1440.0, 900.0);
        assert_eq!(cocoa_screen_to_quartz(primary, 900.0), (0.0, 0.0, 1440.0, 900.0));
    }

    #[test]
    fn taller_external_monitor_reaches_above_quartz_zero() {
        // 1440x900 laptop as primary, a 2560x1440 display to its right and
        // bottom-aligned with it: Cocoa (1440, 0). Its top edge sits 540px above
        // the primary's, which is negative Y in the caret's Quartz space.
        let external = (1440.0, 0.0, 2560.0, 1440.0);
        assert_eq!(
            cocoa_screen_to_quartz(external, 900.0),
            (1440.0, -540.0, 2560.0, 1440.0)
        );
    }

    #[test]
    fn external_monitor_below_the_primary_gets_positive_quartz_y() {
        // Display stacked under the laptop: its top edge starts where the
        // primary's bottom edge ends.
        let below = (0.0, -1080.0, 1920.0, 1080.0);
        assert_eq!(cocoa_screen_to_quartz(below, 900.0), (0.0, 900.0, 1920.0, 1080.0));
    }

    #[test]
    fn quartz_flip_is_anchored_to_the_primary_not_the_focused_screen() {
        // Caret 200px down the global Quartz space with a 140px overlay. The
        // answer must come from the 900px primary; anchoring to the bottom-
        // aligned 1440px external display that holds the key window would drop
        // the overlay 540px too low.
        assert_eq!(quartz_y_to_cocoa_frame_y(200.0, 140.0, 0.0, 900.0), 560.0);
        assert_eq!(quartz_y_to_cocoa_frame_y(200.0, 140.0, 0.0, 1440.0), 1100.0);
    }
}
