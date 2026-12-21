//! Exact fixed stock-preview geometry and local CSS predicates for hosted proof.
pub(super) const WIDTH: usize = 320;
pub(super) const HEIGHT: usize = 180;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Phase {
    Before,
    After,
}

impl Phase {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Before => "stock-before",
            Self::After => "stock-after",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Receipt {
    pub(super) session: u64,
    pub(super) viewport: [usize; 2],
    pub(super) origins: [(usize, usize); 2],
    pub(super) sequences: [u64; 2],
    pub(super) chrome: [u8; 3],
    pub(super) phase: Phase,
}

/// Physical translation of the exact 1x client inside the owned WGC frame.
#[cfg(any(windows, test))]
#[allow(dead_code, reason = "Used by the separate WGC capture example")]
#[derive(Clone, Copy)]
pub(super) struct CaptureGeometry {
    pub(super) extent: [u32; 2],
    pub(super) client_origin: [usize; 2],
}

impl Receipt {
    pub(super) fn valid_geometry(&self) -> bool {
        let [width, height] = self.viewport;
        let [(ax, ay), (bx, by)] = self.origins;
        (900..=1010).contains(&width)
            && (580..=720).contains(&height)
            && ax >= 8
            && ay >= 8
            && ay == by
            && ax.checked_add(WIDTH).is_some_and(|right| right < bx)
            && bx
                .checked_add(WIDTH + 8)
                .is_some_and(|right| right <= width)
            && by
                .checked_add(HEIGHT + 8)
                .is_some_and(|bottom| bottom <= height)
    }

    #[allow(dead_code, reason = "Only the proof producer serializes the receipt")]
    pub(super) fn encode(&self, pid: u32) -> String {
        let [w, h] = self.viewport;
        let [(ax, ay), (bx, by)] = self.origins;
        let [aseq, bseq] = self.sequences;
        let [r, g, b] = self.chrome;
        let phase = self.phase.name();
        let session = self.session;
        format!(
            "stock-ae02-v1 {pid} {session} {phase} {w} {h} {ax} {ay} {aseq} {bx} {by} {bseq} {r:02x}{g:02x}{b:02x}\n"
        )
    }

    #[allow(
        dead_code,
        reason = "Only the native capture worker parses the receipt"
    )]
    pub(super) fn parse(text: &str, pid: u32, phase: &str) -> Option<Self> {
        fn decimal<T: std::str::FromStr>(value: &str) -> Option<T> {
            (!value.starts_with('0') && value.bytes().all(|c| c.is_ascii_digit()))
                .then(|| value.parse().ok())
                .flatten()
        }
        let [
            version,
            owner,
            session,
            stage,
            w,
            h,
            ax,
            ay,
            aseq,
            bx,
            by,
            bseq,
            rgb,
        ] = text
            .strip_suffix('\n')?
            .split(' ')
            .collect::<Vec<_>>()
            .try_into()
            .ok()?;
        let mode = match phase {
            "stock-before" => Phase::Before,
            "stock-after" => Phase::After,
            _ => return None,
        };
        if version != "stock-ae02-v1"
            || pid == 0
            || decimal::<u32>(owner)? != pid
            || stage != mode.name()
            || rgb.len() != 6
            || !rgb
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return None;
        }
        let value = Self {
            session: decimal(session)?,
            viewport: [decimal(w)?, decimal(h)?],
            origins: [(decimal(ax)?, decimal(ay)?), (decimal(bx)?, decimal(by)?)],
            sequences: [decimal(aseq)?, decimal(bseq)?],
            chrome: [0, 2, 4].map(|start| u8::from_str_radix(&rgb[start..start + 2], 16).unwrap()),
            phase: mode,
        };
        value.valid_geometry().then_some(value)
    }

    #[cfg(any(windows, test))]
    #[allow(dead_code, reason = "Used by the separate WGC capture example")]
    pub(super) fn supports_frame(self, width: u32, height: u32, geometry: CaptureGeometry) -> bool {
        let [w, h] = self.viewport;
        geometry.extent == [width, height]
            && (w..=w + 16).contains(&(width as usize))
            && (h..=h + 64).contains(&(height as usize))
            && geometry.client_origin[0] <= width as usize - w
            && geometry.client_origin[1] <= height as usize - h
    }

    /// Check the exact GPUI client placement; never select it from page pixels.
    #[cfg(any(windows, test))]
    #[allow(dead_code, reason = "Used by the separate WGC capture example")]
    pub(super) fn b_crop(
        self,
        width: u32,
        height: u32,
        bgra: &[u8],
        geometry: CaptureGeometry,
    ) -> Result<Vec<u8>, &'static str> {
        if !self.supports_frame(width, height, geometry)
            || bgra.len() != width as usize * height as usize * 4
        {
            return Err("stock-split-frame-extent");
        }
        let stride = width as usize * 4;
        let pixel = |x: usize, y: usize| {
            let at = y * stride + x * 4;
            [bgra[at + 2], bgra[at + 1], bgra[at], bgra[at + 3]]
        };
        let [w, h] = self.viewport;
        let [(ax, ay), (bx, by)] = self.origins;
        let [dx, dy] = geometry.client_origin;
        let chrome = [6, w - 7].into_iter().all(|x| {
            [6, h - 7]
                .into_iter()
                .all(|y| near(pixel(dx + x, dy + y), self.chrome))
        });
        if !chrome || !expected_page(|x, y| pixel(dx + bx + x, dy + by + y), false) {
            return Err("stock-split-chrome-or-B-start-landmark");
        }
        let a = |x, y| pixel(dx + ax + x, dy + ay + y);
        let matches_a = match self.phase {
            Phase::Before => link(a).is_some(),
            Phase::After => expected_page(a, true),
        };
        if !matches_a {
            return Err("stock-split-A-did-not-match-its-local-page");
        }
        let mut crop = Vec::with_capacity((WIDTH - 16) * (HEIGHT - 16) * 4);
        for y in 8..HEIGHT - 8 {
            let start = (dy + by + y) * stride + (dx + bx + 8) * 4;
            crop.extend_from_slice(&bgra[start..start + (WIDTH - 16) * 4]);
        }
        Ok(crop)
    }
}

