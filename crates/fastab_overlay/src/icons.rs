//! Named autocomplete icons — the same PNGs the WebView served as `fig://icon?type=…`.

use std::sync::Arc;

// Overlay tiles are 15px. These used to be 512² (~1 MB decoded RGBA each).
const FOLDER: &[u8] = include_bytes!("../../fastab_desktop/icons/autocomplete/folder.png");
const FILE: &[u8] = include_bytes!("../../fastab_desktop/icons/autocomplete/file.png");
const SYMLINK: &[u8] = include_bytes!("../../fastab_desktop/icons/autocomplete/symlink.png");

/// Complete icon catalog copied into `bundle/specs` by the spec sync. Keep
/// this list explicit so every image is compiled into the native overlay and
/// cannot disappear merely because its first use happens after installation.
const BUNDLED_ICONS: &[(&str, &[u8])] = &[
    ("alert", include_bytes!("../../../bundle/specs/icons/alert.png")),
    ("android", include_bytes!("../../../bundle/specs/icons/android.png")),
    ("apple", include_bytes!("../../../bundle/specs/icons/apple.png")),
    ("asterisk", include_bytes!("../../../bundle/specs/icons/asterisk.png")),
    ("aws", include_bytes!("../../../bundle/specs/icons/aws.png")),
    ("azure", include_bytes!("../../../bundle/specs/icons/azure.png")),
    ("box", include_bytes!("../../../bundle/specs/icons/box.png")),
    ("carrot", include_bytes!("../../../bundle/specs/icons/carrot.png")),
    (
        "characters",
        include_bytes!("../../../bundle/specs/icons/characters.png"),
    ),
    ("command", include_bytes!("../../../bundle/specs/icons/command.png")),
    (
        "commandkey",
        include_bytes!("../../../bundle/specs/icons/commandkey.png"),
    ),
    ("commit", include_bytes!("../../../bundle/specs/icons/commit.png")),
    ("cpu", include_bytes!("../../../bundle/specs/icons/cpu.png")),
    ("database", include_bytes!("../../../bundle/specs/icons/database.png")),
    ("discord", include_bytes!("../../../bundle/specs/icons/discord.png")),
    ("docker", include_bytes!("../../../bundle/specs/icons/docker.png")),
    ("firebase", include_bytes!("../../../bundle/specs/icons/firebase.png")),
    ("flag", include_bytes!("../../../bundle/specs/icons/flag.png")),
    ("gcloud", include_bytes!("../../../bundle/specs/icons/gcloud.png")),
    ("gear", include_bytes!("../../../bundle/specs/icons/gear.png")),
    ("git", include_bytes!("../../../bundle/specs/icons/git.png")),
    ("github", include_bytes!("../../../bundle/specs/icons/github.png")),
    ("gitlab", include_bytes!("../../../bundle/specs/icons/gitlab.png")),
    ("gradle", include_bytes!("../../../bundle/specs/icons/gradle.png")),
    ("heroku", include_bytes!("../../../bundle/specs/icons/heroku.png")),
    ("invite", include_bytes!("../../../bundle/specs/icons/invite.png")),
    (
        "kubernetes",
        include_bytes!("../../../bundle/specs/icons/kubernetes.png"),
    ),
    ("netlify", include_bytes!("../../../bundle/specs/icons/netlify.png")),
    ("node", include_bytes!("../../../bundle/specs/icons/node.png")),
    ("npm", include_bytes!("../../../bundle/specs/icons/npm.png")),
    ("okteto", include_bytes!("../../../bundle/specs/icons/okteto.png")),
    ("option", include_bytes!("../../../bundle/specs/icons/option.png")),
    ("package", include_bytes!("../../../bundle/specs/icons/package.png")),
    ("slack", include_bytes!("../../../bundle/specs/icons/slack.png")),
    ("string", include_bytes!("../../../bundle/specs/icons/string.png")),
    ("template", include_bytes!("../../../bundle/specs/icons/template.png")),
    ("twitter", include_bytes!("../../../bundle/specs/icons/twitter.png")),
    ("vercel", include_bytes!("../../../bundle/specs/icons/vercel.png")),
    ("yarn", include_bytes!("../../../bundle/specs/icons/yarn.png")),
];

/// A decoded file icon. Decoding happens on a worker; the window only copies.
pub struct RowImage {
    /// Of the source bytes, so equal pictures share one.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// RGBA with the color already multiplied by the alpha.
    pub pixels: Vec<u8>,
}

