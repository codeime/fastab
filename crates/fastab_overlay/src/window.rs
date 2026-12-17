//! The popup's window: a panel that never takes the keyboard from the terminal,
//! and the view that draws a scene in it and passes the mouse on.

#![allow(unexpected_cfgs)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use cocoa::base::{BOOL, NO, YES, id, nil};
use cocoa::foundation::{NSArray, NSPoint, NSRect, NSSize, NSString};
use objc::declare::ClassDecl;
use objc::rc::{StrongPtr, autoreleasepool};
use objc::runtime::{Object, Sel};
use objc::{class, msg_send, sel, sel_impl};

use crate::draw::{Clock, Resources, draw, ns_string};
use crate::scene::{Rect, Scene};

/// The panel takes clicks without making this app the active one.
const NS_WINDOW_STYLE_NONACTIVATING_PANEL: usize = 1 << 7;
const NS_WINDOW_ANIMATION_BEHAVIOR_NONE: isize = 2;
const NS_BACKING_STORE_BUFFERED: usize = 2;
const NS_FLOATING_WINDOW_LEVEL: isize = 3;
const NS_WINDOW_COLLECTION_BEHAVIOR: usize = (1 << 0) // every space
    | (1 << 4) // stationary in Mission Control
    | (1 << 8); // over full-screen apps

/// Names the popup's window, so that its level can follow the terminal's.
pub const OVERLAY_WINDOW_TITLE: &str = "Fastab Autocomplete";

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

thread_local! {
    /// By the address of the view each belongs to.
    static CANVASES: RefCell<HashMap<usize, Rc<Canvas>>> = RefCell::default();
}

fn canvas_of(view: &Object) -> Option<Rc<Canvas>> {
    let key = std::ptr::from_ref(view) as usize;
    CANVASES.with(|canvases| canvases.borrow().get(&key).cloned())
}

pub(crate) struct Panel {
    window: StrongPtr,
    view: StrongPtr,
    pub(crate) canvas: Rc<Canvas>,
    frame: Option<[f64; 4]>,
}

impl Panel {
    /// Has to be called on the main thread. The panel starts out hidden.
    pub(crate) fn open(on_mouse: impl Fn(Mouse) + 'static) -> Option<Self> {
        register_classes();
        let canvas = Rc::new(Canvas::default());
        *canvas.on_mouse.borrow_mut() = Some(Rc::new(on_mouse));
        unsafe {
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
            let window: id = msg_send![class!(NSPanel), alloc];
            let window: id = msg_send![window,
                initWithContentRect: frame
                styleMask: NS_WINDOW_STYLE_NONACTIVATING_PANEL
                backing: NS_BACKING_STORE_BUFFERED
                defer: NO];
            if window == nil {
                return None;
            }
            let window = StrongPtr::new(window);
            let _: () = msg_send![*window, setReleasedWhenClosed: NO];
            let _: () = msg_send![*window, setTitle: *ns_string(OVERLAY_WINDOW_TITLE)];
            let _: () = msg_send![*window, setLevel: NS_FLOATING_WINDOW_LEVEL];
            let _: () = msg_send![*window, setCollectionBehavior: NS_WINDOW_COLLECTION_BEHAVIOR];
            let _: () = msg_send![*window, setAnimationBehavior: NS_WINDOW_ANIMATION_BEHAVIOR_NONE];
            let _: () = msg_send![*window, setHidesOnDeactivate: NO];
            let _: () = msg_send![*window, setHasShadow: NO];
            let _: () = msg_send![*window, setOpaque: NO];
            let clear: id = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![*window, setBackgroundColor: clear];
            // Saying so explicitly also keeps clicks on its transparent margin.
            let _: () = msg_send![*window, setIgnoresMouseEvents: NO];

            let view: id = msg_send![class!(FastabPopupView), alloc];
            let view: id = msg_send![view, initWithFrame: frame];
            if view == nil {
                return None;
            }
            let view = StrongPtr::new(view);
            CANVASES.with(|canvases| canvases.borrow_mut().insert(*view as usize, canvas.clone()));
            let _: () = msg_send![*window, setContentView: *view];
            Some(Self {
                window,
                view,
                canvas,
                frame: None,
            })
        }
    }

    pub(crate) fn scene(&self) -> Rc<Scene> {
        self.canvas.scene.borrow().clone()
    }

    pub(crate) fn set_scene(&self, scene: Scene) {
        self.canvas.clock.follow(&scene);
        self.canvas.resources.follow(&scene);
        *self.canvas.scene.borrow_mut() = Rc::new(scene);
        unsafe {
            let _: () = msg_send![*self.view, setNeedsDisplay: YES];
        }
    }

