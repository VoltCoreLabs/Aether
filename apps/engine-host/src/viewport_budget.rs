//! Two-slot backing and CPU frame policy for the owned local AE02 host.
use render_bridge::split::{Extent, Viewport};
use std::ffi::OsString;
use std::io;
use std::num::NonZeroUsize;

// Internal matching-child argv, not a public Desktop option or a wire feature.
const WINDOWED_LOCAL_ARG: &str = "--local-tab-content";
const PREVIEW_SIZE: (u32, u32) = (320, 180);
const WINDOWED_LIMIT: (u32, u32) = (960, 640);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ViewportProfile {
    Preview,
    WindowedLocal,
}

impl ViewportProfile {
    pub(super) fn from_split_tail(mut tail: impl Iterator<Item = OsString>) -> io::Result<Self> {
        if tail.next().is_some_and(|arg| arg == WINDOWED_LOCAL_ARG) {
            if tail.next().is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid AE02 local content child arguments",
                ));
            }
            Ok(Self::WindowedLocal)
        } else {
            // Keep the existing split preview and its legacy optional tail.
            Ok(Self::Preview)
        }
    }

    fn max_bytes_per_slot(self) -> usize {
        let (width, height) = match self {
            Self::Preview => PREVIEW_SIZE,
            Self::WindowedLocal => WINDOWED_LIMIT,
        };
        Extent::new(width, height)
            .expect("fixed AE02 slot bounds fit the codec")
            .rgba_bytes()
    }

    pub(super) fn admits_extent(self, extent: Extent) -> bool {
        extent.rgba_bytes() <= self.max_bytes_per_slot()
            && (self == Self::Preview
                || (extent.width() <= WINDOWED_LIMIT.0 && extent.height() <= WINDOWED_LIMIT.1))
    }

    pub(super) fn admits_resize(self, viewport: Viewport) -> bool {
        self.admits_extent(viewport.extent())
            // The new content profile only has a physical 1x contract;
            // it does not inherit a later independent DPI enablement.
            && (self == Self::Preview || viewport.scale() == 1.)
    }

    pub(super) fn frame_budget(self, slots: usize) -> Option<NonZeroUsize> {
        NonZeroUsize::new(self.max_bytes_per_slot().checked_mul(slots)?)
    }

    pub(super) fn admits_split(self, split: bool) -> bool {
        !split || self == Self::Preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::split::{
        BindingGeneration, FrameCredits, FrameKey, FrameSequence, FrameTag, SessionId,
        SizeGeneration, Slot, Surface, View,
    };

    #[test]
    fn only_exact_child_tail_selects_the_windowed_profile() {
        let parse =
            |args: &[&str]| ViewportProfile::from_split_tail(args.iter().map(OsString::from));
        assert_eq!(parse(&[]).unwrap(), ViewportProfile::Preview);
        assert_eq!(
            parse(&["--other", WINDOWED_LOCAL_ARG]).unwrap(),
            ViewportProfile::Preview
        );
        assert_eq!(
            parse(&[WINDOWED_LOCAL_ARG]).unwrap(),
            ViewportProfile::WindowedLocal
        );
        assert!(parse(&[WINDOWED_LOCAL_ARG, "--other"]).is_err());
    }

    #[test]
    fn profiles_keep_distinct_extent_and_two_slot_limits() {
        let extent = |w, h| Extent::new(w, h).unwrap();
        let preview = ViewportProfile::Preview;
        let windowed = ViewportProfile::WindowedLocal;
        assert!(preview.admits_extent(extent(320, 180)));
        assert!(preview.admits_extent(extent(640, 90)));
        assert!(!preview.admits_extent(extent(640, 91)));
        assert!(preview.admits_split(true));
        assert_eq!(preview.frame_budget(2).unwrap().get(), 460_800);

        assert!(!preview.admits_extent(extent(960, 640)));
        assert!(windowed.admits_extent(extent(960, 640)));
        assert!(!windowed.admits_extent(extent(961, 100)));
        assert!(!windowed.admits_extent(extent(100, 641)));
        assert!(!windowed.admits_extent(extent(4096, 4096)));
        assert!(windowed.admits_resize(Viewport::new(extent(960, 640), 1.).unwrap()));
        assert!(!windowed.admits_resize(Viewport::new(extent(960, 640), 1.25).unwrap()));
        assert!(!windowed.admits_split(true));
        assert!(windowed.admits_split(false));
        assert_eq!(windowed.frame_budget(2).unwrap().get(), 4_915_200);
        assert!(windowed.frame_budget(usize::MAX).is_none());
        assert!(windowed.frame_budget(0).is_none());
    }

    #[test]
    fn full_window_frames_keep_one_exact_credit_per_slot() {
        let session = SessionId::new(1).unwrap();
        let mut credits = FrameCredits::new(
            session,
            ViewportProfile::WindowedLocal.frame_budget(2).unwrap(),
        );
        let extent = Extent::new(960, 640).unwrap();
        let key = |slot, seq| FrameKey {
            session,
            tag: FrameTag {
                surface: Surface {
                    view: View {
                        slot,
                        generation: BindingGeneration::new(1).unwrap(),
                    },
                    size: SizeGeneration::new(1).unwrap(),
                },
                sequence: FrameSequence::new(seq).unwrap(),
            },
        };
        credits.reserve(key(Slot::A, 1), extent).unwrap();
        credits.reserve(key(Slot::B, 1), extent).unwrap();
        assert_eq!(credits.in_flight_bytes(), 4_915_200);
        assert!(credits.reserve(key(Slot::A, 2), extent).is_err());
        assert!(credits.reserve(key(Slot::B, 2), extent).is_err());
    }
}
