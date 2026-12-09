//! Monochrome line icons for the settings window, drawn for it on a 24pt grid
//! in the manner of SF Symbols. GPUI renders an `svg()` as an alpha mask
//! tinted by the element's text color, so one file serves the white glyph on
//! a colored tile, the muted toolbar tab and the accent-colored active tab.
//!
//! They are served by [`SettingsAssets`], the Settings process's only asset
//! source. Every icon is a path drawing: the vendored `resvg` has no `text`
//! feature, so a `<text>` element would render nothing.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString, Styled, Svg, px, rgb, svg};

const ROOT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Appearance,
    Gear,
    Keyboard,
    Shield,
    ShieldCheck,
    Download,
    Sparkle,
    Info,
    Type,
    TextSize,
    ArrowsLeftRight,
    ArrowsUpDown,
    Ellipsis,
    Power,
    Moon,
    MenuBar,
    Globe,
    TabKey,
    Fuzzy,
    Terminal,
    Sort,
    ArrowUp,
    Space,
    Bolt,
    Pin,
    Warning,
    Clock,
    Layers,
    Refresh,
    Calendar,
    Pulse,
    Home,
    Star,
    Feedback,
    Lock,
    Document,
    Check,
    CheckSeal,
    Pointer,
    ChevronDown,
}

