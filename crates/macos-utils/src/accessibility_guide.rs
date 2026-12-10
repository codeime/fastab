//! SnipLite / PermissionFlow-style Accessibility grant:
//!
//! - On macOS < 27.3 (including 27.2.x): clear any cdhash-stale TCC row, restart
//!   System Settings so the deep-link always lands on the right pane, dock a
//!   `420×176` frosted glass card below the list with a 3-step bar, glowing
//!   draggable app row, and animated hand pointing toward the list.
//! - On macOS >= 27.3: Apple removed dragging `.app` bundles into privacy lists
//!   and renamed the pane to System & App Protection Override. Instead of a
//!   misleading drag row, raise the native system prompt, open the pane, and
//!   dock a clean 3-step toggle guide with a one-click "Prompt Again" button.
//! - On both: auto-hide when System Settings moves to another Space, and as soon
//!   as `AXIsProcessTrusted()` becomes true, dismiss the guide, close System
//!   Settings, and bring FasTab back to the front.

#![allow(unexpected_cfgs)]

use std::ffi::CStr;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Duration;

use cocoa::base::{NO, YES, id, nil};
use cocoa::foundation::{NSPoint, NSRect, NSSize, NSString};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::context::CGContext;
use core_graphics::display::{CGPoint, CGRect, CGSize, CGWindowListCopyWindowInfo};
use core_graphics::window::{
    kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowListExcludeDesktopElements, kCGWindowListOptionAll,
    kCGWindowListOptionOnScreenOnly, kCGWindowOwnerName, kCGWindowOwnerPID,
};
use objc::declare::ClassDecl;
use objc::rc::autoreleasepool;
use objc::runtime::{BOOL, Class, Object, Sel};
use objc::{class, msg_send, sel, sel_impl};
use tracing::debug;

use crate::accessibility::{
    accessibility_is_enabled, current_os_supports_accessibility_drag, open_accessibility, prompt_for_accessibility,
};
use crate::applications::running_application_pids;
use crate::bundle::{get_bundle_identifier, get_bundle_path};

const CARD_WIDTH: f64 = 420.0;
const CARD_HEIGHT: f64 = 176.0;
const CARD_GAP: f64 = 10.0;
const CARD_MARGIN: f64 = 18.0;
const CARD_CORNER_RADIUS: f64 = 18.0;
const ARROW_TAG: isize = 7101;
const STEP2_TAG: isize = 7102;
const HAND_TAG: isize = 7103;
const CHIP_Y: f64 = 18.0;
const CHIP_HEIGHT: f64 = 50.0;
const CHIP_ICON: f64 = 28.0;
const TITLE_HEIGHT: f64 = 28.0;
const CLOSE_SIZE: f64 = 22.0;
const SETTINGS_GONE_TICKS: u8 = 50;
const NS_DRAG_OPERATION_COPY: usize = 1;
const NS_DRAG_OPERATION_LINK: usize = 2;
const NS_DRAG_OPERATION_GENERIC: usize = 4;
const DRAG_CHIP_RADIUS: f64 = 12.0;
const NS_IMAGE_ALIGN_CENTER: u64 = 0;
const NS_IMAGE_SCALE_PROPORTIONALLY: u64 = 3;

/// 0 unknown, 1 Up, 2 Left, 3 Right.
static ARROW_DIRECTION: AtomicI8 = AtomicI8::new(0);
static PANEL_HIDDEN: AtomicBool = AtomicBool::new(false);
static LAST_TARGET: Mutex<Option<(f64, f64, f64, f64)>> = Mutex::new(None);

/// Same mask as the overlay: click/drag must not activate FasTab.
const NS_WINDOW_STYLE_NONACTIVATING_PANEL: u64 = 1 << 7;
const NS_WINDOW_ANIMATION_BEHAVIOR_NONE: i64 = 2;
const NS_MODAL_PANEL_WINDOW_LEVEL: i64 = 8;
const NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES: u64 = 1 << 0;
const NS_WINDOW_COLLECTION_BEHAVIOR_STATIONARY: u64 = 1 << 4;
const NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE: u64 = 1 << 6;
const NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY: u64 = 1 << 8;
const NS_VISUAL_EFFECT_MATERIAL_POPOVER: i64 = 6;
const NS_VISUAL_EFFECT_BLENDING_BEHIND_WINDOW: i64 = 0;
const NS_VISUAL_EFFECT_STATE_ACTIVE: i64 = 1;
const NS_FONT_WEIGHT_BOLD: f64 = 0.4;
const NS_FONT_WEIGHT_SEMIBOLD: f64 = 0.3;
const NS_FONT_WEIGHT_MEDIUM: f64 = 0.23;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideDirection {
    Up,
    Left,
    Right,
}

impl GuideDirection {
    fn code(self) -> i8 {
        match self {
            Self::Up => 1,
            Self::Left => 2,
            Self::Right => 3,
        }
    }
}

/// Odd epochs are active; closing advances to an even epoch. Delayed callbacks
/// keep their epoch so reopening cannot revive a previous guide's polling loop.
struct GuideLifecycle(AtomicU64);

impl GuideLifecycle {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn is_active(&self) -> bool {
        self.0.load(Ordering::SeqCst) & 1 != 0
    }

    fn begin(&self) -> Option<u64> {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |epoch| {
                (epoch & 1 == 0).then(|| epoch.wrapping_add(1))
            })
            .ok()
            .map(|epoch| epoch.wrapping_add(1))
    }

    fn is_current(&self, epoch: u64) -> bool {
        epoch & 1 != 0 && self.0.load(Ordering::SeqCst) == epoch
    }

    fn dismiss(&self) {
        let _ = self.0.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |epoch| {
            (epoch & 1 != 0).then(|| epoch.wrapping_add(1))
        });
    }
}

static GUIDE: GuideLifecycle = GuideLifecycle::new();
static DRAGGING: AtomicBool = AtomicBool::new(false);
static DRAG_MODE: AtomicBool = AtomicBool::new(true);
static SETTINGS_MISSING: AtomicU8 = AtomicU8::new(0);
/// -1 system locale, 0 English, 1 Chinese.
static PREFER_ZH: AtomicI8 = AtomicI8::new(-1);
static PANEL: Mutex<Option<usize>> = Mutex::new(None);
static REGISTER_CLASSES: Once = Once::new();

pub fn accessibility_guide_is_active() -> bool {
    GUIDE.is_active()
}

/// Open the Accessibility pane and dock a SnipLite-style guide card beside it.
/// Safe to call from a background thread. Does nothing if already granted.
///
/// `prefer_zh` follows the settings page (`dashboard.language`): `Some(true)`
/// Chinese, `Some(false)` English, `None` the system locale.
pub fn begin_accessibility_guide(prefer_zh: Option<bool>) {
    if on_main_thread() {
        start_guide(prefer_zh);
    } else {
        dispatch::Queue::main().exec_async(move || start_guide(prefer_zh));
    }
}

fn start_guide(prefer_zh: Option<bool>) {
    if accessibility_is_enabled() {
        dismiss_guide(false);
        return;
    }
    let Some(epoch) = GUIDE.begin() else {
        if let Some(panel) = panel_ptr() {
            unsafe {
                let _: () = msg_send![panel, orderFrontRegardless];
            }
        }
        return;
    };

    PREFER_ZH.store(
        match prefer_zh {
            Some(false) => 0,
            Some(true) => 1,
            None => -1,
        },
        Ordering::SeqCst,
    );
    let drag_supported = current_os_supports_accessibility_drag();
    DRAG_MODE.store(drag_supported, Ordering::SeqCst);

    // A cdhash-stale grant stays in the list with the switch on, but this
    // process is not trusted. Drop our row so the current binary can be
    // re-added cleanly.
    clear_stale_accessibility_row();

    // An already-open System Settings window frequently ignores deep-link pane
    // switches; quit it first (as SnipLite does), wait briefly for termination,
    // then open the Accessibility / Device Control pane fresh.
    terminate_system_settings();
    open_settings_when_closed(epoch, 20, drag_supported);
}

fn open_settings_when_closed(epoch: u64, tries_left: u8, drag_supported: bool) {
    if !GUIDE.is_current(epoch) {
        return;
    }
    if tries_left > 0 && system_settings_is_running() {
        dispatch::Queue::main().exec_after(Duration::from_millis(100), move || {
            open_settings_when_closed(epoch, tries_left - 1, drag_supported);
        });
        return;
    }
    if !drag_supported {
        let _ = prompt_for_accessibility();
    }
    open_accessibility();
    wait_for_settings(epoch, 0, None);
}

fn wait_for_settings(epoch: u64, attempt: u8, last: Option<(f64, f64, f64, f64)>) {
    if !GUIDE.is_current(epoch) {
        return;
    }
    if DRAGGING.load(Ordering::SeqCst) {
        dispatch::Queue::main().exec_after(Duration::from_millis(50), move || {
            wait_for_settings(epoch, attempt, last);
        });
        return;
    }
    if accessibility_is_enabled() {
        complete_grant();
        return;
    }
    let current = settings_window_cocoa();
    if let Some(settings) = settings_ready_to_dock(current, last, attempt) {
        show_card_beside_settings(epoch, settings);
        return;
    }
    if current.is_none() && last.is_none() && attempt >= 160 {
        dismiss_guide(false);
        return;
    }
    dispatch::Queue::main().exec_after(Duration::from_millis(50), move || {
        wait_for_settings(epoch, attempt.saturating_add(1), current.or(last));
    });
}

fn settings_ready_to_dock(
    current: Option<(f64, f64, f64, f64)>,
    last: Option<(f64, f64, f64, f64)>,
    attempt: u8,
) -> Option<(f64, f64, f64, f64)> {
    if let Some(now) = current {
        let stable = last.is_some_and(|previous| frames_close(previous, now));
        // Wait at least ~0.35s (7 ticks) after first sighting so System Settings
        // finishes its opening animation before the guide glides in.
        if (stable && attempt >= 7) || (attempt >= 60 && last.is_some()) {
            return Some(now);
        }
        return None;
    }
    if attempt >= 120 { last } else { None }
}

fn show_card_beside_settings(epoch: u64, settings: (f64, f64, f64, f64)) {
    if !GUIDE.is_current(epoch) {
        return;
    }
    let screen = visible_screen_containing(settings.0 + settings.2 / 2.0, settings.1 + settings.3 / 2.0);
    let (docked, direction) = docked_card_frame_and_dir(settings, screen);
    if panel_ptr().is_none() {
        present_card_at(docked, direction);
    } else if let Some(panel) = panel_ptr() {
        let frame = rect_from_tuple(docked);
        unsafe {
            let _: () = msg_send![panel, setFrame: frame display: YES];
        }
        update_direction(direction);
    }
    schedule_tick(epoch);
}

