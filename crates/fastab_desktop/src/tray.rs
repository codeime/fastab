use std::sync::OnceLock;

use fastab_util::consts::PRODUCT_NAME;
use muda::accelerator::Accelerator;
use muda::{IconMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tracing::trace;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::EventLoopProxy;
use crate::event::{Event, ShowMessageNotification, WindowEvent, WindowId};

const ACCESSIBILITY_MENU_ID: &str = "accessibility";

/// Autocomplete is fully inert without Accessibility, so the tray is the one surface that can say
/// so no matter how the app was launched — a silent launch never opens the dashboard, where the
/// permission gate lives.
fn accessibility_is_missing() -> bool {
    !macos_utils::accessibility::accessibility_is_enabled()
}

fn tray_update(proxy: &EventLoopProxy) {
    if !crate::update::trigger_check(proxy, true) {
        let _ = proxy.send_event(
            ShowMessageNotification {
                title: format!("{PRODUCT_NAME} updates are unavailable").into(),
                body: "Unable to open the updater window. Check the logs for details.".into(),
                ..Default::default()
            }
            .into(),
        );
    }
}

pub fn handle_event(menu_event: &MenuEvent, proxy: &EventLoopProxy) {
    match &*menu_event.id().0 {
        "update" => {
            tray_update(proxy);
        },
        "quit" => {
            let _ = proxy.send_event(Event::Quit);
        },
        "settings" => {
            let _ = proxy.send_event(Event::WindowEvent {
                window_id: WindowId::Settings,
                window_event: WindowEvent::NavigateRelative {
                    path: "/autocomplete".into(),
                },
            });
        },
        ACCESSIBILITY_MENU_ID => {
            let _ = proxy.send_event(Event::WindowEvent {
                window_id: WindowId::Settings,
                window_event: WindowEvent::Show,
            });
        },
        id => {
            trace!(?id, "Unhandled tray event");
        },
    }
}

pub fn build_tray() -> tray_icon::Result<TrayIcon> {
    TrayIconBuilder::new()
        .with_icon(icon())
        .with_icon_as_template(true)
        .with_menu(Box::new(get_context_menu()))
        .build()
}

fn icon() -> Icon {
    // tray-icon displays this at 18 pt; provide 36 px for Retina.
    let image = image::load_from_memory(include_bytes!("../icons/icon-monochrome@2x.png"))
        .expect("Failed to open icon path")
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).expect("Failed to open icon")
}

fn warning_icon_rgba() -> (Vec<u8>, u32, u32) {
    static RGBA: OnceLock<(Vec<u8>, u32, u32)> = OnceLock::new();
    RGBA.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../icons/yellow-circle.png"))
            .expect("Failed to open icon path")
            .into_rgba8();
        let (width, height) = image.dimensions();
        (image.into_raw(), width, height)
    })
    .clone()
}

pub fn get_context_menu() -> Menu {
    let menu = Menu::new();
    for element in elements() {
        element.append_to(&menu);
    }
    menu
}

enum MenuElement {
    /// A line that only says something.
    Info {
        icon: Option<muda::Icon>,
        text: &'static str,
    },
    Entry {
        text: &'static str,
        id: &'static str,
        accelerator: Option<Accelerator>,
    },
    Separator,
}

impl MenuElement {
    fn entry(text: &'static str, id: &'static str) -> Self {
        Self::Entry {
            text,
            id,
            accelerator: None,
        }
    }

    fn with_accelerator(mut self, accel: &str) -> Self {
        if let Self::Entry { accelerator, .. } = &mut self {
            *accelerator = accel.parse().ok();
        }
        self
    }

    fn append_to(self, menu: &Menu) {
        match self {
            Self::Info { icon, text } => menu.append(&IconMenuItem::new(text, false, icon, None)),
            Self::Entry { text, id, accelerator } => {
                menu.append(&MenuItem::with_id(MenuId::new(id), text, true, accelerator))
            },
            Self::Separator => menu.append(&PredefinedMenuItem::separator()),
        }
        .unwrap();
    }
}

fn elements() -> Vec<MenuElement> {
    let mut menu = Vec::new();
    if accessibility_is_missing() {
        let (rgba, width, height) = warning_icon_rgba();
        menu.extend([
            MenuElement::Info {
                icon: muda::Icon::from_rgba(rgba, width, height).ok(),
                text: "Accessibility permission is missing",
            },
            MenuElement::entry("Enable Accessibility…", ACCESSIBILITY_MENU_ID),
            MenuElement::Separator,
        ]);
    }
    menu.extend([
        MenuElement::entry("Settings", "settings").with_accelerator("super+Comma"),
        MenuElement::entry("Check for Updates…", "update"),
        MenuElement::Separator,
        MenuElement::entry("Quit", "quit").with_accelerator("super+KeyQ"),
    ]);
    menu
}

#[cfg(test)]
mod tests {
    #[test]
    fn tray_accessibility_entry_opens_our_settings_not_system_settings() {
        let production = include_str!("tray.rs")
            .rsplit_once("mod tests {")
            .map(|(src, _)| src)
            .expect("production source");
        assert!(
            !production.contains("prompt_for_accessibility"),
            "tray must not raise the system TCC sheet"
        );
        assert!(
            !production.contains("open_accessibility"),
            "tray must not open System Settings"
        );
        assert!(
            !production.contains("spawn_repair"),
            "tray must not start the Accessibility guide"
        );
        assert!(production.contains("ACCESSIBILITY_MENU_ID"));
        assert!(production.contains("WindowId::Settings"));
        assert!(production.contains("WindowEvent::Show"));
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
    }

    #[test]
    fn tray_pictures_decode() {
        let _ = super::icon();
        let warning = super::warning_icon_rgba();
        assert!(!warning.0.is_empty());
        assert_eq!(warning.0.len(), (warning.1 * warning.2 * 4) as usize);
    }
}