impl Icon {
    pub(super) const ALL: &'static [Icon] = &[
        Icon::Appearance,
        Icon::Gear,
        Icon::Keyboard,
        Icon::Shield,
        Icon::ShieldCheck,
        Icon::Download,
        Icon::Sparkle,
        Icon::Info,
        Icon::Type,
        Icon::TextSize,
        Icon::ArrowsLeftRight,
        Icon::ArrowsUpDown,
        Icon::Ellipsis,
        Icon::Power,
        Icon::Moon,
        Icon::MenuBar,
        Icon::Globe,
        Icon::TabKey,
        Icon::Fuzzy,
        Icon::Terminal,
        Icon::Sort,
        Icon::ArrowUp,
        Icon::Space,
        Icon::Bolt,
        Icon::Pin,
        Icon::Warning,
        Icon::Clock,
        Icon::Layers,
        Icon::Refresh,
        Icon::Calendar,
        Icon::Pulse,
        Icon::Home,
        Icon::Star,
        Icon::Feedback,
        Icon::Lock,
        Icon::Document,
        Icon::Check,
        Icon::CheckSeal,
        Icon::Pointer,
        Icon::ChevronDown,
    ];

    pub(super) fn path(self) -> &'static str {
        match self {
            Icon::Appearance => "settings-icons/appearance.svg",
            Icon::Gear => "settings-icons/gear.svg",
            Icon::Keyboard => "settings-icons/keyboard.svg",
            Icon::Shield => "settings-icons/shield.svg",
            Icon::ShieldCheck => "settings-icons/shield-check.svg",
            Icon::Download => "settings-icons/download.svg",
            Icon::Sparkle => "settings-icons/sparkle.svg",
            Icon::Info => "settings-icons/info.svg",
            Icon::Type => "settings-icons/type.svg",
            Icon::TextSize => "settings-icons/text-size.svg",
            Icon::ArrowsLeftRight => "settings-icons/arrows-left-right.svg",
            Icon::ArrowsUpDown => "settings-icons/arrows-up-down.svg",
            Icon::Ellipsis => "settings-icons/ellipsis.svg",
            Icon::Power => "settings-icons/power.svg",
            Icon::Moon => "settings-icons/moon.svg",
            Icon::MenuBar => "settings-icons/menu-bar.svg",
            Icon::Globe => "settings-icons/globe.svg",
            Icon::TabKey => "settings-icons/tab-key.svg",
            Icon::Fuzzy => "settings-icons/fuzzy.svg",
            Icon::Terminal => "settings-icons/terminal.svg",
            Icon::Sort => "settings-icons/sort.svg",
            Icon::ArrowUp => "settings-icons/arrow-up.svg",
            Icon::Space => "settings-icons/space.svg",
            Icon::Bolt => "settings-icons/bolt.svg",
            Icon::Pin => "settings-icons/pin.svg",
            Icon::Warning => "settings-icons/warning.svg",
            Icon::Clock => "settings-icons/clock.svg",
            Icon::Layers => "settings-icons/layers.svg",
            Icon::Refresh => "settings-icons/refresh.svg",
            Icon::Calendar => "settings-icons/calendar.svg",
            Icon::Pulse => "settings-icons/pulse.svg",
            Icon::Home => "settings-icons/home.svg",
            Icon::Star => "settings-icons/star.svg",
            Icon::Feedback => "settings-icons/feedback.svg",
            Icon::Lock => "settings-icons/lock.svg",
            Icon::Document => "settings-icons/document.svg",
            Icon::Check => "settings-icons/check.svg",
            Icon::CheckSeal => "settings-icons/check-seal.svg",
            Icon::Pointer => "settings-icons/pointer.svg",
            Icon::ChevronDown => "settings-icons/chevron-down.svg",
        }
    }

    /// The drawing inside the shared `<svg>` root.
    fn body(self) -> &'static str {
        match self {
            Icon::Appearance => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M12 3a9 9 0 0 1 0 18z" fill="black" stroke="none"/>"#
            },
            Icon::Gear => {
                r#"<circle cx="12" cy="12" r="3"/><circle cx="12" cy="12" r="6.5"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.93 4.93l2.12 2.12M16.95 16.95l2.12 2.12M4.93 19.07l2.12-2.12M16.95 7.05l2.12-2.12"/>"#
            },
            Icon::Keyboard => {
                r#"<rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8"/>"#
            },
            Icon::Shield => r#"<path d="M12 3l7 3v5c0 4.5-3 8.3-7 10-4-1.7-7-5.5-7-10V6z"/>"#,
            Icon::ShieldCheck => {
                r#"<path d="M12 3l7 3v5c0 4.5-3 8.3-7 10-4-1.7-7-5.5-7-10V6z"/><path d="M9 12l2 2 4-4"/>"#
            },
            Icon::Download => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v9M8 12l4 4 4-4"/>"#,
            Icon::Sparkle => {
                r#"<path d="M12 2C12.8 8 16 11.2 22 12C16 12.8 12.8 16 12 22C11.2 16 8 12.8 2 12C8 11.2 11.2 8 12 2Z" fill="black" stroke="none"/>"#
            },
            Icon::Info => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 7.5h.01"/>"#,
            Icon::Type => r#"<path d="M5 7V5h14v2M12 5v14M9 19h6"/>"#,
            Icon::TextSize => r#"<path d="M3 8V6h9v2M7.5 6v12M6 18h3M14 12v-1.5h7V12M17.5 10.5V18M16 18h3"/>"#,
            Icon::ArrowsLeftRight => r#"<path d="M3 12h18M7 8l-4 4 4 4M17 8l4 4-4 4"/>"#,
            Icon::ArrowsUpDown => r#"<path d="M12 3v18M8 7l4-4 4 4M8 17l4 4 4-4"/>"#,
            Icon::Ellipsis => r#"<path d="M6 12h.01M12 12h.01M18 12h.01" stroke-width="3"/>"#,
            Icon::Power => r#"<path d="M12 3v8M7.05 6.05a7 7 0 1 0 9.9 0"/>"#,
            Icon::Moon => r#"<path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z"/>"#,
            Icon::MenuBar => {
                r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M15 6.5h.01M18 6.5h.01"/>"#
            },
            Icon::Globe => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.7 3.8 5.7 3.8 9s-1.3 6.3-3.8 9c-2.5-2.7-3.8-5.7-3.8-9S9.5 5.7 12 3z"/>"#
            },
            Icon::TabKey => r#"<path d="M4 12h12M12 8l4 4-4 4M20 6v12"/>"#,
            Icon::Fuzzy => {
                r#"<path d="M4 9.5c2-2 4-2 6 0s4 2 6 0 3-1.5 4-1.5M4 15.5c2-2 4-2 6 0s4 2 6 0 3-1.5 4-1.5"/>"#
            },
            Icon::Terminal => r#"<path d="M5 8l4 4-4 4M12 16h7"/>"#,
            Icon::Sort => r#"<path d="M7 4v16M3 8l4-4 4 4M17 20V4M13 16l4 4 4-4"/>"#,
            Icon::ArrowUp => r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#,
            Icon::Space => r#"<path d="M4 10v4h16v-4"/>"#,
            Icon::Bolt => r#"<path d="M13 2L4 14h7l-1 8 9-12h-7z" fill="black" stroke="none"/>"#,
            Icon::Pin => r#"<path d="M12 16v6M8 3h8M9 3v6l-3 4v2h12v-2l-3-4V3"/>"#,
            Icon::Warning => r#"<path d="M12 3L2 20h20z"/><path d="M12 10v4M12 17h.01"/>"#,
            Icon::Clock => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
            Icon::Layers => r#"<path d="M12 3l9 5-9 5-9-5z"/><path d="M3 13l9 5 9-5"/>"#,
            Icon::Refresh => r#"<path d="M20 11a8 8 0 0 0-14.6-4.5M4 4v4h4M4 13a8 8 0 0 0 14.6 4.5M20 20v-4h-4"/>"#,
            Icon::Calendar => r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/>"#,
            Icon::Pulse => r#"<path d="M3 12h4l3-8 4 16 3-8h4"/>"#,
            Icon::Home => r#"<path d="M3 11l9-8 9 8M5 10v10h14V10M10 20v-6h4v6"/>"#,
            Icon::Star => r#"<path d="M12 3l2.8 5.7 6.2.9-4.5 4.4 1.1 6.2L12 17.3l-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z"/>"#,
            Icon::Feedback => r#"<path d="M4 5h16v11H10l-4 4v-4H4z"/><path d="M12 8v3M12 13.5h.01"/>"#,
            Icon::Lock => r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#,
            Icon::Document => r#"<path d="M6 3h8l4 4v14H6z"/><path d="M14 3v4h4M9 13h6M9 17h6"/>"#,
            Icon::Check => r#"<path d="M5 12l5 5 9-10"/>"#,
            // An alpha mask keeps no colors, so a white check on a filled disc would
            // vanish: the disc is outlined instead.
            Icon::CheckSeal => r#"<circle cx="12" cy="12" r="9.5"/><path d="M7.5 12.2l3 3 6-6.4"/>"#,
            Icon::Pointer => r#"<path d="M5 3l14 7-6 2-2 6z"/>"#,
            Icon::ChevronDown => r#"<path d="M7 10l5 5 5-5"/>"#,
        }
    }

    fn svg_source(self) -> String {
        format!("{ROOT}{}</svg>", self.body())
    }
}

/// An icon element `size` points square, drawn in `color`.
pub(super) fn icon(icon: Icon, size: f32, color: u32) -> Svg {
    svg()
        .path(SharedString::new_static(icon.path()))
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// Serves the settings icons. The rest of the app has no assets: the overlay
/// draws its icons from embedded PNGs.
pub(crate) struct SettingsAssets;

impl AssetSource for SettingsAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Owned(icon.svg_source().into_bytes())))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|p| p.starts_with(path))
            .map(SharedString::new_static)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_its_own_path_and_parses() {
        let mut paths: Vec<_> = Icon::ALL.iter().map(|icon| icon.path()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Icon::ALL.len());
        for icon in Icon::ALL {
            let source = icon.svg_source();
            assert!(source.starts_with("<svg") && source.ends_with("</svg>"), "{icon:?}");
            assert!(
                !source.contains("<text"),
                "{icon:?} would render nothing without resvg's text feature"
            );
            let loaded = SettingsAssets.load(icon.path()).expect("load").expect("known path");
            assert_eq!(loaded.as_ref(), source.as_bytes());
        }
        assert!(
            SettingsAssets
                .load("settings-icons/missing.svg")
                .expect("load")
                .is_none()
        );
    }
}
