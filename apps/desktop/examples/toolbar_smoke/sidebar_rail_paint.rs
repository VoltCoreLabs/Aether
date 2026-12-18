//! Pixel witness for the fixed, local, light Start page in the owned rail smoke.
//! This is neither a runtime resize fence nor a claim about compositor present.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Current,
    Stale,
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameKey {
    pub image: usize,
    pub viewport: [u32; 4],
    pub scale_bits: u32,
}

#[derive(Default)]
pub struct Witness(Option<FrameKey>);

impl Witness {
    pub fn is_pinned(&self) -> bool {
        self.0.is_some()
    }

    pub fn observe(
        &mut self,
        frame: Option<(FrameKey, Option<&[u8]>)>,
        before_width: u32,
    ) -> Option<Layout> {
        if let Some(expected) = self.0 {
            return Some(if frame.is_some_and(|(key, _)| key == expected) {
                Layout::Current
            } else {
                Layout::Inconclusive
            });
        }
        let (key, bytes) = frame?;
        let [_, _, width, height] = key.viewport;
        let scale = f32::from_bits(key.scale_bits);
        let layout = bytes.map_or(Layout::Inconclusive, |bytes| {
            classify(bytes, width, height, before_width, scale)
        });
        if layout == Layout::Current {
            self.0 = Some(key);
        }
        Some(layout)
    }
}

fn card_samples(width: usize, scale: f32) -> Option<[usize; 4]> {
    // Same local.css constraints as host_resize_evidence.py: 5vw clamped
    // to 16..48 CSS px, then a centered card at most 560 CSS px wide.
    let width_px = width as f32;
    let margin = (width_px / 20.)
        .clamp(16. * scale, 48. * scale)
        .max((width_px - 560. * scale) / 2.)
        .round() as usize;
    let gap = (3. * scale).ceil() as usize;
    let inside = margin.checked_add(gap)?;
    if inside >= (width.saturating_sub(1)) / 2 {
        return None;
    }
    Some([
        margin.checked_sub(gap)?,
        inside,
        width - 1 - inside,
        width - 1 - (margin - gap),
    ])
}

fn classify(bytes: &[u8], width: u32, height: u32, before_width: u32, scale: f32) -> Layout {
    if !(0.75..=1.5).contains(&scale)
        || !(32..=4096).contains(&height)
        || !(32..width).contains(&before_width)
        || width > 4096
    {
        return Layout::Inconclusive;
    }
    let (w, h, old) = (width as usize, height as usize, before_width as usize);
    let (Some(now), Some(previous)) = (card_samples(w, scale), card_samples(old, scale)) else {
        return Layout::Inconclusive;
    };
    if bytes.len() != w * h * 4 {
        return Layout::Inconclusive;
    }
    let white = [255; 4];
    let mut current_rows = 0;
    let mut stale_rows = 0;
    let mut total = 0;
    for y in (3 * h / 10..7 * h / 10).step_by(5) {
        total += 1;
        let pixel = |x| {
            let start = (y * w + x) * 4;
            &bytes[start..start + 4]
        };
        let canvas = |x| pixel(x) == [243, 243, 247, 255] || pixel(x) == [247, 243, 243, 255];
        let card = |[left, inside_left, inside_right, right]: [usize; 4]| {
            canvas(left)
                && pixel(inside_left) == white
                && pixel(inside_right) == white
                && canvas(right)
        };
        current_rows += usize::from(card(now));
        // The observed stale case has the old, left-anchored local layout
        // and an opaque white uncovered band. Unknown patterns stay unknown.
        stale_rows += usize::from(
            card(previous) && pixel(old + (w - old) / 2) == white && pixel(w - 4) == white,
        );
    }
    match (current_rows * 2 > total, stale_rows * 2 > total) {
        (true, false) => Layout::Current,
        (false, true) => Layout::Stale,
        _ => Layout::Inconclusive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: u32 = 888;
    const OLD: u32 = 524;
    const HEIGHT: u32 = 572;

    fn sample(layout_width: u32, canvas: [u8; 4]) -> Vec<u8> {
        let mut bytes = vec![255; (WIDTH * HEIGHT * 4) as usize];
        // Independently lay out each tested fixture width as local.css does.
        let margin = 16
            .max((layout_width / 20).min(48))
            .max(layout_width.saturating_sub(560) / 2);
        for row in bytes.as_chunks_mut::<{ WIDTH as usize * 4 }>().0 {
            for x in (0..margin).chain(layout_width - margin..layout_width) {
                let start = x as usize * 4;
                row[start..start + 4].copy_from_slice(&canvas);
            }
        }
        bytes
    }

    fn key() -> FrameKey {
        FrameKey {
            image: 12,
            viewport: [8, 60, WIDTH, HEIGHT],
            scale_bits: 1_f32.to_bits(),
        }
    }

    #[test]
    fn width_header_cannot_disguise_a_previous_layout_and_white_strip() {
        let bytes = sample(OLD, [243, 243, 247, 255]);
        let mut witness = Witness::default();
        assert_eq!(
            witness.observe(Some((key(), Some(&bytes))), OLD),
            Some(Layout::Stale)
        );
        assert!(!witness.is_pinned());
    }

    #[test]
    fn centered_current_frame_pins_exact_image_extent_origin_and_scale() {
        for canvas in [[243, 243, 247, 255], [247, 243, 243, 255]] {
            let bytes = sample(WIDTH, canvas);
            let mut witness = Witness::default();
            let key = key();
            assert_eq!(witness.observe(None, OLD), None);
            assert_eq!(
                witness.observe(Some((key, Some(&bytes))), OLD),
                Some(Layout::Current)
            );
            assert!(witness.is_pinned());
            assert_eq!(
                witness.observe(Some((key, None)), OLD),
                Some(Layout::Current)
            );
            for changed in [
                FrameKey {
                    image: key.image + 1,
                    ..key
                },
                FrameKey {
                    viewport: [64, 60, WIDTH, HEIGHT],
                    ..key
                },
                FrameKey {
                    viewport: [8, 60, WIDTH - 1, HEIGHT],
                    ..key
                },
                FrameKey {
                    scale_bits: 1.25_f32.to_bits(),
                    ..key
                },
            ] {
                assert_eq!(
                    witness.observe(Some((changed, Some(&bytes))), OLD),
                    Some(Layout::Inconclusive)
                );
            }
            assert_eq!(witness.observe(None, OLD), Some(Layout::Inconclusive));
        }
    }

    #[test]
    fn uniform_or_missing_or_badly_sized_pixels_are_not_evidence() {
        let white = vec![255; (WIDTH * HEIGHT * 4) as usize];
        for bytes in [Some(white.as_slice()), Some(&white[..64]), None] {
            let mut witness = Witness::default();
            assert_eq!(
                witness.observe(Some((key(), bytes)), OLD),
                Some(Layout::Inconclusive)
            );
            assert!(!witness.is_pinned());
        }
    }
}