/// What a row shows in its icon slot.
#[derive(Clone)]
pub(crate) enum Icon {
    /// A picture of the bundled catalog.
    Bundled(&'static str),
    Image(Arc<RowImage>),
    Tile {
        color: u32,
        badge: String,
    },
    /// An emoji or a few letters a spec supplied.
    Glyph(String),
    History,
    Ai,
}

impl Icon {
    pub(crate) fn for_row(kind: &str, image: Option<&Arc<RowImage>>, identifier: Option<&str>) -> Self {
        if let Some(icon) = identifier.and_then(Self::from_identifier) {
            return icon;
        }
        if let Some(image) = image {
            return Self::Image(image.clone());
        }
        match kind {
            "history" => Self::History,
            // The WebView drew these two as tiles, not as `box` pictures.
            "shortcut" => Self::Tile {
                color: 0x3498db,
                badge: "💡".into(),
            },
            "mixin" => Self::Tile {
                color: 0x628dad,
                badge: "➡️".into(),
            },
            _ => Self::Bundled(icon_for_kind(kind)),
        }
    }

    fn from_identifier(identifier: &str) -> Option<Self> {
        if let Some(name) = icon_type_from_identifier(identifier) {
            return Some(match name {
                "history" => Self::History,
                "ai" => Self::Ai,
                name => Self::Bundled(name),
            });
        }
        if let Some((color, badge)) = template_icon_parts(identifier) {
            return Some(Self::Tile { color, badge });
        }
        is_short_text_icon(identifier).then(|| Self::Glyph(identifier.to_owned()))
    }
}

/// The PNG behind a catalog name.
pub(crate) fn named_bytes(name: &str) -> Option<&'static [u8]> {
    match name {
        "folder" => Some(FOLDER),
        "file" => Some(FILE),
        "symlink" => Some(SYMLINK),
        _ => BUNDLED_ICONS
            .binary_search_by_key(&name, |(icon_name, _)| *icon_name)
            .ok()
            .map(|idx| BUNDLED_ICONS[idx].1),
    }
}

fn icon_for_kind(kind: &str) -> &'static str {
    match kind {
        "subcommand" | "cmd" => "command",
        "option" => "option",
        "folder" | "dir" => "folder",
        "file" => "file",
        "arg" => "box",
        "auto-execute" => "carrot",
        "symlink" => "symlink",
        _ => "box",
    }
}

fn canonical_icon_name(name: &str) -> Option<&'static str> {
    let canonical = match name {
        "cmd" | "subcommand" => "command",
        "dir" => "folder",
        "arg" | "mixin" => "box",
        "auto-execute" => "carrot",
        // There is no dedicated pnpm asset in the legacy catalog.
        "pnpm" => "package",
        other => other,
    };
    match canonical {
        "folder" => Some("folder"),
        "file" => Some("file"),
        "symlink" => Some("symlink"),
        "history" => Some("history"),
        "ai" | "ai-black" => Some("ai"),
        _ => BUNDLED_ICONS
            .binary_search_by_key(&canonical, |(icon_name, _)| *icon_name)
            .ok()
            .map(|idx| BUNDLED_ICONS[idx].0),
    }
}

/// Resolve any bundled Fig `fig://icon?type=…` image. Unknown types
/// intentionally return `None`, allowing the row to fall back to its
/// suggestion kind (or an emoji supplied by the spec) instead of displaying a
/// misleading icon.
fn icon_type_from_identifier(identifier: &str) -> Option<&'static str> {
    let query = identifier.strip_prefix("fig://icon?")?;
    let icon_type = query.split('&').find_map(|part| part.strip_prefix("type="))?.trim();
    canonical_icon_name(icon_type)
}

fn is_short_text_icon(identifier: &str) -> bool {
    !identifier.contains("://") && !identifier.is_empty() && identifier.chars().count() < 4
}

/// Match the renderer's accepted forms without allocating an image or doing I/O.
pub fn identifier_is_renderable(identifier: &str) -> bool {
    icon_type_from_identifier(identifier).is_some()
        || identifier.starts_with("fig://template?")
        || is_short_text_icon(identifier)
}

fn template_icon_parts(identifier: &str) -> Option<(u32, String)> {
    let query = identifier.strip_prefix("fig://template?")?;
    let mut color = 0x628dad;
    let mut badge = String::new();
    for part in query.split('&') {
        if let Some(value) = part.strip_prefix("color=") {
            if value.len() == 6 {
                if let Ok(parsed) = u32::from_str_radix(value, 16) {
                    color = parsed;
                }
            }
        } else if let Some(value) = part.strip_prefix("badge=") {
            badge = decode_query_component(value);
        }
    }
    Some((color, badge))
}

