//! The process's `NSApplication`.

#![allow(unexpected_cfgs)]

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use cocoa::base::{BOOL, YES, id, nil};
use objc::declare::ClassDecl;
use objc::rc::{StrongPtr, autoreleasepool};
use objc::runtime::{Object, Sel};
use objc::{class, msg_send, sel, sel_impl};

use crate::runtime::{App, enter, try_enter};

const NS_APPLICATION_ACTIVATION_POLICY_ACCESSORY: isize = 1;

type Start = Box<dyn FnOnce(&mut App)>;

thread_local! {
    static APP: RefCell<Weak<RefCell<App>>> = const { RefCell::new(Weak::new()) };
    static START: RefCell<Option<Start>> = const { RefCell::new(None) };
    static REOPEN: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Runs the event loop, which only ends with the process.
///
/// `on_start` runs once AppKit has finished launching; `on_reopen` when the user
/// opens the app again while it runs. The app has no Dock icon and no menu.
pub fn run_application(on_start: impl FnOnce(&mut App) + 'static, on_reopen: impl Fn() + 'static) {
    let app = App::on_main_queue();
    APP.with(|slot| *slot.borrow_mut() = Rc::downgrade(&app));
    START.with(|slot| *slot.borrow_mut() = Some(Box::new(on_start)));
    REOPEN.with(|slot| *slot.borrow_mut() = Some(Rc::new(on_reopen)));
    unsafe {
        let application: id = msg_send![class!(NSApplication), sharedApplication];
        let delegate: id = msg_send![delegate_class(), new];
        // The application does not retain its delegate.
        let delegate = StrongPtr::new(delegate);
        autoreleasepool(|| {
            let _: BOOL = msg_send![application, setActivationPolicy: NS_APPLICATION_ACTIVATION_POLICY_ACCESSORY];
            let _: () = msg_send![application, setDelegate: *delegate];
        });
        let _: () = msg_send![application, run];
        drop(delegate);
    }
}

/// Runs `work` from an AppKit callback. False if the app is in use already.
pub(crate) fn with_app(work: impl FnOnce(&mut App)) -> bool {
    APP.with(|slot| slot.borrow().upgrade())
        .is_some_and(|app| try_enter(&app, work))
}

/// `terminate:` exits the process, which runs its `atexit` handlers.
pub(crate) fn terminate() {
    dispatch::Queue::main().exec_async(|| unsafe {
        let application: id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![application, terminate: nil];
    });
}

fn delegate_class() -> &'static objc::runtime::Class {
    if let Some(mut delegate) = ClassDecl::new("FastabAppDelegate", class!(NSObject)) {
        unsafe {
            delegate.add_method(
                sel!(applicationDidFinishLaunching:),
                did_finish_launching as extern "C" fn(&Object, Sel, id),
            );
            delegate.add_method(
                sel!(applicationShouldHandleReopen:hasVisibleWindows:),
                should_handle_reopen as extern "C" fn(&Object, Sel, id, BOOL) -> BOOL,
            );
            delegate.add_method(
                sel!(applicationSupportsSecureRestorableState:),
                supports_secure_state as extern "C" fn(&Object, Sel, id) -> BOOL,
            );
        }
        return delegate.register();
    }
    class!(FastabAppDelegate)
}

extern "C" fn did_finish_launching(_delegate: &Object, _: Sel, _notification: id) {
    let start = START.with(|slot| slot.borrow_mut().take());
    let app = APP.with(|slot| slot.borrow().upgrade());
    if let (Some(start), Some(app)) = (start, app) {
        enter(&app, start);
    }
}

extern "C" fn should_handle_reopen(_delegate: &Object, _: Sel, _application: id, _has_windows: BOOL) -> BOOL {
    let reopen = REOPEN.with(|slot| slot.borrow().clone());
    if let Some(reopen) = reopen {
        reopen();
    }
    YES
}

extern "C" fn supports_secure_state(_delegate: &Object, _: Sel, _application: id) -> BOOL {
    YES
}
