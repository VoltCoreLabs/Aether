//! Logical-pixel tokens for the navigation toolbar; viewport profiles are separate.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ToolbarDensity {
    Compact,
    #[default]
    Standard,
    Airy,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ToolbarMetrics {
    pub(super) height: f32,
    pub(super) button: f32,
    pub(super) icon: f32,
    pub(super) address_height: f32,
    pub(super) address_padding_y: f32,
}

impl ToolbarDensity {
    pub(super) fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("compact") => Self::Compact,
            Some("airy") => Self::Airy,
            _ => Self::Standard,
        }
    }

    pub(super) fn metrics(self) -> ToolbarMetrics {
        match self {
            Self::Compact => ToolbarMetrics {
                height: 44.,
                button: 32.,
                icon: 18.,
                address_height: 38.,
                address_padding_y: 6.,
            },
            Self::Standard => ToolbarMetrics {
                height: 52.,
                button: 36.,
                icon: 18.,
                address_height: 40.,
                address_padding_y: 8.,
            },
            Self::Airy => ToolbarMetrics {
                height: 60.,
                button: 40.,
                icon: 20.,
                address_height: 40.,
                address_padding_y: 8.,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_alternative_densities_change_the_standard_default() {
        for value in [None, Some(""), Some("standard"), Some("unknown")] {
            assert_eq!(
                ToolbarDensity::from_preference(value),
                ToolbarDensity::Standard
            );
        }
        assert_eq!(ToolbarDensity::default(), ToolbarDensity::Standard);
        assert_eq!(
            ToolbarDensity::from_preference(Some("compact")),
            ToolbarDensity::Compact
        );
        assert_eq!(
            ToolbarDensity::from_preference(Some("airy")),
            ToolbarDensity::Airy
        );
    }

    #[test]
    fn navigation_tokens_match_the_design_without_changing_standard() {
        for (profile, expected) in [
            (ToolbarDensity::Compact, (44., 32., 18., 38., 6.)),
            (ToolbarDensity::Standard, (52., 36., 18., 40., 8.)),
            (ToolbarDensity::Airy, (60., 40., 20., 40., 8.)),
        ] {
            let m = profile.metrics();
            assert_eq!(
                (
                    m.height,
                    m.button,
                    m.icon,
                    m.address_height,
                    m.address_padding_y
                ),
                expected
            );
        }
    }

    #[test]
    fn address_line_height_and_focus_border_fit_all_toolbar_profiles() {
        for profile in [
            ToolbarDensity::Compact,
            ToolbarDensity::Standard,
            ToolbarDensity::Airy,
        ] {
            let m = profile.metrics();
            assert!(m.address_height >= 20. + 2. * m.address_padding_y + 4.);
            assert!(m.height >= m.address_height && m.height >= m.button);
            assert!(m.button >= m.icon + 4.);
        }
    }
}