    pub(crate) fn redraw(&self, rect: Rect) {
        // A point more on each side, for what antialiasing touches.
        let rect = NSRect::new(
            NSPoint::new(f64::from(rect.x) - 1.0, f64::from(rect.y) - 1.0),
            NSSize::new(f64::from(rect.width) + 2.0, f64::from(rect.height) + 2.0),
        );
        unsafe {
            let _: () = msg_send![*self.view, setNeedsDisplayInRect: rect];
        }
    }

    /// Shows the panel with its top left corner at a global Quartz point. False
    /// for a place or a size no window can have, which AppKit raises over.
    pub(crate) fn show_at(&mut self, (x, y): (f64, f64), (width, height): (f64, f64)) -> bool {
        if !is_showable(x, y, width, height) {
            return false;
        }
        let (origin_y, primary_height) = primary_screen_cocoa().unwrap_or((0.0, 0.0));
        let y = quartz_y_to_cocoa_frame_y(y, height, origin_y, primary_height);
        let next = [x, y, width, height];
        unsafe {
            if self.frame != Some(next) {
                self.frame = Some(next);
                // Size and place change together, with the new scene drawn.
                let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
                let _: () = msg_send![*self.window, setFrame: frame display: YES];
            }
            let visible: BOOL = msg_send![*self.window, isVisible];
            if visible == NO {
                let _: () = msg_send![*self.window, orderFrontRegardless];
            }
        }
        true
    }

    /// Lets go of the rows and their pictures too; showing draws a new scene.
    pub(crate) fn hide(&self) {
        unsafe {
            let _: () = msg_send![*self.window, orderOut: nil];
        }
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
        CANVASES.with(|canvases| canvases.borrow_mut().remove(&(*self.view as usize)));
        unsafe {
            let _: () = msg_send![*self.window, orderOut: nil];
            let _: () = msg_send![*self.window, close];
        }
    }
}

fn register_classes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let Some(mut view) = ClassDecl::new("FastabPopupView", class!(NSView)) else {
            return;
        };
        unsafe {
            view.add_method(sel!(isFlipped), answer_yes as extern "C" fn(&Object, Sel) -> BOOL);
            view.add_method(
                sel!(acceptsFirstMouse:),
                accepts_first_mouse as extern "C" fn(&Object, Sel, id) -> BOOL,
            );
            view.add_method(sel!(drawRect:), draw_rect as extern "C" fn(&Object, Sel, NSRect));
            view.add_method(sel!(mouseDown:), mouse_down as extern "C" fn(&Object, Sel, id));
            view.add_method(sel!(mouseUp:), mouse_up as extern "C" fn(&Object, Sel, id));
            view.add_method(sel!(scrollWheel:), scroll_wheel as extern "C" fn(&Object, Sel, id));
        }
        view.register();
    });
}

extern "C" fn answer_yes(_view: &Object, _: Sel) -> BOOL {
    YES
}

/// The panel is never key, so every click is a first one.
extern "C" fn accepts_first_mouse(_view: &Object, _: Sel, _event: id) -> BOOL {
    YES
}

extern "C" fn draw_rect(view: &Object, _: Sel, dirty: NSRect) {
    let Some(canvas) = canvas_of(view) else {
        return;
    };
    let scene = canvas.scene.borrow().clone();
    let dirty = Rect::new(
        dirty.origin.x as f32,
        dirty.origin.y as f32,
        dirty.size.width as f32,
        dirty.size.height as f32,
    );
    draw(&scene, &canvas.resources, &canvas.clock, dirty);
}

extern "C" fn mouse_down(view: &Object, _: Sel, event: id) {
    pass_on(view, Mouse::Down(point_of(view, event)));
}

extern "C" fn mouse_up(view: &Object, _: Sel, event: id) {
    pass_on(view, Mouse::Up(point_of(view, event)));
}

extern "C" fn scroll_wheel(view: &Object, _: Sel, event: id) {
    /// What one notch of an ordinary wheel stands for.
    const LINE: f64 = 20.0;
    let delta = unsafe {
        let x: f64 = msg_send![event, scrollingDeltaX];
        let y: f64 = msg_send![event, scrollingDeltaY];
        let precise: BOOL = msg_send![event, hasPreciseScrollingDeltas];
        let unit = if precise == YES { 1.0 } else { LINE };
        ((x * unit) as f32, (y * unit) as f32)
    };
    pass_on(
        view,
        Mouse::Wheel {
            at: point_of(view, event),
            delta,
        },
    );
}

fn point_of(view: &Object, event: id) -> (f32, f32) {
    unsafe {
        let point: NSPoint = msg_send![event, locationInWindow];
        let point: NSPoint = msg_send![view, convertPoint: point fromView: nil];
        (point.x as f32, point.y as f32)
    }
}

