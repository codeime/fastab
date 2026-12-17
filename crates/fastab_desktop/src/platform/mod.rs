use std::sync::Arc;

#[cfg(target_os = "macos")]
use macos_utils::window_server::ApplicationSpecifier;
use serde::Serialize;

use crate::EventLoopProxy;
use crate::geometry::Rect;

cfg_if::cfg_if! {
    if #[cfg(target_os = "macos")] {
        mod macos;
        pub use self::macos::*;
    } else {
        compile_error!("Unsupported platform");
    }
}

#[derive(Debug, Serialize)]
pub struct PlatformState(Arc<PlatformStateImpl>);

impl PlatformState {
    /// Create a new PlatformState instance
    pub fn new(proxy: EventLoopProxy) -> Self {
        Self(Arc::new(PlatformStateImpl::new(proxy)))
    }

    /// Handle a [`PlatformBoundEvent`]
    pub fn handle(self: &Arc<Self>, event: PlatformBoundEvent) -> anyhow::Result<()> {
        self.clone().0.handle(event)
    }

    /// Where the focused terminal window is.
    pub fn active_window_bounds(&self) -> Option<Rect> {
        self.0.active_window_bounds()
    }

    /// Whether or not accessibility is enabled
    pub fn accessibility_is_enabled() -> bool {
        PlatformStateImpl::accessibility_is_enabled()
    }

    /// Returns the platform specific implementation.
    pub fn inner(&self) -> Arc<PlatformStateImpl> {
        Arc::clone(&self.0)
    }
}

#[derive(Debug)]
pub enum PlatformBoundEvent {
    /// Early initialization before the event loop has started
    Initialize,
    EditBufferChanged,
    AccessibilityUpdated {
        enabled: bool,
    },
    AccessibilityUpdateRequested,
    #[cfg(target_os = "macos")]
    CaretPositionUpdateRequested {
        app: ApplicationSpecifier,
        window_id: u32,
    },
    WindowDestroyed {
        // TODO: dont use on other platforms than macos
        #[cfg(target_os = "macos")]
        app: ApplicationSpecifier,
    },
    /// Keyboard focus moved between elements of one window, e.g. from a VS Code terminal pane to
    /// the editor. Only raised on macOS, and only for the Electron terminals that need it.
    #[cfg(target_os = "macos")]
    FocusedElementChanged {
        element: macos_utils::window_server::UIElement,
        app: ApplicationSpecifier,
    },
    ExternalWindowFocusChanged {
        #[cfg(target_os = "macos")]
        app: ApplicationSpecifier,
        window: Option<PlatformWindowImpl>,
    },
}
