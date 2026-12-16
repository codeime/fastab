//! The completion list's themes, as the Settings window offers them. Their colors
//! are in `themes/*.json`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeAppearance {
    System,
    Light,
    Dark,
}

impl ThemeAppearance {
    /// Also the id of the plain theme with this appearance.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

pub(crate) struct ThemeSwatch {
    pub(crate) id: &'static str,
    pub(crate) label_en: &'static str,
    pub(crate) label_zh: &'static str,
    pub(crate) appearance: ThemeAppearance,
}

/// Three built-in themes and nine bundled palettes.
pub(crate) const THEMES: &[ThemeSwatch] = &[
    ThemeSwatch {
        id: "system",
        label_en: "System",
        label_zh: "跟随系统",
        appearance: ThemeAppearance::System,
    },
    ThemeSwatch {
        id: "light",
        label_en: "Light",
        label_zh: "浅色",
        appearance: ThemeAppearance::Light,
    },
    ThemeSwatch {
        id: "github-light",
        label_en: "GitHub Light",
        label_zh: "GitHub Light",
        appearance: ThemeAppearance::Light,
    },
    ThemeSwatch {
        id: "claude-light",
        label_en: "Claude Light",
        label_zh: "Claude Light",
        appearance: ThemeAppearance::Light,
    },
    ThemeSwatch {
        id: "catppuccin-latte",
        label_en: "Catppuccin Latte",
        label_zh: "Catppuccin Latte",
        appearance: ThemeAppearance::Light,
    },
    ThemeSwatch {
        id: "dark",
        label_en: "Dark",
        label_zh: "深色",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "github-dark",
        label_en: "GitHub Dark",
        label_zh: "GitHub Dark",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "claude-dark",
        label_en: "Claude Dark",
        label_zh: "Claude Dark",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "nord",
        label_en: "Nord",
        label_zh: "Nord",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "gruvbox-dark",
        label_en: "Gruvbox Dark",
        label_zh: "Gruvbox Dark",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "one-dark",
        label_en: "One Dark",
        label_zh: "One Dark",
        appearance: ThemeAppearance::Dark,
    },
    ThemeSwatch {
        id: "tokyo-night",
        label_en: "Tokyo Night",
        label_zh: "Tokyo Night",
        appearance: ThemeAppearance::Dark,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_twelve_unique_theme_ids() {
        let mut ids: Vec<_> = THEMES.iter().map(|theme| theme.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(THEMES.len(), 12);
        assert_eq!(ids.len(), THEMES.len());
    }

    #[test]
    fn every_named_theme_has_a_file_that_looks_as_the_catalog_says() {
        let themes_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        let mut named = 0;
        for theme in THEMES.iter().filter(|theme| theme.id != theme.appearance.name()) {
            named += 1;
            let text = std::fs::read_to_string(themes_dir.join(format!("{}.json", theme.id))).expect("bundled theme");
            let background = fastab_overlay::theme_from_json(&text).expect("a theme").background;
            let brightness = (0..3).map(|channel| (background >> (8 * channel)) & 0xff).sum::<u32>() / 3;
            let light = theme.appearance == ThemeAppearance::Light;
            assert_eq!(brightness > 127, light, "{}", theme.id);
        }
        assert_eq!(named, 9);
    }
}
