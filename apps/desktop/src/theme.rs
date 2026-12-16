//! Browser chrome tokens from design.md. Web content keeps its own colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    LightLavender,
    Dark,
    DarkLavender,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub window: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub secondary_surface: u32,
    pub hover: u32,
    pub active: u32,
    pub text: u32,
    pub secondary: u32,
    pub accent: u32,
    pub border: u32,
}

const LIGHT: Palette = Palette {
    window: 0xf3f3f7,
    sidebar: 0xededf3,
    surface: 0xffffff,
    secondary_surface: 0xf7f7fa,
    hover: 0xe8e8ef,
    active: 0xe8e1fa,
    text: 0x25242c,
    secondary: 0x62616f,
    accent: 0x8063c9,
    border: 0xdedee7,
};

const LIGHT_LAVENDER: Palette = Palette {
    window: 0xf1edf9,
    sidebar: 0xeae4f5,
    surface: 0xfcfaff,
    secondary_surface: 0xf5f1fc,
    hover: 0xe4ddf2,
    active: 0xdcd0f5,
    text: 0x2c2638,
    secondary: 0x675d77,
    accent: 0x7957c5,
    border: 0xdcd3e9,
};

const GRAPHITE: Palette = Palette {
    window: 0x19191d,
    sidebar: 0x1e1e23,
    surface: 0x25252b,
    secondary_surface: 0x2c2c33,
    hover: 0x323239,
    active: 0x3b344c,
    text: 0xf0eff5,
    secondary: 0xb1afbd,
    accent: 0xb7a0f2,
    border: 0x37373f,
};

const DARK_LAVENDER: Palette = Palette {
    window: 0x1d1a24,
    sidebar: 0x24202e,
    surface: 0x2a2535,
    secondary_surface: 0x332d40,
    hover: 0x3c354b,
    active: 0x483b61,
    text: 0xf2eef9,
    secondary: 0xb9b0c9,
    accent: 0xc1aaf7,
    border: 0x40384d,
};

impl Theme {
    /// Unknown values intentionally follow the platform rather than forcing a mode.
    pub fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("light-lavender") => Self::LightLavender,
            Some("dark") => Self::Dark,
            Some("dark-lavender") => Self::DarkLavender,
            _ => Self::System,
        }
    }

    pub fn palette(self, system_dark: bool) -> Palette {
        match self {
            Self::System if system_dark => GRAPHITE,
            Self::System | Self::Light => LIGHT,
            Self::LightLavender => LIGHT_LAVENDER,
            Self::Dark => GRAPHITE,
            Self::DarkLavender => DARK_LAVENDER,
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
    fn lavender_preferences_override_the_platform_with_their_own_tokens() {
        for (name, expected) in [
            ("light-lavender", (0xf1edf9, 0xfcfaff, 0x7957c5)),
            ("dark-lavender", (0x1d1a24, 0x2a2535, 0xc1aaf7)),
        ] {
            let theme = Theme::from_preference(Some(name));
            for system_dark in [false, true] {
                let colors = theme.palette(system_dark);
                assert_eq!(
                    (colors.window, colors.surface, colors.accent),
                    expected,
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn inter_requires_an_installed_family_not_a_similar_name() {
        assert!(has_inter(&["Inter".into()]));
        assert!(!has_inter(&["Inter Tight".into()]));
        assert!(!has_inter(&[]));
    }

    fn contrast(foreground: u32, background: u32) -> f64 {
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

        let a = luminance(foreground);
        let b = luminance(background);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    // The bundled page styles use flat rules with one selector each. Read their
    // actual color assignments so a component using the wrong token fails too.
    fn declaration<'a>(css: &'a str, selector: &str, property: &str) -> Option<&'a str> {
        css.rsplit('}')
            .filter_map(|rule| rule.split_once('{'))
            .filter(|(key, _)| key.trim() == selector)
            .flat_map(|(_, block)| block.rsplit(';'))
            .filter_map(|entry| entry.split_once(':'))
            .find_map(|(key, value)| (key.trim() == property).then_some(value.trim()))
    }

    fn page_token(css: &str, name: &str) -> u32 {
        let hex = declaration(css, ":root", name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .strip_prefix('#')
            .expect("expected an RGB literal");
        let rgb = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 => hex.to_owned(),
            _ => panic!("unsupported page color {name}: #{hex}"),
        };
        u32::from_str_radix(&rgb, 16).unwrap()
    }

    #[test]
    fn built_in_pages_match_the_shell_and_keep_components_readable() {
        const BASE: &str = include_str!("../../engine-host/src/pages/local.css");
        for (theme, palette, css) in [
            ("light", LIGHT, BASE),
            (
                "graphite",
                GRAPHITE,
                include_str!("../../engine-host/src/pages/graphite.css"),
            ),
            (
                "light-lavender",
                LIGHT_LAVENDER,
                include_str!("../../engine-host/src/pages/light-lavender.css"),
            ),
            (
                "dark-lavender",
                DARK_LAVENDER,
                include_str!("../../engine-host/src/pages/dark-lavender.css"),
            ),
        ] {
            for (token, expected) in [
                ("--canvas", palette.window),
                ("--surface", palette.surface),
                ("--primary", palette.text),
                ("--secondary", palette.secondary),
                ("--focus", palette.accent),
                ("--border", palette.border),
                ("--tint", palette.active),
            ] {
                assert_eq!(page_token(css, token), expected, "{theme} {token}");
            }

            // local.css supplies the shared rules. Other sheets override :root.
            let color = |selectors: &[&str], property: &str| {
                let name = selectors
                    .iter()
                    .find_map(|selector| declaration(BASE, selector, property))
                    .and_then(|value| value.split_once("var("))
                    .and_then(|(_, token)| token.strip_suffix(')'))
                    .unwrap_or_else(|| {
                        panic!("expected a color token for {selectors:?} {property}")
                    });
                page_token(css, name)
            };
            let surface = color(&["main"], "background-color");
            for (component, foreground, background, minimum) in [
                ("heading", color(&["h1", "body"], "color"), surface, 3.),
                ("paragraph", color(&["p"], "color"), surface, 4.5),
                ("link", color(&["a"], "color"), surface, 4.5),
                (
                    "hovered link",
                    color(&["a:hover", "a"], "color"),
                    color(&["a:hover"], "background-color"),
                    4.5,
                ),
                (
                    "badge",
                    color(&[".eyebrow"], "color"),
                    color(&[".eyebrow"], "background-color"),
                    4.5,
                ),
                (
                    "focus ring",
                    color(&["a:focus-visible"], "outline"),
                    surface,
                    3.,
                ),
            ] {
                let ratio = contrast(foreground, background);
                assert!(
                    ratio >= minimum,
                    "{theme} {component}: {ratio:.3}:1, expected at least {minimum}:1"
                );
            }
        }
    }

    #[test]
    fn toolbar_text_meets_normal_text_contrast() {
        for palette in [LIGHT, LIGHT_LAVENDER, GRAPHITE, DARK_LAVENDER] {
            for foreground in [palette.text, palette.secondary] {
                for background in [
                    palette.window,
                    palette.sidebar,
                    palette.surface,
                    palette.secondary_surface,
                ] {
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