fn present_card_at(target: (f64, f64, f64, f64), direction: GuideDirection) {
    if !GUIDE.is_active() || panel_ptr().is_some() {
        return;
    }
    register_classes();

    let end_rect = rect_from_tuple(target);
    let start_rect = slide_offset_rect(end_rect, direction, 18.0);

    let Some(cls) = Class::get("ECAccessibilityGuidePanel") else {
        return;
    };
    unsafe {
        let panel: id = msg_send![cls, alloc];
        let panel: id = msg_send![
            panel,
            initWithContentRect: start_rect
            styleMask: NS_WINDOW_STYLE_NONACTIVATING_PANEL
            backing: 2u64
            defer: NO
        ];
        let _: () = msg_send![panel, setReleasedWhenClosed: NO];
        let _: () = msg_send![panel, setOpaque: NO];
        let _: () = msg_send![panel, setHasShadow: YES];
        let _: () = msg_send![panel, setHidesOnDeactivate: NO];
        let _: () = msg_send![panel, setFloatingPanel: YES];
        let _: () = msg_send![panel, setBecomesKeyOnlyIfNeeded: YES];
        let _: () = msg_send![panel, setLevel: NS_MODAL_PANEL_WINDOW_LEVEL];
        let behavior: u64 = NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES
            | NS_WINDOW_COLLECTION_BEHAVIOR_STATIONARY
            | NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE
            | NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY;
        let _: () = msg_send![panel, setCollectionBehavior: behavior];
        let clear: id = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![panel, setBackgroundColor: clear];
        let _: () = msg_send![panel, setAnimationBehavior: NS_WINDOW_ANIMATION_BEHAVIOR_NONE];
        let _: () = msg_send![panel, setIgnoresMouseEvents: NO];
        let _: () = msg_send![panel, setAlphaValue: 0.0f64];

        let content: id = msg_send![panel, contentView];
        autoreleasepool(|| build_card_content(content, direction));

        *PANEL.lock().unwrap_or_else(|err| err.into_inner()) = Some(panel as usize);
        *LAST_TARGET.lock().unwrap_or_else(|err| err.into_inner()) = Some(target);
        PANEL_HIDDEN.store(false, Ordering::SeqCst);
        update_direction(direction);
        let _: () = msg_send![panel, orderFrontRegardless];
        animate_panel_in(panel, end_rect);
    }
    debug!("accessibility guide card shown");
}

fn slide_offset_rect(rect: NSRect, direction: GuideDirection, distance: f64) -> NSRect {
    let mut out = rect;
    match direction {
        GuideDirection::Up => out.origin.y -= distance,
        GuideDirection::Left => out.origin.x += distance,
        GuideDirection::Right => out.origin.x -= distance,
    }
    out
}

fn animate_panel_in(panel: id, target: NSRect) {
    unsafe {
        let Some(ctx_cls) = Class::get("NSAnimationContext") else {
            let _: () = msg_send![panel, setAlphaValue: 1.0f64];
            let _: () = msg_send![panel, setFrame: target display: YES];
            return;
        };
        let _: () = msg_send![ctx_cls, beginGrouping];
        let ctx: id = msg_send![ctx_cls, currentContext];
        if !ctx.is_null() {
            let _: () = msg_send![ctx, setDuration: 0.34f64];
            if let Some(timing) = Class::get("CAMediaTimingFunction") {
                let curve: id = msg_send![timing, functionWithName: ns_string("easeOut")];
                if !curve.is_null() {
                    let _: () = msg_send![ctx, setTimingFunction: curve];
                }
            }
        }
        let animator: id = msg_send![panel, animator];
        let _: () = msg_send![animator, setAlphaValue: 1.0f64];
        let _: () = msg_send![animator, setFrame: target display: YES];
        let _: () = msg_send![ctx_cls, endGrouping];
    }
}

fn hide_panel_temporarily() {
    if PANEL_HIDDEN.swap(true, Ordering::SeqCst) {
        return;
    }
    *LAST_TARGET.lock().unwrap_or_else(|err| err.into_inner()) = None;
    if let Some(panel) = panel_ptr() {
        unsafe {
            let _: () = msg_send![panel, setAlphaValue: 0.0f64];
            let _: () = msg_send![panel, orderOut: nil];
        }
    }
}

fn show_panel_again(target: (f64, f64, f64, f64), direction: GuideDirection) {
    if !PANEL_HIDDEN.swap(false, Ordering::SeqCst) {
        return;
    }
    *LAST_TARGET.lock().unwrap_or_else(|err| err.into_inner()) = Some(target);
    if let Some(panel) = panel_ptr() {
        let end_rect = rect_from_tuple(target);
        let start_rect = slide_offset_rect(end_rect, direction, 14.0);
        unsafe {
            let _: () = msg_send![panel, setFrame: start_rect display: NO];
            let _: () = msg_send![panel, setAlphaValue: 0.0f64];
            let _: () = msg_send![panel, orderFrontRegardless];
            animate_panel_in(panel, end_rect);
        }
    }
}

fn build_card_content(content: id, initial_dir: GuideDirection) {
    unsafe {
        let bounds: NSRect = msg_send![content, bounds];
        let effect_cls = Class::get("ECAccessibilityCardView").unwrap_or_else(|| class!(NSVisualEffectView));
        let effect: id = msg_send![effect_cls, alloc];
        let effect: id = msg_send![effect, initWithFrame: bounds];
        let _: () = msg_send![effect, setMaterial: NS_VISUAL_EFFECT_MATERIAL_POPOVER];
        let _: () = msg_send![effect, setBlendingMode: NS_VISUAL_EFFECT_BLENDING_BEHIND_WINDOW];
        let _: () = msg_send![effect, setState: NS_VISUAL_EFFECT_STATE_ACTIVE];
        let _: () = msg_send![effect, setAutoresizingMask: 18u64];
        let _: () = msg_send![effect, setWantsLayer: YES];
        let layer: id = msg_send![effect, layer];
        let _: () = msg_send![layer, setCornerRadius: CARD_CORNER_RADIUS];
        let _: () = msg_send![layer, setMasksToBounds: YES];
        adopt_subview(content, effect);
        let _: () = msg_send![content, setWantsLayer: YES];
        let content_layer: id = msg_send![content, layer];
        let _: () = msg_send![content_layer, setCornerRadius: CARD_CORNER_RADIUS];
        let _: () = msg_send![content_layer, setMasksToBounds: YES];

        let zh = prefers_zh();
        let drag_mode = DRAG_MODE.load(Ordering::SeqCst);

        // Header row: 28x28 accent badge + title + direction arrow + close button.
        let header_y = CARD_HEIGHT - 16.0 - TITLE_HEIGHT;
        let badge_size = 28.0;
        let badge_frame = NSRect::new(NSPoint::new(CARD_MARGIN, header_y), NSSize::new(badge_size, badge_size));
        add_accent_badge(
            effect,
            badge_frame,
            if drag_mode { "hand.draw.fill" } else { "switch.2" },
        );

        let close_x = CARD_WIDTH - 14.0 - CLOSE_SIZE;
        let close_y = header_y + (TITLE_HEIGHT - CLOSE_SIZE) / 2.0;
        let close = add_close_button(
            effect,
            NSRect::new(NSPoint::new(close_x, close_y), NSSize::new(CLOSE_SIZE, CLOSE_SIZE)),
        );

        let title = if drag_mode {
            if zh {
                "把 FasTab 拖进列表以授权"
            } else {
                "Drag FasTab into the list"
            }
        } else if zh {
            "在列表中开启 FasTab"
        } else {
            "Enable FasTab in the list"
        };
        let title_x = CARD_MARGIN + badge_size + 10.0;
        let arrow_size = 16.0;
        let arrow_x = close_x - arrow_size - 10.0;
        let title_w = (arrow_x - title_x - 8.0).max(120.0);
        let title_label = add_single_line_label(
            effect,
            title,
            14.0,
            NS_FONT_WEIGHT_SEMIBOLD,
            msg_send![class!(NSColor), labelColor],
            NSRect::new(NSPoint::new(title_x, header_y), NSSize::new(title_w, TITLE_HEIGHT)),
        );
        pin_center_y(title_label, close);
        pin_anchor(
            msg_send![title_label, leadingAnchor],
            msg_send![effect, leadingAnchor],
            title_x,
        );
        pin_constant(msg_send![title_label, widthAnchor], title_w);

        let arrow_y = header_y + (TITLE_HEIGHT - arrow_size) / 2.0;
        add_arrow(
            effect,
            NSRect::new(NSPoint::new(arrow_x, arrow_y), NSSize::new(arrow_size, arrow_size)),
        );

        // 3-step numbered instruction bar (SnipLite style).
        add_steps_bar(effect, zh, drag_mode, initial_dir);

        // Bottom row: glowing draggable app row (< macOS 27.3) or switch-toggle helper (>= macOS 27.3).
        let row_frame = NSRect::new(
            NSPoint::new(CARD_MARGIN, CHIP_Y),
            NSSize::new(CARD_WIDTH - CARD_MARGIN * 2.0, CHIP_HEIGHT),
        );
        if drag_mode {
            add_drag_row(effect, row_frame);
            add_animated_hand(effect, row_frame);
        } else {
            add_toggle_helper_row(effect, row_frame, zh);
        }

        let _: () = msg_send![content, layoutSubtreeIfNeeded];
    }
}

