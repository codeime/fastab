//! The process's `NSApplication`.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate};
use objc2_foundation::{MainThreadMarker, NSNotification, NSObject, NSObjectProtocol};

use crate::runtime::{App, enter, try_enter};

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
    let mtm = MainThreadMarker::new().expect("AppKit runs on the main thread");
    let app = App::on_main_queue();
    APP.with(|slot| *slot.borrow_mut() = Rc::downgrade(&app));
    START.with(|slot| *slot.borrow_mut() = Some(Box::new(on_start)));
    REOPEN.with(|slot| *slot.borrow_mut() = Some(Rc::new(on_reopen)));
    let application = NSApplication::sharedApplication(mtm);
    // The application does not retain its delegate.
    let delegate = Delegate::new(mtm);
    autoreleasepool(|_| {
        application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    });
    unsafe { application.run() };
    drop(delegate);
}

/// Runs `work` from an AppKit callback. False if the app is in use already.
pub(crate) fn with_app(work: impl FnOnce(&mut App)) -> bool {
    APP.with(|slot| slot.borrow().upgrade())
        .is_some_and(|app| try_enter(&app, work))
}

/// `terminate:` exits the process, which runs its `atexit` handlers.
pub(crate) fn terminate() {
    dispatch::Queue::main().exec_async(|| {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        unsafe { NSApplication::sharedApplication(mtm).terminate(None) };
    });
}

declare_class!(
    struct Delegate;

    // SAFETY: NSObject has no subclassing requirements, and this has no `Drop`.
    unsafe impl ClassType for Delegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "FastabAppDelegate";
    }

    impl DeclaredClass for Delegate {}

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[method(applicationDidFinishLaunching:)]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            let start = START.with(|slot| slot.borrow_mut().take());
            let app = APP.with(|slot| slot.borrow().upgrade());
            if let (Some(start), Some(app)) = (start, app) {
                enter(&app, start);
            }
        }

        #[method(applicationShouldHandleReopen:hasVisibleWindows:)]
        fn should_handle_reopen(&self, _application: &NSApplication, _has_windows: bool) -> bool {
            let reopen = REOPEN.with(|slot| slot.borrow().clone());
            if let Some(reopen) = reopen {
                reopen();
            }
            true
        }

        #[method(applicationSupportsSecureRestorableState:)]
        fn supports_secure_state(&self, _application: &NSApplication) -> bool {
            true
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc().set_ivars(());
        unsafe { msg_send_id![super(this), init] }
    }
}