fn pass_on(view: &Object, mouse: Mouse) {
    // The handler may close the window this came from.
    let handler = canvas_of(view).and_then(|canvas| canvas.on_mouse.borrow().clone());
    if let Some(handler) = handler {
        handler(mouse);
    }
}

/// The popup floats just above the terminal, which may float itself.
pub fn set_overlay_window_level(level: i64) {
    autoreleasepool(|| unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let windows: id = msg_send![app, windows];
        if windows == nil {
            return;
        }
        let wanted = ns_string(OVERLAY_WINDOW_TITLE);
        for index in 0..NSArray::count(windows) {
            let window: id = windows.objectAtIndex(index);
            let title: id = msg_send![window, title];
            if title == nil {
                continue;
            }
            let equal: BOOL = msg_send![title, isEqualToString: *wanted];
            if equal == YES {
                let _: () = msg_send![window, setLevel: level as isize];
            }
        }
    });
}

/// Convert a global Quartz (top-left, origin at the top of the primary display)
/// Y into a Cocoa `NSWindow` frame origin Y (bottom-left of the primary display).
pub fn quartz_y_to_cocoa_frame_y(quartz_y: f64, height: f64, primary_origin_y: f64, primary_height: f64) -> f64 {
    primary_origin_y + primary_height - quartz_y - height
}

/// The display that anchors the global coordinate space: `NSScreen.screens[0]`,
/// the one carrying the menu bar, whose Cocoa origin is `(0, 0)` and whose top
/// edge is Quartz `y = 0`.
///
/// Deliberately **not** `NSScreen.mainScreen`, which is whichever display holds
/// the key window and therefore moves with focus. On a single display the two
/// agree; with an external monitor `mainScreen` shifts the flip anchor by the
/// difference between the two screens' top edges and the overlay lands at the
/// wrong height.
#[cfg(target_os = "macos")]
fn primary_screen() -> Option<id> {
    unsafe {
        let screens: id = msg_send![class!(NSScreen), screens];
        if screens == nil || NSArray::count(screens) == 0 {
            return None;
        }
        let primary: id = screens.objectAtIndex(0);
        if primary == nil { None } else { Some(primary) }
    }
}

fn primary_screen_cocoa() -> Option<(f64, f64)> {
    #[cfg(target_os = "macos")]
    unsafe {
        let screen = primary_screen()?;
        let frame: NSRect = msg_send![screen, frame];
        Some((frame.origin.y, frame.size.height))
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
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
    #[cfg(target_os = "macos")]
    unsafe {
        autoreleasepool(|| {
            let screens: id = msg_send![class!(NSScreen), screens];
            if screens == nil {
                return Vec::new();
            }
            let count = NSArray::count(screens);
            if count == 0 {
                return Vec::new();
            }
            let primary: id = screens.objectAtIndex(0);
            if primary == nil {
                return Vec::new();
            }
            let primary_frame: NSRect = msg_send![primary, frame];
            let primary_top = primary_frame.origin.y + primary_frame.size.height;
            let mut out = Vec::with_capacity(count as usize);
            // The primary display stays first. IME caret coordinates arrive in
            // Cocoa's global bottom-left space, whose Y conversion is anchored
            // to this screen rather than whichever display holds the caret, and
            // callers read `screens[0]` for that anchor.
            for i in 0..count {
                let screen: id = screens.objectAtIndex(i);
                let frame: NSRect = msg_send![screen, frame];
                out.push(cocoa_screen_to_quartz(
                    (frame.origin.x, frame.origin.y, frame.size.width, frame.size.height),
                    primary_top,
                ));
            }
            out
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// Best-effort read of the process-wide AppKit appearance. Defaults to dark when
/// NSApplication is not ready yet (common during early startup).
pub fn system_appearance_is_dark() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        autoreleasepool(|| {
            let app: id = msg_send![class!(NSApplication), sharedApplication];
            if app == nil {
                return true;
            }
            let appearance: id = msg_send![app, effectiveAppearance];
            if appearance == nil {
                return true;
            }
            let name: id = msg_send![appearance, name];
            if name == nil {
                return true;
            }
            let dark: id = NSString::alloc(nil).init_str("NSAppearanceNameDarkAqua");
            let _: id = msg_send![dark, autorelease];
            let vibrant: id = NSString::alloc(nil).init_str("NSAppearanceNameVibrantDark");
            let _: id = msg_send![vibrant, autorelease];
            let is_dark: BOOL = msg_send![name, isEqualToString: dark];
            let is_vibrant: BOOL = msg_send![name, isEqualToString: vibrant];
            is_dark == YES || is_vibrant == YES
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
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
