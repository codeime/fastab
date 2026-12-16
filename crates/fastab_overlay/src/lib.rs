//! The completion popup: its state, its layout and its AppKit window, and the
//! main-thread runtime the desktop app's controller runs on.

mod application;
mod draw;
mod icons;
mod list;
mod popup;
mod runtime;
mod scene;
mod state;
mod theme;
mod window;

pub use application::run_application;
pub use icons::{RowImage, identifier_is_renderable};
pub use list::{
    ClickInsert, DEFAULT_FONT_SIZE, DEFAULT_MAX_LIST_HEIGHT, DEFAULT_WIDTH, OverlayTheme, POPOUT_WIDTH, SuggestionItem,
    TabPrefix, TitleOverflow, longest_common_prefix, overlay_content_size_with_context, tab_prefix_insertion,
    unquote_shell_token,
};
pub use popup::{OverlayHandle, close_overlay_window, open_overlay_window, park_overlay_handle, position_overlay};
#[cfg(any(test, feature = "test-support"))]
pub use runtime::TestApp;
pub use runtime::{App, AsyncApp, Context, Entity, Executor, Subscription, Task, WeakEntity};
pub use state::{AiPreview, OverlayState, VisibleRowsCallback};
pub use theme::{parse_color, theme_from_json};
pub use window::{OVERLAY_WINDOW_TITLE, screens_quartz, set_overlay_window_level, system_appearance_is_dark};