fn decode_query_component(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = bytes[index + 1] as char;
            let low = bytes[index + 2] as char;
            if let (Some(high), Some(low)) = (high.to_digit(16), low.to_digit(16)) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(if bytes[index] == b'+' { b' ' } else { bytes[index] });
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::{BUNDLED_ICONS, Icon, icon_type_from_identifier, is_short_text_icon, named_bytes, template_icon_parts};

    #[test]
    fn a_row_falls_back_from_its_identifier_to_its_kind() {
        let row = |kind, identifier| Icon::for_row(kind, None, identifier);
        assert!(matches!(row("file", Some("fig://icon?type=git")), Icon::Bundled("git")));
        assert!(matches!(
            row("file", Some("fig://icon?type=unknown")),
            Icon::Bundled("file")
        ));
        assert!(matches!(row("cmd", Some("⭐")), Icon::Glyph(glyph) if glyph == "⭐"));
        assert!(matches!(row("history", None), Icon::History));
        assert!(matches!(row("shortcut", None), Icon::Tile { color: 0x3498db, .. }));
        assert!(matches!(row("mixin", None), Icon::Tile { color: 0x628dad, .. }));
        assert!(matches!(row("arg", None), Icon::Bundled("box")));
    }

    #[test]
    fn parses_fig_icon_type_and_ignores_other_query_parameters() {
        assert_eq!(icon_type_from_identifier("fig://icon?type=folder"), Some("folder"));
        assert_eq!(
            icon_type_from_identifier("fig://icon?color=ff0000&type=command&badge=x"),
            Some("command")
        );
        assert_eq!(icon_type_from_identifier("fig://template?type=folder"), None);
        assert_eq!(icon_type_from_identifier("⭐"), None);
    }

    #[test]
    fn resolves_bundled_product_icons_and_safely_rejects_unknown_types() {
        assert_eq!(icon_type_from_identifier("fig://icon?type=git"), Some("git"));
        assert_eq!(
            icon_type_from_identifier("fig://icon?badge=x&color=fff&type=docker"),
            Some("docker")
        );
        assert_eq!(icon_type_from_identifier("fig://icon?type=github"), Some("github"));
        assert!(named_bytes("git").is_some());
        assert!(named_bytes("docker").is_some());
        assert_eq!(
            icon_type_from_identifier("fig://icon?color=fff&type=not-a-real-icon"),
            None
        );
        assert!(named_bytes("not-a-real-icon").is_none());
    }

    #[test]
    fn overlay_file_icons_stay_small_enough_to_decode_cheaply() {
        for name in ["folder", "file", "symlink"] {
            let bytes = named_bytes(name).expect(name);
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name}");
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            assert!(width <= 64 && height <= 64, "{name} is {width}x{height}");
        }
        for (name, bytes) in BUNDLED_ICONS {
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name}");
        }
    }

    #[test]
    fn every_bundled_png_can_be_asked_for() {
        assert_eq!(BUNDLED_ICONS.len(), 39);
        for (name, bytes) in BUNDLED_ICONS {
            assert!(!bytes.is_empty(), "{name}");
            assert_eq!(
                icon_type_from_identifier(&format!("fig://icon?type={name}")),
                Some(*name)
            );
            assert!(named_bytes(name).is_some(), "{name}");
        }
        // Preserve the old aliases while allowing catalog-specific art.
        assert_eq!(
            icon_type_from_identifier("fig://icon?type=commandkey"),
            Some("commandkey")
        );
        assert_eq!(icon_type_from_identifier("fig://icon?type=string"), Some("string"));
        assert_eq!(icon_type_from_identifier("fig://icon?type=npm"), Some("npm"));
        assert_eq!(icon_type_from_identifier("fig://icon?type=yarn"), Some("yarn"));
        assert_eq!(icon_type_from_identifier("fig://icon?type=pnpm"), Some("package"));
    }

    #[test]
    fn recognizes_short_text_icons_without_treating_urls_as_glyphs() {
        assert!(is_short_text_icon("⭐"));
        assert!(is_short_text_icon("ab"));
        assert!(!is_short_text_icon("http"));
        assert!(!is_short_text_icon("https://example.com/icon.png"));
    }

    #[test]
    fn parses_template_tile_color_and_badge() {
        assert_eq!(
            template_icon_parts("fig://template?color=3498db&badge=%F0%9F%92%A1"),
            Some((0x3498db, "💡".into()))
        );
    }
}