fn add_accent_badge(parent: id, frame: NSRect, symbol_name: &str) {
    unsafe {
        let badge: id = msg_send![class!(NSView), alloc];
        let badge: id = msg_send![badge, initWithFrame: frame];
        let _: () = msg_send![badge, setWantsLayer: YES];
        let layer: id = msg_send![badge, layer];
        let accent: id = msg_send![class!(NSColor), controlAccentColor];
        let accent_cg: id = msg_send![accent, CGColor];
        let _: () = msg_send![layer, setBackgroundColor: accent_cg];
        let _: () = msg_send![layer, setCornerRadius: 8.0f64];

        let symbol = configured_symbol(symbol_name, 14.0, NS_FONT_WEIGHT_SEMIBOLD);
        if !symbol.is_null() {
            let icon_view: id = msg_send![class!(NSImageView), new];
            let _: () = msg_send![icon_view, setImage: symbol];
            let _: () = msg_send![icon_view, setEditable: NO];
            let _: () = msg_send![icon_view, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
            let _: () = msg_send![icon_view, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
            let white: id = msg_send![class!(NSColor), whiteColor];
            let _: () = msg_send![icon_view, setContentTintColor: white];
            let _: () = msg_send![icon_view, setFrame: NSRect::new(NSPoint::new(4.0, 4.0), NSSize::new(20.0, 20.0))];
            adopt_subview(badge, icon_view);
        }
        adopt_subview(parent, badge);
    }
}

fn add_steps_bar(parent: id, zh: bool, drag_mode: bool, dir: GuideDirection) {
    let (s1, s2, s3) = step_labels(zh, drag_mode, dir);
    let y = CHIP_Y + CHIP_HEIGHT + 18.0;
    let total_w = CARD_WIDTH - CARD_MARGIN * 2.0;
    let col_w = total_w / 3.0;
    let entries = [(1, s1, false), (2, s2, true), (3, s3, false)];
    unsafe {
        let secondary: id = msg_send![class!(NSColor), secondaryLabelColor];
        for (idx, (num, text, is_step2)) in entries.into_iter().enumerate() {
            let x = CARD_MARGIN + col_w * idx as f64;
            add_step_dot(parent, x, y + 2.0, num);
            let label_frame = NSRect::new(NSPoint::new(x + 21.0, y), NSSize::new(col_w - 24.0, 20.0));
            let label = add_single_line_label(parent, text, 11.5, NS_FONT_WEIGHT_MEDIUM, secondary, label_frame);
            if is_step2 {
                let _: () = msg_send![label, setTag: STEP2_TAG];
            }
        }
    }
}

fn add_step_dot(parent: id, x: f64, y: f64, num: u8) {
    unsafe {
        let circle: id = msg_send![class!(NSView), alloc];
        let circle: id = msg_send![
            circle,
            initWithFrame: NSRect::new(NSPoint::new(x, y), NSSize::new(16.0, 16.0))
        ];
        let _: () = msg_send![circle, setWantsLayer: YES];
        let layer: id = msg_send![circle, layer];
        let accent: id = msg_send![class!(NSColor), controlAccentColor];
        let accent_cg: id = msg_send![accent, CGColor];
        let _: () = msg_send![layer, setBackgroundColor: accent_cg];
        let _: () = msg_send![layer, setCornerRadius: 8.0f64];

        let text = num.to_string();
        let dot: id = msg_send![class!(NSTextField), labelWithString: ns_string(&text)];
        let font: id = msg_send![class!(NSFont), systemFontOfSize: 10.0f64 weight: NS_FONT_WEIGHT_BOLD];
        if !font.is_null() {
            let _: () = msg_send![dot, setFont: font];
        }
        let white: id = msg_send![class!(NSColor), whiteColor];
        let _: () = msg_send![dot, setTextColor: white];
        // NSTextAlignmentCenter is 1 on Apple silicon and 2 on Intel; 2 on
        // arm64 is Right, which pushed the number off center.
        let center: i64 = if cfg!(target_arch = "aarch64") { 1 } else { 2 };
        let _: () = msg_send![dot, setAlignment: center];
        let _: () = msg_send![dot, setDrawsBackground: NO];
        let _: () = msg_send![dot, setBezeled: NO];
        let _: () = msg_send![dot, setEditable: NO];
        let _: () = msg_send![dot, setSelectable: NO];
        // Center the text field's own fitting height in the circle; the
        // field's line height, not the circle's, decides where the digit sits.
        let _: () = msg_send![dot, sizeToFit];
        let fitted: NSRect = msg_send![dot, frame];
        let height = fitted.size.height;
        let _: () =
            msg_send![dot, setFrame: NSRect::new(NSPoint::new(0.0, (16.0 - height) / 2.0), NSSize::new(16.0, height))];
        let _: () = msg_send![circle, addSubview: dot];
        adopt_subview(parent, circle);
    }
}

pub(crate) fn step_labels(
    zh: bool,
    drag_mode: bool,
    dir: GuideDirection,
) -> (&'static str, &'static str, &'static str) {
    if !drag_mode {
        return if zh {
            ("找到 FasTab", "打开右侧开关", "确认系统提示")
        } else {
            ("Find FasTab", "Turn on switch", "Confirm prompt")
        };
    }
    let step2 = match (zh, dir) {
        (true, GuideDirection::Up) => "向上拖进列表",
        (true, GuideDirection::Left) => "向左拖进列表",
        (true, GuideDirection::Right) => "向右拖进列表",
        (false, GuideDirection::Up) => "Drag up to list",
        (false, GuideDirection::Left) => "Drag left to list",
        (false, GuideDirection::Right) => "Drag right to list",
    };
    if zh {
        ("按住下方条目", step2, "打开开关")
    } else {
        ("Hold row below", step2, "Turn it on")
    }
}

/// Adds one line of text, vertically centered in `frame`.
fn add_single_line_label(parent: id, text: &str, size: f64, weight: f64, color: id, frame: NSRect) -> id {
    unsafe {
        let label: id = msg_send![class!(NSTextField), labelWithString: ns_string(text)];
        let font: id = msg_send![class!(NSFont), systemFontOfSize: size weight: weight];
        if !font.is_null() {
            let _: () = msg_send![label, setFont: font];
        }
        let _: () = msg_send![label, setTextColor: color];
        let _: () = msg_send![label, setDrawsBackground: NO];
        let _: () = msg_send![label, setBezeled: NO];
        let _: () = msg_send![label, setEditable: NO];
        let _: () = msg_send![label, setSelectable: NO];
        let _: () = msg_send![label, setLineBreakMode: 4i64];
        let _: () = msg_send![label, setUsesSingleLineMode: YES];
        let _: () = msg_send![label, setMaximumNumberOfLines: 1i64];
        // A text field draws from the top of its frame, so give it its own line
        // height, centered in the space the caller set aside.
        let _: () = msg_send![label, sizeToFit];
        let fitted: NSRect = msg_send![label, frame];
        let height = fitted.size.height.min(frame.size.height);
        let origin = NSPoint::new(frame.origin.x, frame.origin.y + (frame.size.height - height) / 2.0);
        let _: () = msg_send![label, setFrame: NSRect::new(origin, NSSize::new(frame.size.width, height))];
        let _: () = msg_send![parent, addSubview: label];
        label
    }
}

fn add_close_button(parent: id, frame: NSRect) -> id {
    let button_cls = Class::get("ECAccessibilityCloseButton").unwrap_or_else(|| class!(NSButton));
    unsafe {
        let button: id = msg_send![button_cls, new];
        let symbol = configured_symbol("xmark", 10.0, NS_FONT_WEIGHT_SEMIBOLD);
        if symbol.is_null() {
            let _: () = msg_send![button, setTitle: ns_string("✕")];
        } else {
            let _: () = msg_send![button, setImage: symbol];
            let _: () = msg_send![button, setTitle: ns_string("")];
            let _: () = msg_send![button, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
            let tint: id = msg_send![class!(NSColor), tertiaryLabelColor];
            let _: () = msg_send![button, setContentTintColor: tint];
        }
        let _: () = msg_send![button, setBezelStyle: 1u64];
        let _: () = msg_send![button, setBordered: NO];
        let _: () = msg_send![button, setImagePosition: 1u64];
        let _: () = msg_send![button, setFrame: frame];
        let target = action_target();
        let _: () = msg_send![button, setTarget: target];
        let _: () = msg_send![button, setAction: sel!(closeGuide:)];
        adopt_subview(parent, button);
        button
    }
}

fn add_arrow(parent: id, frame: NSRect) {
    unsafe {
        let view: id = msg_send![class!(NSImageView), new];
        let _: () = msg_send![view, setTag: ARROW_TAG];
        let _: () = msg_send![view, setFrame: frame];
        let _: () = msg_send![view, setEditable: NO];
        let _: () = msg_send![view, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
        let _: () = msg_send![view, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
        let _: () = msg_send![view, setWantsLayer: YES];
        let tint: id = msg_send![class!(NSColor), controlAccentColor];
        let _: () = msg_send![view, setContentTintColor: tint];
        adopt_subview(parent, view);
    }
}

fn add_animated_hand(parent: id, row_frame: NSRect) {
    let symbol = configured_symbol("hand.point.up.left.fill", 24.0, NS_FONT_WEIGHT_MEDIUM);
    if symbol.is_null() {
        return;
    }
    let hand_cls = Class::get("ECAccessibilityHandView").unwrap_or_else(|| class!(NSImageView));
    unsafe {
        let hand: id = msg_send![hand_cls, new];
        let _: () = msg_send![hand, setTag: HAND_TAG];
        let _: () = msg_send![hand, setImage: symbol];
        let _: () = msg_send![hand, setEditable: NO];
        let _: () = msg_send![hand, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
        let _: () = msg_send![hand, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
        let _: () = msg_send![hand, setWantsLayer: YES];
        let accent: id = msg_send![class!(NSColor), controlAccentColor];
        let _: () = msg_send![hand, setContentTintColor: accent];
        let hand_x = row_frame.origin.x + 124.0;
        let hand_y = row_frame.origin.y + 8.0;
        let _: () = msg_send![
            hand,
            setFrame: NSRect::new(NSPoint::new(hand_x, hand_y), NSSize::new(28.0, 28.0))
        ];
        adopt_subview(parent, hand);
    }
}

fn update_direction(direction: GuideDirection) {
    let Some(panel) = panel_ptr() else {
        return;
    };
    let code = direction.code();
    let direction_changed = ARROW_DIRECTION.swap(code, Ordering::SeqCst) != code;
    if !direction_changed {
        return;
    }
    let zh = prefers_zh();
    let drag_mode = DRAG_MODE.load(Ordering::SeqCst);
    let (_, step2_text, _) = step_labels(zh, drag_mode, direction);
    autoreleasepool(|| unsafe {
        let content: id = msg_send![panel, contentView];
        if content.is_null() {
            return;
        }
        let arrow: id = msg_send![content, viewWithTag: ARROW_TAG];
        if !arrow.is_null() {
            let symbol = arrow_symbol(direction);
            if !symbol.is_null() {
                let _: () = msg_send![arrow, setImage: symbol];
            }
            animate_guide_arrow(arrow, direction);
        }
        let step2: id = msg_send![content, viewWithTag: STEP2_TAG];
        if !step2.is_null() {
            let _: () = msg_send![step2, setStringValue: ns_string(step2_text)];
        }
        let hand: id = msg_send![content, viewWithTag: HAND_TAG];
        if !hand.is_null() {
            animate_guide_hand(hand, direction);
        }
    });
}

fn animate_guide_arrow(view: id, direction: GuideDirection) {
    let Some(cls) = Class::get("CABasicAnimation") else {
        return;
    };
    unsafe {
        let layer: id = msg_send![view, layer];
        if layer.is_null() {
            return;
        }
        let key = ns_string("nudge");
        let _: () = msg_send![layer, removeAnimationForKey: key];
        let (path, distance) = match direction {
            GuideDirection::Up => ("transform.translation.y", 5.0f64),
            GuideDirection::Left => ("transform.translation.x", -5.0f64),
            GuideDirection::Right => ("transform.translation.x", 5.0f64),
        };
        let anim: id = msg_send![cls, animationWithKeyPath: ns_string(path)];
        if anim.is_null() {
            return;
        }
        let from: id = msg_send![class!(NSNumber), numberWithDouble: 0.0f64];
        let to: id = msg_send![class!(NSNumber), numberWithDouble: distance];
        let _: () = msg_send![anim, setFromValue: from];
        let _: () = msg_send![anim, setToValue: to];
        let _: () = msg_send![anim, setDuration: 0.85f64];
        let _: () = msg_send![anim, setAutoreverses: YES];
        let _: () = msg_send![anim, setRepeatCount: 1.0e9_f32];
        if let Some(timing) = Class::get("CAMediaTimingFunction") {
            let ease: id = msg_send![timing, functionWithName: ns_string("easeInEaseOut")];
            if !ease.is_null() {
                let _: () = msg_send![anim, setTimingFunction: ease];
            }
        }
        let _: () = msg_send![layer, addAnimation: anim forKey: key];
    }
}

/// SnipLite-style animated hand: presses onto the row and glides 34pt toward
/// the System Settings list, fading out and repeating.
fn animate_guide_hand(view: id, direction: GuideDirection) {
    let (Some(kf_cls), Some(group_cls)) = (Class::get("CAKeyframeAnimation"), Class::get("CAAnimationGroup")) else {
        return;
    };
    unsafe {
        let layer: id = msg_send![view, layer];
        if layer.is_null() {
            return;
        }
        let key = ns_string("drag");
        let _: () = msg_send![layer, removeAnimationForKey: key];

        let (move_path, dist) = match direction {
            GuideDirection::Up => ("transform.translation.y", 34.0f64),
            GuideDirection::Left => ("transform.translation.x", -34.0f64),
            GuideDirection::Right => ("transform.translation.x", 34.0f64),
        };
        let move_anim: id = msg_send![kf_cls, animationWithKeyPath: ns_string(move_path)];
        let fade_anim: id = msg_send![kf_cls, animationWithKeyPath: ns_string("opacity")];
        let press_anim: id = msg_send![kf_cls, animationWithKeyPath: ns_string("transform.scale")];
        if move_anim.is_null() || fade_anim.is_null() || press_anim.is_null() {
            return;
        }

        let move_vals = ns_number_array(&[0.0, 0.0, dist, dist]);
        let move_times = ns_number_array(&[0.0, 0.25, 0.8, 1.0]);
        let _: () = msg_send![move_anim, setValues: move_vals];
        let _: () = msg_send![move_anim, setKeyTimes: move_times];

        let fade_vals = ns_number_array(&[0.0, 1.0, 1.0, 0.0]);
        let fade_times = ns_number_array(&[0.0, 0.15, 0.7, 0.95]);
        let _: () = msg_send![fade_anim, setValues: fade_vals];
        let _: () = msg_send![fade_anim, setKeyTimes: fade_times];

        let press_vals = ns_number_array(&[1.15, 0.9, 0.9, 0.9]);
        let press_times = ns_number_array(&[0.0, 0.25, 0.8, 1.0]);
        let _: () = msg_send![press_anim, setValues: press_vals];
        let _: () = msg_send![press_anim, setKeyTimes: press_times];

        let group: id = msg_send![group_cls, animation];
        let anims: id = msg_send![class!(NSMutableArray), arrayWithCapacity: 3usize];
        let _: () = msg_send![anims, addObject: move_anim];
        let _: () = msg_send![anims, addObject: fade_anim];
        let _: () = msg_send![anims, addObject: press_anim];
        let _: () = msg_send![group, setAnimations: anims];
        let _: () = msg_send![group, setDuration: 1.8f64];
        let _: () = msg_send![group, setRepeatCount: 1.0e9_f32];
        if let Some(timing) = Class::get("CAMediaTimingFunction") {
            let ease: id = msg_send![timing, functionWithName: ns_string("easeInEaseOut")];
            if !ease.is_null() {
                let _: () = msg_send![group, setTimingFunction: ease];
            }
        }
        let _: () = msg_send![layer, addAnimation: group forKey: key];
    }
}

fn ns_number_array(values: &[f64]) -> id {
    unsafe {
        let arr: id = msg_send![class!(NSMutableArray), arrayWithCapacity: values.len()];
        for &v in values {
            let num: id = msg_send![class!(NSNumber), numberWithDouble: v];
            let _: () = msg_send![arr, addObject: num];
        }
        arr
    }
}

fn arrow_symbol(direction: GuideDirection) -> id {
    let name = match direction {
        GuideDirection::Up => "arrow.up",
        GuideDirection::Left => "arrow.left",
        GuideDirection::Right => "arrow.right",
    };
    configured_symbol(name, 13.0, NS_FONT_WEIGHT_BOLD)
}

fn configured_symbol(name: &str, point_size: f64, weight: f64) -> id {
    unsafe {
        let image: id = msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: ns_string(name)
            accessibilityDescription: nil
        ];
        if image.is_null() {
            return nil;
        }
        let Some(config_cls) = Class::get("NSImageSymbolConfiguration") else {
            return image;
        };
        let config: id = msg_send![
            config_cls,
            configurationWithPointSize: point_size
            weight: weight
        ];
        if config.is_null() {
            return image;
        }
        let styled: id = msg_send![image, imageWithSymbolConfiguration: config];
        if styled.is_null() { image } else { styled }
    }
}

fn add_drag_row(parent: id, frame: NSRect) {
    let Some(cls) = Class::get("ECAccessibilityDragView") else {
        return;
    };
    let Some(bundle) = get_bundle_path() else {
        return;
    };
    let name = app_display_name();
    unsafe {
        let view: id = msg_send![cls, alloc];
        let view: id = msg_send![view, initWithFrame: frame];
        let path = owned_ns_string(&bundle.to_string_lossy());
        (*view).set_ivar("bundlePath", path);
        let _: () = msg_send![view, setWantsLayer: YES];
        let _: () = msg_send![view, setOpaque: NO];
        let layer: id = msg_send![view, layer];
        let _: () = msg_send![layer, setCornerRadius: DRAG_CHIP_RADIUS];
        let _: () = msg_send![layer, setMasksToBounds: NO];
        style_drag_row_layer(layer, false);
        add_glow_animation(layer);

        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let shared_icon: id = msg_send![workspace, iconForFile: path];
        // `iconForFile` hands back a cached image. Resizing that cache makes
        // every later icon in this process draw at the chip size.
        let owned_icon: id = msg_send![shared_icon, copy];
        let icon = if owned_icon.is_null() { shared_icon } else { owned_icon };
        if !owned_icon.is_null() {
            let _: () = msg_send![icon, setSize: NSSize::new(CHIP_ICON, CHIP_ICON)];
        }
        let image_view: id = msg_send![class!(NSImageView), new];
        let _: () = msg_send![image_view, setImage: icon];
        let _: () = msg_send![image_view, setEditable: NO];
        let _: () = msg_send![image_view, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
        let _: () = msg_send![image_view, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
        if !owned_icon.is_null() {
            let _: () = msg_send![owned_icon, release];
        }
        adopt_subview(view, image_view);

        let label: id = msg_send![class!(NSTextField), labelWithString: ns_string(&name)];
        let font: id = msg_send![class!(NSFont), systemFontOfSize: 13.0f64 weight: NS_FONT_WEIGHT_MEDIUM];
        if !font.is_null() {
            let _: () = msg_send![label, setFont: font];
        }
        let color: id = msg_send![class!(NSColor), labelColor];
        let _: () = msg_send![label, setTextColor: color];
        let _: () = msg_send![label, setDrawsBackground: NO];
        let _: () = msg_send![label, setBezeled: NO];
        let _: () = msg_send![label, setEditable: NO];
        let _: () = msg_send![label, setSelectable: NO];
        let _: () = msg_send![label, setLineBreakMode: 4i64];
        let _: () = msg_send![label, setUsesSingleLineMode: YES];
        let _: () = msg_send![label, setMaximumNumberOfLines: 1i64];
        // labelWithString: is already autoreleased. adopt_subview would release
        // it again, and the card's pool then frees the label while it is still
        // in the window.
        let _: () = msg_send![view, addSubview: label];

        // Right-side grip icon (SnipLite `line.3.horizontal`).
        let grip_symbol = configured_symbol("line.3.horizontal", 12.0, NS_FONT_WEIGHT_MEDIUM);
        let grip_view: id = msg_send![class!(NSImageView), new];
        if !grip_symbol.is_null() {
            let _: () = msg_send![grip_view, setImage: grip_symbol];
        }
        let _: () = msg_send![grip_view, setEditable: NO];
        let _: () = msg_send![grip_view, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
        let _: () = msg_send![grip_view, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
        let grip_tint: id = msg_send![class!(NSColor), tertiaryLabelColor];
        let _: () = msg_send![grip_view, setContentTintColor: grip_tint];
        adopt_subview(view, grip_view);

        pin_center_y(image_view, view);
        pin_center_y(label, view);
        pin_center_y(grip_view, view);
        pin_anchor(
            msg_send![image_view, leadingAnchor],
            msg_send![view, leadingAnchor],
            12.0,
        );
        pin_constant(msg_send![image_view, widthAnchor], CHIP_ICON);
        pin_constant(msg_send![image_view, heightAnchor], CHIP_ICON);
        pin_anchor(
            msg_send![label, leadingAnchor],
            msg_send![image_view, trailingAnchor],
            10.0,
        );
        pin_anchor(
            msg_send![grip_view, trailingAnchor],
            msg_send![view, trailingAnchor],
            -12.0,
        );
        pin_constant(msg_send![grip_view, widthAnchor], 16.0);
        pin_constant(msg_send![grip_view, heightAnchor], 16.0);
        pin_anchor(
            msg_send![label, trailingAnchor],
            msg_send![grip_view, leadingAnchor],
            -8.0,
        );

        adopt_subview(parent, view);
    }
}

/// Pulsing accent glow around the drag row, matching SnipLite's `AppDragRow`.
fn add_glow_animation(layer: id) {
    let Some(cls) = Class::get("CABasicAnimation") else {
        return;
    };
    unsafe {
        let accent: id = msg_send![class!(NSColor), controlAccentColor];
        let accent_cg: id = msg_send![accent, CGColor];
        let _: () = msg_send![layer, setShadowColor: accent_cg];
        let _: () = msg_send![layer, setShadowOffset: NSSize::new(0.0, 0.0)];
        let _: () = msg_send![layer, setShadowRadius: 8.0f64];
        let _: () = msg_send![layer, setShadowOpacity: 0.45f32];
        let anim: id = msg_send![cls, animationWithKeyPath: ns_string("shadowOpacity")];
        if anim.is_null() {
            return;
        }
        let from: id = msg_send![class!(NSNumber), numberWithDouble: 0.15f64];
        let to: id = msg_send![class!(NSNumber), numberWithDouble: 0.85f64];
        let _: () = msg_send![anim, setFromValue: from];
        let _: () = msg_send![anim, setToValue: to];
        let _: () = msg_send![anim, setDuration: 0.9f64];
        let _: () = msg_send![anim, setAutoreverses: YES];
        let _: () = msg_send![anim, setRepeatCount: 1.0e9_f32];
        let _: () = msg_send![layer, addAnimation: anim forKey: ns_string("glow")];
    }
}

/// macOS 27.3+ helper row: shows the FasTab identity and a "Prompt Again"
/// button instead of a drag row that System Settings no longer accepts.
fn add_toggle_helper_row(parent: id, frame: NSRect, zh: bool) {
    let name = app_display_name();
    unsafe {
        let row: id = msg_send![class!(NSView), alloc];
        let row: id = msg_send![row, initWithFrame: frame];
        let _: () = msg_send![row, setWantsLayer: YES];
        let layer: id = msg_send![row, layer];
        let _: () = msg_send![layer, setCornerRadius: DRAG_CHIP_RADIUS];
        style_drag_row_layer(layer, false);

        if let Some(bundle) = get_bundle_path() {
            let path = ns_string(&bundle.to_string_lossy());
            let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
            let shared_icon: id = msg_send![workspace, iconForFile: path];
            let owned_icon: id = msg_send![shared_icon, copy];
            let icon = if owned_icon.is_null() { shared_icon } else { owned_icon };
            if !owned_icon.is_null() {
                let _: () = msg_send![icon, setSize: NSSize::new(CHIP_ICON, CHIP_ICON)];
            }
            let image_view: id = msg_send![class!(NSImageView), new];
            let _: () = msg_send![image_view, setImage: icon];
            let _: () = msg_send![image_view, setEditable: NO];
            let _: () = msg_send![image_view, setImageAlignment: NS_IMAGE_ALIGN_CENTER];
            let _: () = msg_send![image_view, setImageScaling: NS_IMAGE_SCALE_PROPORTIONALLY];
            if !owned_icon.is_null() {
                let _: () = msg_send![owned_icon, release];
            }
            let _: () = msg_send![
                image_view,
                setFrame: NSRect::new(
                    NSPoint::new(12.0, (CHIP_HEIGHT - CHIP_ICON) / 2.0),
                    NSSize::new(CHIP_ICON, CHIP_ICON),
                )
            ];
            adopt_subview(row, image_view);
        }

        let label_color: id = msg_send![class!(NSColor), labelColor];
        let _ = add_single_line_label(
            row,
            &name,
            13.0,
            NS_FONT_WEIGHT_MEDIUM,
            label_color,
            NSRect::new(NSPoint::new(48.0, 15.0), NSSize::new(180.0, 20.0)),
        );

        let button_cls = Class::get("ECAccessibilityCloseButton").unwrap_or_else(|| class!(NSButton));
        let btn: id = msg_send![button_cls, new];
        let title = if zh { "重新提示" } else { "Prompt Again" };
        let _: () = msg_send![btn, setTitle: ns_string(title)];
        let _: () = msg_send![btn, setBezelStyle: 1u64];
        let _: () = msg_send![
            btn,
            setFrame: NSRect::new(NSPoint::new(frame.size.width - 122.0, 11.0), NSSize::new(110.0, 28.0))
        ];
        let target = action_target();
        let _: () = msg_send![btn, setTarget: target];
        let _: () = msg_send![btn, setAction: sel!(repromptAccessibility:)];
        adopt_subview(row, btn);

        adopt_subview(parent, row);
    }
}

fn register_classes() {
    REGISTER_CLASSES.call_once(|| {
        if let Some(mut decl) = ClassDecl::new("ECAccessibilityGuidePanel", class!(NSPanel)) {
            unsafe {
                decl.add_method(
                    sel!(canBecomeKeyWindow),
                    can_become_key as extern "C" fn(&Object, Sel) -> BOOL,
                );
                decl.add_method(
                    sel!(canBecomeMainWindow),
                    can_become_main as extern "C" fn(&Object, Sel) -> BOOL,
                );
            }
            decl.register();
        }
        if let Some(mut decl) = ClassDecl::new("ECAccessibilityCardView", class!(NSVisualEffectView)) {
            unsafe {
                decl.add_method(
                    sel!(acceptsFirstMouse:),
                    accepts_first_mouse as extern "C" fn(&Object, Sel, id) -> BOOL,
                );
            }
            decl.register();
        }
        if let Some(mut decl) = ClassDecl::new("ECAccessibilityCloseButton", class!(NSButton)) {
            unsafe {
                decl.add_method(
                    sel!(acceptsFirstMouse:),
                    accepts_first_mouse as extern "C" fn(&Object, Sel, id) -> BOOL,
                );
            }
            decl.register();
        }
        if let Some(mut decl) = ClassDecl::new("ECAccessibilityHandView", class!(NSImageView)) {
            unsafe {
                decl.add_method(
                    sel!(hitTest:),
                    pass_through_hit_test as extern "C" fn(&Object, Sel, NSPoint) -> id,
                );
            }
            decl.register();
        }
        if let Some(mut decl) = ClassDecl::new("ECAccessibilityDragView", class!(NSView)) {
            decl.add_ivar::<id>("bundlePath");
            decl.add_ivar::<BOOL>("didStartDrag");
            unsafe {
                decl.add_method(sel!(mouseDown:), mouse_down as extern "C" fn(&mut Object, Sel, id));
                decl.add_method(
                    sel!(mouseDragged:),
                    mouse_dragged as extern "C" fn(&mut Object, Sel, id),
                );
                decl.add_method(
                    sel!(acceptsFirstMouse:),
                    accepts_first_mouse as extern "C" fn(&Object, Sel, id) -> BOOL,
                );
                decl.add_method(sel!(hitTest:), hit_test as extern "C" fn(&Object, Sel, NSPoint) -> id);
                decl.add_method(
                    sel!(resetCursorRects),
                    reset_cursor_rects as extern "C" fn(&Object, Sel),
                );
                decl.add_method(
                    sel!(draggingSession:sourceOperationMaskForDraggingContext:),
                    source_operation_mask as extern "C" fn(&Object, Sel, id, isize) -> usize,
                );
                decl.add_method(
                    sel!(draggingSession:endedAtPoint:operation:),
                    drag_ended as extern "C" fn(&Object, Sel, id, NSPoint, usize),
                );
                decl.add_method(sel!(dealloc), drag_dealloc as extern "C" fn(&mut Object, Sel));
            }
            decl.register();
        }
    });
}

extern "C" fn can_become_key(_this: &Object, _sel: Sel) -> BOOL {
    YES
}

extern "C" fn can_become_main(_this: &Object, _sel: Sel) -> BOOL {
    NO
}

fn view_id(this: &Object) -> id {
    this as *const Object as id
}

extern "C" fn mouse_down(this: &mut Object, _sel: Sel, _event: id) {
    unsafe {
        this.set_ivar("didStartDrag", NO);
    }
}

extern "C" fn mouse_dragged(this: &mut Object, _sel: Sel, event: id) {
    unsafe {
        let path: id = *this.get_ivar("bundlePath");
        if path.is_null() {
            return;
        }
        let started: BOOL = *this.get_ivar("didStartDrag");
        if started == YES {
            return;
        }
        this.set_ivar("didStartDrag", YES);
        let this_id = this as *mut Object as id;
        DRAGGING.store(true, Ordering::SeqCst);
        set_hand_hidden(true);
        if !begin_url_drag(this_id, path, event) {
            let bounds: NSRect = msg_send![this_id, bounds];
            let _: BOOL = msg_send![this_id, dragFile: path fromRect: bounds slideBack: YES event: event];
            finish_drag();
        }
    }
}

fn set_hand_hidden(hidden: bool) {
    if let Some(panel) = panel_ptr() {
        unsafe {
            let content: id = msg_send![panel, contentView];
            if !content.is_null() {
                let hand: id = msg_send![content, viewWithTag: HAND_TAG];
                if !hand.is_null() {
                    let _: () = msg_send![hand, setHidden: if hidden { YES } else { NO }];
                }
            }
        }
    }
}

fn begin_url_drag(view: id, path: id, event: id) -> bool {
    let Some(_) = Class::get("NSDraggingItem") else {
        return false;
    };
    autoreleasepool(|| unsafe {
        let url: id = msg_send![class!(NSURL), fileURLWithPath: path];
        if url.is_null() {
            return false;
        }
        let item: id = msg_send![class!(NSDraggingItem), alloc];
        let item: id = msg_send![item, initWithPasteboardWriter: url];
        if item.is_null() {
            return false;
        }
        let bounds: NSRect = msg_send![view, bounds];
        let preview = drag_preview_image(view);
        if preview.is_null() {
            let _: () = msg_send![item, release];
            return false;
        }
        let _: () = msg_send![item, setDraggingFrame: bounds contents: preview];
        let _: () = msg_send![preview, release];
        let items: id = msg_send![class!(NSArray), arrayWithObject: item];
        let _: () = msg_send![item, release];
        let session: id = msg_send![view, beginDraggingSessionWithItems: items event: event source: view];
        !session.is_null()
    })
}

fn style_drag_row_layer(layer: id, for_preview: bool) {
    if layer.is_null() {
        return;
    }
    unsafe {
        let dark = is_dark_appearance();
        let fill: id = if for_preview {
            if dark {
                msg_send![class!(NSColor), colorWithWhite: 0.22f64 alpha: 0.94f64]
            } else {
                msg_send![class!(NSColor), colorWithWhite: 1.0f64 alpha: 0.94f64]
            }
        } else if dark {
            msg_send![class!(NSColor), colorWithWhite: 1.0f64 alpha: 0.08f64]
        } else {
            msg_send![class!(NSColor), colorWithWhite: 1.0f64 alpha: 0.92f64]
        };
        let cg: id = msg_send![fill, CGColor];
        let _: () = msg_send![layer, setBackgroundColor: cg];
        let accent: id = msg_send![class!(NSColor), controlAccentColor];
        let stroke: id = msg_send![accent, colorWithAlphaComponent: if for_preview { 0.9f64 } else { 0.75f64 }];
        let stroke_cg: id = msg_send![stroke, CGColor];
        let _: () = msg_send![layer, setBorderColor: stroke_cg];
        let _: () = msg_send![layer, setBorderWidth: 1.5f64];
    }
}

fn backing_scale_for_view(view: id) -> f64 {
    unsafe {
        let window: id = msg_send![view, window];
        if !window.is_null() {
            let screen: id = msg_send![window, screen];
            if !screen.is_null() {
                let scale: f64 = msg_send![screen, backingScaleFactor];
                if scale > 0.0 {
                    return scale;
                }
            }
        }
        let screens: id = msg_send![class!(NSScreen), screens];
        if !screens.is_null() {
            let count: usize = msg_send![screens, count];
            if count > 0 {
                let screen: id = msg_send![screens, objectAtIndex: 0usize];
                let scale: f64 = msg_send![screen, backingScaleFactor];
                if scale > 0.0 {
                    return scale;
                }
            }
        }
    }
    2.0
}

/// Snapshot the live icon+name row via the layer tree (rounded fill included).
fn drag_preview_image(view: id) -> id {
    unsafe {
        let bounds: NSRect = msg_send![view, bounds];
        if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
            return nil;
        }
        let layer: id = msg_send![view, layer];
        if layer.is_null() {
            return nil;
        }
        style_drag_row_layer(layer, true);
        let _: () = msg_send![view, layoutSubtreeIfNeeded];
        let _: () = msg_send![class!(CATransaction), flush];
        let image = render_layer_preview(layer, view, bounds.size);
        style_drag_row_layer(layer, false);
        image
    }
}

fn render_layer_preview(layer: id, view: id, size: NSSize) -> id {
    let scale = backing_scale_for_view(view).max(1.0);
    let px_w = (size.width * scale).round().max(1.0) as i64;
    let px_h = (size.height * scale).round().max(1.0) as i64;
    unsafe {
        let rep: id = msg_send![class!(NSBitmapImageRep), alloc];
        let color_space = ns_string("NSCalibratedRGBColorSpace");
        let rep: id = msg_send![
            rep,
            initWithBitmapDataPlanes: nil
            pixelsWide: px_w
            pixelsHigh: px_h
            bitsPerSample: 8i64
            samplesPerPixel: 4i64
            hasAlpha: YES
            isPlanar: NO
            colorSpaceName: color_space
            bytesPerRow: 0i64
            bitsPerPixel: 0i64
        ];
        if rep.is_null() {
            return nil;
        }
        let nsctx: id = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
        if nsctx.is_null() {
            let _: () = msg_send![rep, release];
            return nil;
        }
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: nsctx];
        let cg_ptr: core_graphics::sys::CGContextRef = msg_send![nsctx, CGContext];
        if cg_ptr.is_null() {
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            let _: () = msg_send![rep, release];
            return nil;
        }
        let cg = CGContext::from_existing_context_ptr(cg_ptr);
        cg.clear_rect(CGRect::new(
            &CGPoint::new(0.0, 0.0),
            &CGSize::new(px_w as f64, px_h as f64),
        ));
        // Bitmap and macOS CALayer are both bottom-left. Map pixels to points; do not Y-flip.
        cg.scale(scale, scale);
        let _: () = msg_send![layer, renderInContext: cg_ptr];
        drop(cg);
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let _: () = msg_send![rep, setSize: size];
        let image: id = msg_send![class!(NSImage), alloc];
        let image: id = msg_send![image, initWithSize: size];
        if image.is_null() {
            let _: () = msg_send![rep, release];
            return nil;
        }
        let _: () = msg_send![image, addRepresentation: rep];
        let _: () = msg_send![rep, release];
        image
    }
}

fn tcc_bundle_id_is_safe(bundle_id: &str) -> bool {
    !bundle_id.is_empty()
        && bundle_id.len() <= 128
        && bundle_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
}

fn tccutil_reset_args(bundle_id: &str) -> Option<[&str; 3]> {
    tcc_bundle_id_is_safe(bundle_id).then_some(["reset", "Accessibility", bundle_id])
}

fn clear_stale_accessibility_row() {
    let Some(bundle_id) = get_bundle_identifier() else {
        return;
    };
    let Some(args) = tccutil_reset_args(&bundle_id) else {
        return;
    };
    match Command::new("/usr/bin/tccutil")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => debug!("cleared stale Accessibility TCC row"),
        Ok(status) => debug!(?status, "tccutil reset Accessibility returned non-zero"),
        Err(err) => debug!(%err, "tccutil reset Accessibility failed"),
    }
}

fn terminate_system_settings() {
    autoreleasepool(|| unsafe {
        for bundle_id in ["com.apple.systempreferences", "com.apple.Settings"] {
            let apps: id = msg_send![
                class!(NSRunningApplication),
                runningApplicationsWithBundleIdentifier: ns_string(bundle_id)
            ];
            if apps.is_null() {
                continue;
            }
            let count: usize = msg_send![apps, count];
            for idx in 0..count {
                let app: id = msg_send![apps, objectAtIndex: idx];
                if !app.is_null() {
                    let _: BOOL = msg_send![app, terminate];
                }
            }
        }
    });
}

fn system_settings_is_running() -> bool {
    autoreleasepool(|| unsafe {
        for bundle_id in ["com.apple.systempreferences", "com.apple.Settings"] {
            let apps: id = msg_send![
                class!(NSRunningApplication),
                runningApplicationsWithBundleIdentifier: ns_string(bundle_id)
            ];
            if apps.is_null() {
                continue;
            }
            let count: usize = msg_send![apps, count];
            for idx in 0..count {
                let app: id = msg_send![apps, objectAtIndex: idx];
                if !app.is_null() {
                    let terminated: BOOL = msg_send![app, isTerminated];
                    if terminated == NO {
                        return true;
                    }
                }
            }
        }
        false
    })
}

fn activate_current_app() {
    autoreleasepool(|| unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, activateIgnoringOtherApps: YES];
        }
    });
}

fn complete_grant() {
    dismiss_guide(true);
    activate_current_app();
}

extern "C" fn source_operation_mask(_this: &Object, _sel: Sel, _session: id, _context: isize) -> usize {
    NS_DRAG_OPERATION_COPY | NS_DRAG_OPERATION_LINK | NS_DRAG_OPERATION_GENERIC
}

extern "C" fn drag_ended(_this: &Object, _sel: Sel, _session: id, _point: NSPoint, _op: usize) {
    finish_drag();
}

fn finish_drag() {
    DRAGGING.store(false, Ordering::SeqCst);
    set_hand_hidden(false);
    if GUIDE.is_active() && accessibility_is_enabled() {
        complete_grant();
    }
}

extern "C" fn accepts_first_mouse(_this: &Object, _sel: Sel, _event: id) -> BOOL {
    YES
}

extern "C" fn pass_through_hit_test(_this: &Object, _sel: Sel, _point: NSPoint) -> id {
    nil
}

extern "C" fn hit_test(this: &Object, _sel: Sel, point: NSPoint) -> id {
    unsafe {
        let this_id = view_id(this);
        let superview: id = msg_send![this_id, superview];
        let local: NSPoint = msg_send![this_id, convertPoint: point fromView: superview];
        let bounds: NSRect = msg_send![this_id, bounds];
        let inside: BOOL = msg_send![this_id, mouse: local inRect: bounds];
        if inside == YES { this_id } else { nil }
    }
}

extern "C" fn drag_dealloc(this: &mut Object, _sel: Sel) {
    unsafe {
        let path: id = *this.get_ivar("bundlePath");
        if !path.is_null() {
            this.set_ivar("bundlePath", nil);
            let _: () = msg_send![path, release];
        }
        let _: () = msg_send![super(this, class!(NSView)), dealloc];
    }
}

extern "C" fn reset_cursor_rects(this: &Object, _sel: Sel) {
    unsafe {
        let this_id = view_id(this);
        let bounds: NSRect = msg_send![this_id, bounds];
        let cursor: id = if DRAGGING.load(Ordering::SeqCst) {
            msg_send![class!(NSCursor), closedHandCursor]
        } else {
            msg_send![class!(NSCursor), openHandCursor]
        };
        let _: () = msg_send![this_id, addCursorRect: bounds cursor: cursor];
    }
}

fn action_target() -> id {
    static TARGET: OnceLock<usize> = OnceLock::new();
    let ptr = *TARGET.get_or_init(|| {
        let Some(mut decl) = ClassDecl::new("ECAccessibilityGuideTarget", class!(NSObject)) else {
            return 0;
        };
        unsafe {
            decl.add_method(sel!(closeGuide:), close_guide as extern "C" fn(&Object, Sel, id));
            decl.add_method(
                sel!(repromptAccessibility:),
                reprompt_accessibility as extern "C" fn(&Object, Sel, id),
            );
        }
        let cls = decl.register();
        let obj: id = unsafe { msg_send![cls, new] };
        obj as usize
    });
    ptr as id
}

extern "C" fn close_guide(_this: &Object, _sel: Sel, _sender: id) {
    dismiss_guide(false);
}

extern "C" fn reprompt_accessibility(_this: &Object, _sel: Sel, _sender: id) {
    if accessibility_is_enabled() {
        complete_grant();
        return;
    }
    let _ = prompt_for_accessibility();
    open_accessibility();
}

fn schedule_tick(epoch: u64) {
    dispatch::Queue::main().exec_after(Duration::from_millis(40), move || {
        if !GUIDE.is_current(epoch) {
            return;
        }
        if DRAGGING.load(Ordering::SeqCst) {
            schedule_tick(epoch);
            return;
        }
        if accessibility_is_enabled() {
            complete_grant();
            return;
        }
        // System Settings open on another Space: hide temporarily instead of
        // dismissing, and glide back in once the user returns to that Space.
        if settings_window_away() == Some(true) {
            SETTINGS_MISSING.store(0, Ordering::SeqCst);
            hide_panel_temporarily();
            schedule_tick(epoch);
            return;
        }
        match settings_window_cocoa() {
            Some(settings) => {
                SETTINGS_MISSING.store(0, Ordering::SeqCst);
                let screen = visible_screen_containing(settings.0 + settings.2 / 2.0, settings.1 + settings.3 / 2.0);
                let (docked, direction) = docked_card_frame_and_dir(settings, screen);
                update_direction(direction);
                if PANEL_HIDDEN.load(Ordering::SeqCst) {
                    show_panel_again(docked, direction);
                } else {
                    let moved = {
                        let mut slot = LAST_TARGET.lock().unwrap_or_else(|err| err.into_inner());
                        let changed = slot.is_none_or(|prev| !frames_close(prev, docked));
                        if changed {
                            *slot = Some(docked);
                        }
                        changed
                    };
                    if moved && let Some(panel) = panel_ptr() {
                        let target = rect_from_tuple(docked);
                        unsafe {
                            let _: () = msg_send![panel, setFrame: target display: YES];
                        }
                    }
                }
            },
            None => {
                if !system_settings_is_running() {
                    dismiss_guide(false);
                    return;
                }
                let gone = SETTINGS_MISSING.fetch_add(1, Ordering::SeqCst).saturating_add(1);
                if gone >= SETTINGS_GONE_TICKS {
                    dismiss_guide(false);
                    return;
                }
                if gone >= 8 {
                    hide_panel_temporarily();
                }
            },
        }
        schedule_tick(epoch);
    });
}

fn dismiss_guide(close_settings: bool) {
    GUIDE.dismiss();
    DRAGGING.store(false, Ordering::SeqCst);
    PANEL_HIDDEN.store(false, Ordering::SeqCst);
    SETTINGS_MISSING.store(0, Ordering::SeqCst);
    ARROW_DIRECTION.store(0, Ordering::SeqCst);
    *LAST_TARGET.lock().unwrap_or_else(|err| err.into_inner()) = None;
    dismiss_panel_only();
    if close_settings {
        terminate_system_settings();
    }
}

fn dismiss_panel_only() {
    let panel = PANEL.lock().unwrap_or_else(|err| err.into_inner()).take();
    if let Some(panel) = panel {
        let panel = panel as id;
        unsafe {
            let _: () = msg_send![panel, orderOut: nil];
            let _: () = msg_send![panel, close];
            let _: () = msg_send![panel, release];
        }
    }
}

fn panel_ptr() -> Option<id> {
    (*PANEL.lock().unwrap_or_else(|err| err.into_inner())).map(|ptr| ptr as id)
}

fn on_main_thread() -> bool {
    unsafe { msg_send![class!(NSThread), isMainThread] }
}

fn prefers_zh() -> bool {
    match PREFER_ZH.load(Ordering::SeqCst) {
        0 => false,
        1 => true,
        _ => system_prefers_zh(),
    }
}

fn system_prefers_zh() -> bool {
    unsafe {
        let langs: id = msg_send![class!(NSLocale), preferredLanguages];
        if langs.is_null() {
            return false;
        }
        let count: usize = msg_send![langs, count];
        if count == 0 {
            return false;
        }
        let first: id = msg_send![langs, objectAtIndex: 0usize];
        let utf8: *const i8 = msg_send![first, UTF8String];
        if utf8.is_null() {
            return false;
        }
        CStr::from_ptr(utf8).to_string_lossy().starts_with("zh")
    }
}

fn is_dark_appearance() -> bool {
    unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return false;
        }
        let appearance: id = msg_send![app, effectiveAppearance];
        if appearance.is_null() {
            return false;
        }
        let name: id = msg_send![appearance, name];
        if name.is_null() {
            return false;
        }
        let utf8: *const i8 = msg_send![name, UTF8String];
        if utf8.is_null() {
            return false;
        }
        CStr::from_ptr(utf8).to_string_lossy().contains("Dark")
    }
}

fn app_display_name() -> String {
    unsafe {
        let bundle: id = msg_send![class!(NSBundle), mainBundle];
        for key in ["CFBundleDisplayName", "CFBundleName"] {
            let name: id = msg_send![bundle, objectForInfoDictionaryKey: ns_string(key)];
            if !name.is_null() {
                let utf8: *const i8 = msg_send![name, UTF8String];
                if !utf8.is_null() {
                    let value = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                    if !value.is_empty() {
                        return value;
                    }
                }
            }
        }
    }
    "FasTab".into()
}

/// `addSubview:` retains. Drop the extra `alloc`/`new` retain so releasing
/// the panel can actually `dealloc` the card.
///
/// Only call this with an owned (+1) object (`alloc`/`new`). An autoreleased
/// object such as `labelWithString:` must be added with `addSubview:` alone.
fn adopt_subview(parent: id, child: id) {
    if child.is_null() {
        return;
    }
    unsafe {
        let _: () = msg_send![parent, addSubview: child];
        let _: () = msg_send![child, release];
    }
}

fn ns_string(text: &str) -> id {
    unsafe {
        let string = NSString::alloc(nil).init_str(text);
        msg_send![string, autorelease]
    }
}

fn owned_ns_string(text: &str) -> id {
    unsafe { NSString::alloc(nil).init_str(text) }
}

/// Whether System Settings has a main window only on another Space (`None` if
/// no main window exists at all).
fn settings_window_away() -> Option<bool> {
    let pids: Vec<i32> = ["com.apple.systempreferences", "com.apple.Settings"]
        .iter()
        .flat_map(|id| running_application_pids(id))
        .collect();
    if pids.is_empty() {
        return None;
    }
    let info = unsafe {
        CGWindowListCopyWindowInfo(
            kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        )
    };
    if info.is_null() {
        return None;
    }
    let windows = unsafe { core_foundation::array::CFArray::<CFDictionary>::wrap_under_create_rule(info) };
    let onscreen_key = CFString::from_static_string("kCGWindowIsOnscreen");
    let mut found_main = false;
    let mut any_onscreen = false;
    for window in windows.iter() {
        let owner = unsafe { dict_i64(&window, kCGWindowOwnerPID) }.unwrap_or(0) as i32;
        if !pids.contains(&owner) {
            continue;
        }
        let layer = unsafe { dict_i64(&window, kCGWindowLayer) }.unwrap_or(-1);
        if layer != 0 {
            continue;
        }
        let Some(bounds) = (unsafe { dict_rect(&window, kCGWindowBounds) }) else {
            continue;
        };
        if bounds.size.width <= 200.0 || bounds.size.height <= 200.0 {
            continue;
        }
        found_main = true;
        if dict_bool(&window, onscreen_key.as_concrete_TypeRef()) == Some(true) {
            any_onscreen = true;
        }
    }
    if !found_main { None } else { Some(!any_onscreen) }
}

fn settings_window_cocoa() -> Option<(f64, f64, f64, f64)> {
    let pids: Vec<i32> = ["com.apple.systempreferences", "com.apple.Settings"]
        .iter()
        .flat_map(|id| running_application_pids(id))
        .collect();
    let info = unsafe {
        CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        )
    };
    if info.is_null() {
        return None;
    }
    let windows = unsafe { core_foundation::array::CFArray::<CFDictionary>::wrap_under_create_rule(info) };
    let primary_h = primary_screen_height();
    let mut best: Option<(f64, CGRect)> = None;
    for window in windows.iter() {
        let owner = unsafe { dict_i64(&window, kCGWindowOwnerPID) }.unwrap_or(0) as i32;
        let name = unsafe { dict_string(&window, kCGWindowOwnerName) }.unwrap_or_default();
        let looks_like_settings = pids.contains(&owner)
            || name.contains("Settings")
            || name.contains("Preferences")
            || name.contains("系统设置")
            || name.contains("系统偏好");
        if !looks_like_settings {
            continue;
        }
        let Some(bounds) = (unsafe { dict_rect(&window, kCGWindowBounds) }) else {
            continue;
        };
        let area = bounds.size.width * bounds.size.height;
        if area < 20_000.0 {
            continue;
        }
        if best.is_none_or(|(best_area, _)| area > best_area) {
            best = Some((area, bounds));
        }
    }
    best.map(|(_, bounds)| quartz_to_cocoa(bounds, primary_h))
}

fn rect_contains(outer: (f64, f64, f64, f64), inner: (f64, f64, f64, f64)) -> bool {
    inner.0 >= outer.0
        && inner.1 >= outer.1
        && inner.0 + inner.2 <= outer.0 + outer.2
        && inner.1 + inner.3 <= outer.1 + outer.3
}

/// SnipLite-style docking: prefer directly below the content pane of System
/// Settings (arrow pointing up), then to its right (arrow left), then over its
/// left sidebar (arrow right), and finally inset over its bottom edge.
pub(crate) fn docked_card_frame_and_dir(
    settings: (f64, f64, f64, f64),
    screen: (f64, f64, f64, f64),
) -> ((f64, f64, f64, f64), GuideDirection) {
    let sidebar = (settings.2 * 0.35).min(232.0);
    let content_center_x = settings.0 + sidebar + (settings.2 - sidebar - CARD_WIDTH) / 2.0;
    let candidates = [
        (
            (
                content_center_x,
                settings.1 - CARD_HEIGHT - CARD_GAP,
                CARD_WIDTH,
                CARD_HEIGHT,
            ),
            GuideDirection::Up,
        ),
        (
            (
                settings.0 + settings.2 + CARD_GAP,
                settings.1 + 40.0,
                CARD_WIDTH,
                CARD_HEIGHT,
            ),
            GuideDirection::Left,
        ),
        (
            (
                settings.0 + sidebar - CARD_WIDTH,
                settings.1 + 40.0,
                CARD_WIDTH,
                CARD_HEIGHT,
            ),
            GuideDirection::Right,
        ),
    ];
    let (mut frame, direction) = candidates
        .into_iter()
        .find(|(rect, _)| rect_contains(screen, *rect))
        .unwrap_or((
            (content_center_x, settings.1 + 18.0, CARD_WIDTH, CARD_HEIGHT),
            GuideDirection::Up,
        ));
    frame.0 = frame.0.clamp(
        screen.0 + 8.0,
        (screen.0 + screen.2 - frame.2 - 8.0).max(screen.0 + 8.0),
    );
    frame.1 = frame.1.clamp(
        screen.1 + 4.0,
        (screen.1 + screen.3 - frame.3 - 4.0).max(screen.1 + 4.0),
    );
    (frame, direction)
}

fn rect_from_tuple(frame: (f64, f64, f64, f64)) -> NSRect {
    NSRect::new(NSPoint::new(frame.0, frame.1), NSSize::new(frame.2, frame.3))
}

fn pin_center_y(view: id, container: id) {
    unsafe {
        let _: () = msg_send![view, setTranslatesAutoresizingMaskIntoConstraints: NO];
        let anchor: id = msg_send![view, centerYAnchor];
        let other: id = msg_send![container, centerYAnchor];
        let constraint: id = msg_send![anchor, constraintEqualToAnchor: other];
        let _: () = msg_send![constraint, setActive: YES];
    }
}

fn pin_anchor(anchor: id, other: id, constant: f64) {
    unsafe {
        let constraint: id = msg_send![anchor, constraintEqualToAnchor: other constant: constant];
        let _: () = msg_send![constraint, setActive: YES];
    }
}

fn pin_constant(anchor: id, value: f64) {
    unsafe {
        let constraint: id = msg_send![anchor, constraintEqualToConstant: value];
        let _: () = msg_send![constraint, setActive: YES];
    }
}

pub(crate) fn quartz_to_cocoa(bounds: CGRect, primary_h: f64) -> (f64, f64, f64, f64) {
    (
        bounds.origin.x,
        primary_h - bounds.origin.y - bounds.size.height,
        bounds.size.width,
        bounds.size.height,
    )
}

#[cfg(test)]
fn local_point_from_superview(point: (f64, f64), frame: (f64, f64, f64, f64)) -> (f64, f64) {
    (point.0 - frame.0, point.1 - frame.1)
}

#[cfg(test)]
fn point_in_size(point: (f64, f64), size: (f64, f64)) -> bool {
    point.0 >= 0.0 && point.0 <= size.0 && point.1 >= 0.0 && point.1 <= size.1
}

fn frames_close(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0 && (a.2 - b.2).abs() < 1.0 && (a.3 - b.3).abs() < 1.0
}

fn primary_screen_height() -> f64 {
    unsafe {
        let screens: id = msg_send![class!(NSScreen), screens];
        if screens.is_null() {
            return 900.0;
        }
        let count: usize = msg_send![screens, count];
        if count == 0 {
            return 900.0;
        }
        let screen: id = msg_send![screens, objectAtIndex: 0usize];
        let frame: NSRect = msg_send![screen, frame];
        frame.size.height
    }
}

fn visible_screen_containing(x: f64, y: f64) -> (f64, f64, f64, f64) {
    unsafe {
        let screens: id = msg_send![class!(NSScreen), screens];
        if !screens.is_null() {
            let count: usize = msg_send![screens, count];
            for index in 0..count {
                let screen: id = msg_send![screens, objectAtIndex: index];
                let frame: NSRect = msg_send![screen, frame];
                if x >= frame.origin.x
                    && x <= frame.origin.x + frame.size.width
                    && y >= frame.origin.y
                    && y <= frame.origin.y + frame.size.height
                {
                    let vis: NSRect = msg_send![screen, visibleFrame];
                    return (vis.origin.x, vis.origin.y, vis.size.width, vis.size.height);
                }
            }
            if count > 0 {
                let screen: id = msg_send![screens, objectAtIndex: 0usize];
                let vis: NSRect = msg_send![screen, visibleFrame];
                return (vis.origin.x, vis.origin.y, vis.size.width, vis.size.height);
            }
        }
    }
    (0.0, 0.0, 1440.0, 900.0)
}

fn dict_i64(dict: &CFDictionary, key: CFStringRef) -> Option<i64> {
    let val_ref = dict.find(key as CFTypeRef)?;
    let cf_type = unsafe { CFType::wrap_under_get_rule(*val_ref) };
    let num = cf_type.downcast::<CFNumber>()?;
    num.to_i64().or_else(|| num.to_i32().map(i64::from))
}

fn dict_bool(dict: &CFDictionary, key: CFStringRef) -> Option<bool> {
    let val_ref = dict.find(key as CFTypeRef)?;
    let cf_type = unsafe { CFType::wrap_under_get_rule(*val_ref) };
    if let Some(b) = cf_type.downcast::<CFBoolean>() {
        return Some(bool::from(b));
    }
    let num = cf_type.downcast::<CFNumber>()?;
    num.to_i64().map(|v| v != 0)
}

fn dict_string(dict: &CFDictionary, key: CFStringRef) -> Option<String> {
    let val_ref = dict.find(key as CFTypeRef)?;
    let cf_type = unsafe { CFType::wrap_under_get_rule(*val_ref) };
    let string = cf_type.downcast::<CFString>()?;
    Some(string.to_string())
}

fn dict_rect(dict: &CFDictionary, key: CFStringRef) -> Option<CGRect> {
    let val_ref = dict.find(key as CFTypeRef)?;
    let cf_type = unsafe { CFType::wrap_under_get_rule(*val_ref) };
    let bounds = cf_type.downcast::<CFDictionary>()?;
    CGRect::from_dict_representation(&bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_graphics::geometry::{CGPoint, CGSize};

    #[test]
    fn guide_reopening_does_not_revive_previous_delayed_callbacks() {
        let guide = GuideLifecycle::new();
        assert!(!guide.is_active());
        let first = guide.begin().unwrap();
        assert!(guide.is_current(first));
        assert_eq!(guide.begin(), None, "repeat Grant must keep one polling loop");
        assert!(guide.is_current(first));

        guide.dismiss();
        assert!(!guide.is_active());
        assert!(!guide.is_current(first));
        let second = guide.begin().unwrap();
        assert!(guide.is_active());
        assert!(guide.is_current(second));
        assert!(!guide.is_current(first), "old wait/tick must stop after reopening");

        guide.dismiss();
        guide.dismiss();
        assert!(!guide.is_current(second));
        let third = guide.begin().unwrap();
        assert!(guide.is_current(third));
        assert!(!guide.is_current(first));
        assert!(!guide.is_current(second));
    }

    #[test]
    fn docks_below_settings_when_space_permits() {
        let settings = (350.0, 260.0, 720.0, 540.0);
        let screen = (0.0, 40.0, 1440.0, 835.0);
        let (frame, dir) = docked_card_frame_and_dir(settings, screen);
        assert_eq!(dir, GuideDirection::Up);
        assert!((frame.1 - (260.0 - CARD_HEIGHT - CARD_GAP)).abs() < 0.1);
        assert_eq!(frame.2, CARD_WIDTH);
        assert_eq!(frame.3, CARD_HEIGHT);
    }

    #[test]
    fn docks_to_the_right_when_below_does_not_fit() {
        let settings = (100.0, 50.0, 700.0, 600.0);
        let screen = (0.0, 40.0, 1440.0, 835.0);
        let (frame, dir) = docked_card_frame_and_dir(settings, screen);
        assert_eq!(dir, GuideDirection::Left);
        assert!((frame.0 - (100.0 + 700.0 + CARD_GAP)).abs() < 0.1);
    }

    #[test]
    fn docks_over_left_sidebar_when_below_and_right_overflow() {
        let settings = (700.0, 50.0, 720.0, 600.0);
        let screen = (0.0, 40.0, 1440.0, 835.0);
        let (frame, dir) = docked_card_frame_and_dir(settings, screen);
        assert_eq!(dir, GuideDirection::Right);
        assert!(frame.0 < settings.0);
    }

    #[test]
    fn step_labels_adapt_to_direction_and_macos_27_3_toggle_mode() {
        let (_, up_zh, _) = step_labels(true, true, GuideDirection::Up);
        let (_, left_zh, _) = step_labels(true, true, GuideDirection::Left);
        let (_, right_en, _) = step_labels(false, true, GuideDirection::Right);
        assert!(up_zh.contains("向上"));
        assert!(left_zh.contains("向左"));
        assert!(right_en.contains("right"));

        let (s1, s2, s3) = step_labels(true, false, GuideDirection::Up);
        assert!(!s1.contains("拖") && !s2.contains("拖") && !s3.contains("拖"));
    }

    #[test]
    fn quartz_origin_flips_against_the_menu_bar_display() {
        let bounds = CGRect::new(&CGPoint::new(10.0, 20.0), &CGSize::new(100.0, 50.0));
        assert_eq!(quartz_to_cocoa(bounds, 900.0), (10.0, 830.0, 100.0, 50.0));
    }

    #[test]
    fn drag_pill_right_edge_hits_after_converting_out_of_superview() {
        let frame = (18.0, 18.0, 384.0, 50.0);
        let click = (390.0, 40.0);
        assert!(!point_in_size(click, (frame.2, frame.3)));
        let local = local_point_from_superview(click, frame);
        assert!(point_in_size(local, (frame.2, frame.3)));
    }

    #[test]
    fn grant_card_is_nonactivating_and_holds_still_during_drag() {
        assert_eq!(NS_WINDOW_STYLE_NONACTIVATING_PANEL, 1 << 7);
        let src = include_str!("accessibility_guide.rs");
        let tick = src
            .split("fn schedule_tick")
            .nth(1)
            .and_then(|rest| rest.split("fn dismiss_guide").next())
            .expect("schedule_tick");
        let drag = tick.find("DRAGGING").expect("schedule_tick must honor DRAGGING");
        let granted = tick
            .find("accessibility_is_enabled")
            .expect("schedule_tick checks grant");
        assert!(drag < granted);
        let wait = src
            .split("fn wait_for_settings")
            .nth(1)
            .and_then(|rest| rest.split("fn show_card_beside_settings").next())
            .expect("wait_for_settings");
        let drag = wait.find("DRAGGING").expect("wait_for_settings must honor DRAGGING");
        let granted = wait
            .find("accessibility_is_enabled")
            .expect("wait_for_settings checks grant");
        assert!(drag < granted);
    }

    #[test]
    fn grant_clears_stale_tcc_and_restarts_settings_before_opening() {
        let src = include_str!("accessibility_guide.rs");
        let start = src
            .split("fn start_guide")
            .nth(1)
            .and_then(|rest| rest.split("fn open_settings_when_closed").next())
            .expect("start_guide");
        let enabled = start
            .find("accessibility_is_enabled")
            .expect("start_guide bails when already granted");
        let clear = start
            .find("clear_stale_accessibility_row")
            .expect("start_guide drops stale row");
        let quit = start
            .find("terminate_system_settings")
            .expect("start_guide terminates existing Settings so deep-link switches panes");
        assert!(enabled < clear);
        assert!(clear < quit);
    }

    #[test]
    fn settings_ready_to_dock_waits_for_settle_ticks() {
        let frame = (100.0, 80.0, 700.0, 600.0);
        let moved = (120.0, 80.0, 700.0, 600.0);
        assert_eq!(settings_ready_to_dock(None, None, 0), None);
        assert_eq!(settings_ready_to_dock(Some(frame), Some(frame), 2), None);
        assert_eq!(settings_ready_to_dock(Some(frame), Some(frame), 7), Some(frame));
        assert_eq!(settings_ready_to_dock(Some(moved), Some(frame), 60), Some(moved));
        assert_eq!(settings_ready_to_dock(None, None, 120), None);
        assert_eq!(settings_ready_to_dock(None, Some(frame), 120), Some(frame));
    }

    #[test]
    fn tccutil_reset_requires_a_safe_bundle_id() {
        assert_eq!(
            tccutil_reset_args("app.fastab"),
            Some(["reset", "Accessibility", "app.fastab"])
        );
        assert_eq!(tccutil_reset_args(""), None);
        assert_eq!(tccutil_reset_args("foo;rm"), None);
        assert_eq!(tccutil_reset_args("a b"), None);
    }

    #[test]
    fn dock_icon_is_the_painted_icns() {
        let build = include_str!("../../../scripts/build-app.sh");
        assert!(build.contains("CFBundleIconFile"));
        assert!(
            !build.contains("CFBundleIconName"),
            "a layered icon name hides icon.icns on macOS 26"
        );
        assert!(!build.contains("Assets.car"));
        let dmg = include_str!("../../../scripts/make-dmg.sh");
        assert!(!dmg.contains("--volicon"));
        let logo = include_str!("../../../assets/logo.svg");
        assert!(logo.contains("#343637"));
        assert!(logo.contains("#39DB68"));
        assert!(!logo.contains("#D97757"));
    }
}
