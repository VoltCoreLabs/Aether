//! Browser chrome tokens from design.md. Web content keeps its own colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub window: u32,
    pub surface: u32,
    pub hover: u32,
    pub active: u32,
    pub text: u32,
    pub secondary: u32,
    pub accent: u32,
    pub border: u32,
}

const LIGHT: Palette = Palette {
    window: 0xf3f3f7,
    surface: 0xffffff,
    hover: 0xe8e8ef,
    active: 0xe8e1fa,
    text: 0x25242c,
    secondary: 0x62616f,
    accent: 0x8063c9,
    border: 0xdedee7,
};

const GRAPHITE: Palette = Palette {
    window: 0x19191d,
    surface: 0x25252b,
    hover: 0x323239,
    active: 0x3b344c,
    text: 0xf0eff5,
    secondary: 0xb1afbd,
    accent: 0xb7a0f2,
    border: 0x37373f,
};

impl Theme {
    /// Unknown values intentionally follow the platform rather than forcing a mode.
    pub fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::System,
        }
    }

    pub fn palette(self, system_dark: bool) -> Palette {
        match self {
            Self::System if system_dark => GRAPHITE,
            Self::System | Self::Light => LIGHT,
            Self::Dark => GRAPHITE,
        }
    }
}

pub const UI_FONT: &str = "Inter";

pub fn has_inter(families: &[String]) -> bool {
    families.iter().any(|name| name == UI_FONT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_preference_supports_explicit_themes_and_defaults_to_system() {
        for value in [None, Some(""), Some("system"), Some("unknown")] {
            assert_eq!(Theme::from_preference(value), Theme::System);
        }
        assert_eq!(Theme::from_preference(Some("light")), Theme::Light);
        assert_eq!(Theme::from_preference(Some("dark")), Theme::Dark);
    }

    #[test]
    fn system_follows_platform_and_explicit_modes_override_it() {
        for dark in [false, true] {
            assert_eq!(
                Theme::System.palette(dark),
                if dark { GRAPHITE } else { LIGHT }
            );
            assert_eq!(Theme::Light.palette(dark), LIGHT);
            assert_eq!(Theme::Dark.palette(dark), GRAPHITE);
        }
    }

    #[test]
    fn inter_requires_an_installed_family_not_a_similar_name() {
        assert!(has_inter(&["Inter".into()]));
        assert!(!has_inter(&["Inter Tight".into()]));
        assert!(!has_inter(&[]));
    }

    #[test]
    fn toolbar_text_meets_normal_text_contrast() {
        fn luminance(color: u32) -> f64 {
            let channel = |shift: u32| {
                let v = f64::from((color >> shift) & 255) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }

        let contrast = |foreground, background| {
            let a = luminance(foreground);
            let b = luminance(background);
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for palette in [LIGHT, GRAPHITE] {
            for foreground in [palette.text, palette.secondary] {
                for background in [palette.window, palette.surface] {
                    assert!(contrast(foreground, background) >= 4.5);
                }
            }
            for background in [
                palette.window,
                palette.surface,
                palette.hover,
                palette.active,
            ] {
                assert!(contrast(palette.text, background) >= 4.5);
                assert!(contrast(palette.accent, background) >= 3.);
            }
        }
    }
}