fn near(pixel: [u8; 4], expected: [u8; 3]) -> bool {
    pixel[3] >= 250
        && pixel
            .into_iter()
            .zip(expected)
            .all(|(a, b)| a.abs_diff(b) <= 6)
}

pub(super) fn expected_page(pixel: impl Fn(usize, usize) -> [u8; 4], about: bool) -> bool {
    if !near(pixel(7, 7), [243, 243, 247]) || !near(pixel(WIDTH - 8, 7), [243, 243, 247]) {
        return false;
    }
    let tint = (28..80)
        .flat_map(|y| (36..106).map(move |x| (x, y)))
        .filter(|&(x, y)| near(pixel(x, y), [232, 225, 250]))
        .take(24)
        .count()
        == 24;
    if about {
        return tint;
    }
    !tint
        && (28..142)
            .flat_map(|y| (36..284).map(move |x| (x, y)))
            .filter(|&(x, y)| near(pixel(x, y), [255, 255, 255]))
            .take(200)
            .count()
            == 200
        && (30..144)
            .flat_map(|y| (38..278).map(move |x| (x, y)))
            .filter(|&(x, y)| near(pixel(x, y), [37, 36, 44]))
            .take(8)
            .count()
            == 8
}

#[allow(
    dead_code,
    reason = "The stock proof producer locates the actual local link"
)]
pub(super) fn link(pixel: impl Fn(usize, usize) -> [u8; 4]) -> Option<(usize, usize)> {
    // Same long purple underline witness as the existing local split demo.
    (HEIGHT / 2..HEIGHT - 12).find_map(|y| {
        let mut span = 0;
        for x in 40..WIDTH / 2 {
            if near(pixel(x, y), [105, 74, 176]) {
                span += 1;
                if span == 40 {
                    return Some((x - span / 2, y - 5));
                }
            } else {
                span = 0;
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_requires_stock_size_owned_pid_nonoverlap_and_named_phase() {
        let text = "stock-ae02-v1 42 7 stock-before 960 640 20 100 1 360 100 2 f3f3f7\n";
        let receipt = Receipt::parse(text, 42, "stock-before").unwrap();
        assert_eq!(receipt.encode(42), text);
        assert!(Receipt::parse(text, 1, "stock-before").is_none());
        assert!(Receipt::parse(text, 42, "stock-after").is_none());
        assert!(Receipt::parse(&text.replace("960 640", "736 320"), 42, "stock-before").is_none());
        assert!(Receipt::parse(&text.replace("360 100", "330 100"), 42, "stock-before").is_none());
    }

    #[test]
    fn notes_distinguish_start_about_and_empty_b_and_return_exact_crop() {
        let text = "stock-ae02-v1 42 7 stock-before 960 640 20 100 1 360 100 2 f3f3f7\n";
        let before = Receipt::parse(text, 42, "stock-before").unwrap();
        let after = Receipt {
            phase: Phase::After,
            ..before
        };
        let geometry = CaptureGeometry {
            extent: [960, 640],
            client_origin: [0, 0],
        };
        let mut pixels = [247, 243, 243, 255].repeat(960 * 640);
        let paint = |buffer: &mut [u8], x, y, bytes: [u8; 4]| {
            let i = 4 * (y * 960 + x);
            buffer[i..i + 4].copy_from_slice(&bytes);
        };
        assert!(before.b_crop(960, 640, &pixels, geometry).is_err());
        for (ox, oy) in before.origins {
            for i in 0..200 {
                paint(&mut pixels, ox + 36 + i, oy + 28, [255; 4]);
            }
            for i in 0..8 {
                paint(&mut pixels, ox + 38 + i, oy + 30, [44, 36, 37, 255]);
            }
        }
        for i in 0..40 {
            paint(&mut pixels, 60 + i, 220, [176, 74, 105, 255]);
        }
        let crop = before.b_crop(960, 640, &pixels, geometry).unwrap();
        assert!(after.b_crop(960, 640, &pixels, geometry).is_err());
        for i in 0..24 {
            paint(&mut pixels, 56 + i, 128, [250, 225, 232, 255]);
        }
        assert_eq!(after.b_crop(960, 640, &pixels, geometry).unwrap(), crop);
        paint(&mut pixels, 460, 180, [220, 220, 220, 255]);
        assert_ne!(after.b_crop(960, 640, &pixels, geometry).unwrap(), crop);
    }

    #[test]
    fn exact_origin_handles_ambiguous_chrome_and_b_without_searching_for_a() {
        let before = Receipt::parse(
            "stock-ae02-v1 42 7 stock-before 960 640 20 100 1 360 100 2 f3f3f7\n",
            42,
            "stock-before",
        )
        .unwrap();
        let after = Receipt {
            phase: Phase::After,
            ..before
        };
        let [w, h] = [968, 664];
        let exact = CaptureGeometry {
            extent: [w, h],
            client_origin: [4, 12],
        };
        let guess = CaptureGeometry {
            client_origin: [0, 0],
            ..exact
        };
        let mut pixels = [247, 243, 243, 255].repeat((w * h) as usize);
        let paint = |buffer: &mut [u8], x, y, bytes: [u8; 4]| {
            let at = (y * w as usize + x) * 4;
            buffer[at..at + 4].copy_from_slice(&bytes);
        };
        for x in 420..640 {
            for y in 150..220 {
                paint(&mut pixels, x, y, [255; 4]);
            }
        }
        for x in 426..444 {
            paint(&mut pixels, x, 165, [44, 36, 37, 255]);
        }
        for x in 70..115 {
            paint(&mut pixels, x, 230, [176, 74, 105, 255]);
        }
        let b = before.b_crop(w, h, &pixels, exact).unwrap();
        // Both the earlier wrong origin and the true one passed Before.
        assert!(before.b_crop(w, h, &pixels, guess).is_ok());
        for x in 64..88 {
            paint(&mut pixels, x, 191, [250, 225, 232, 255]);
        }
        assert_eq!(
            after.b_crop(w, h, &pixels, guess).unwrap_err(),
            "stock-split-A-did-not-match-its-local-page"
        );
        assert_eq!(after.b_crop(w, h, &pixels, exact).unwrap(), b);
        assert!(after.b_crop(w + 1, h, &pixels, exact).is_err());
        assert!(!after.supports_frame(
            w,
            h,
            CaptureGeometry {
                client_origin: [9, 12],
                ..exact
            }
        ));

        // A plausible About badge only at the wrong offset cannot rescue A.
        for x in 64..88 {
            paint(&mut pixels, x, 191, [247, 243, 243, 255]);
            paint(&mut pixels, x, 128, [250, 225, 232, 255]);
        }
        assert!(after.b_crop(w, h, &pixels, guess).is_ok());
        assert_eq!(
            after.b_crop(w, h, &pixels, exact).unwrap_err(),
            "stock-split-A-did-not-match-its-local-page"
        );
    }
}
