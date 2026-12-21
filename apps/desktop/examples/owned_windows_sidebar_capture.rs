//! CI-only Windows Graphics Capture of the literal stock sidebar or checked split demo.
//! The launcher owns the process and supplies its exact HWND. No target lookup.
#![forbid(unsafe_code)]

#[cfg(any(windows, test))]
#[path = "../src/split_preview/proof_frame.rs"]
mod stock_split_evidence;

#[cfg(any(windows, test))]
mod evidence {
    #[derive(Clone, Copy)]
    pub(super) struct Extent {
        pub(super) width: u32,
        pub(super) height: u32,
        pub(super) dpi: u32,
    }

    impl Extent {
        pub(super) fn allowed(self) -> bool {
            (96..=192).contains(&self.dpi)
                && (self.px(900)..=self.px(1010)).contains(&self.width.try_into().unwrap_or(0))
                && (self.px(580)..=self.px(720)).contains(&self.height.try_into().unwrap_or(0))
        }

        fn px(self, logical: usize) -> usize {
            (logical * self.dpi as usize + 48) / 96
        }
    }

    #[derive(Clone, Copy)]
    enum Side {
        Left,
        Right,
    }

    #[cfg(windows)]
    pub(super) fn check(extent: Extent, bgra: &[u8]) -> Result<(), &'static str> {
        // The literal stock launcher sets this only on its own capture worker.
        // Leave the shared WGC command, ownership and other profiles untouched.
        let side = match std::env::var("AETHER_STOCK_SIDEBAR_CAPTURE_SIDE").as_deref() {
            Ok("left") | Err(std::env::VarError::NotPresent) => Side::Left,
            Ok("right") => Side::Right,
            _ => return Err("invalid-stock-sidebar-capture-side"),
        };
        check_side(extent, bgra, side)
    }

    fn check_side(extent: Extent, bgra: &[u8], side: Side) -> Result<(), &'static str> {
        if !extent.allowed() || bgra.len() != extent.width as usize * extent.height as usize * 4 {
            return Err("unmatched-window-extent-or-readback");
        }
        let width = extent.width as usize;
        let height = extent.height as usize;
        let px = |n| extent.px(n);
        let matches = |x, y, [r, g, b]: [u8; 3]| {
            let at = (y * width + x) * 4;
            let pixel = &bgra[at..at + 4];
            pixel[3] >= 250
                && pixel[2].abs_diff(r) <= 4
                && pixel[1].abs_diff(g) <= 4
                && pixel[0].abs_diff(b) <= 4
        };

        // This is the ordinary Light theme, Standard toolbar and Soft viewport.
        // Locate chrome inside the visible DWM frame, not at screen coordinates.
        let panel = [0xed, 0xed, 0xf3];
        let middle = height / 2;
        let (left, right) = match side {
            Side::Left => {
                let left = (0..px(16))
                    .find(|&x| matches(x, middle, panel) && matches(x + px(248), middle, panel))
                    .ok_or("missing-left-column")?;
                let right = (left + px(252)..=left + px(260))
                    .find(|&x| !matches(x, middle, panel))
                    .ok_or("incorrect-left-column-width")?;
                (left, right)
            }
            Side::Right => {
                if matches(px(4), middle, panel) {
                    return Err("unexpected-left-column");
                }
                let right = (width - px(16)..=width)
                    .rev()
                    .find(|&x| {
                        matches(x - 1, middle, panel) && matches(x - 1 - px(248), middle, panel)
                    })
                    .ok_or("missing-right-column")?;
                let left = (right - px(260)..=right - px(252))
                    .rev()
                    .find(|&x| matches(x, middle, panel) && !matches(x - 1, middle, panel))
                    .ok_or("incorrect-right-column-width")?;
                (left, right)
            }
        };
        let top = (px(40)..px(130))
            .find(|&y| matches(left + px(4), y, panel) && matches(right - px(6), y, panel))
            .ok_or(match side {
                Side::Left => "missing-left-column-top",
                Side::Right => "missing-right-column-top",
            })?;
        if !matches(left + px(4), height - px(18), panel) {
            return Err(match side {
                Side::Left => "clipped-left-column",
                Side::Right => "clipped-right-column",
            });
        }
        // The row is left-aligned within its own column in either position.
        let rows = top + px(24)..top + px(92);
        let stripe = [0x80, 0x63, 0xc9];
        let active = [0xe8, 0xe1, 0xfa];
        let stripe_rows: Vec<_> = rows
            .clone()
            .filter(|&y| (left + px(8)..left + px(24)).any(|x| matches(x, y, stripe)))
            .collect();
        if !(px(10)..=px(16)).contains(&stripe_rows.len())
            || rows.filter(|&y| matches(left + px(168), y, active)).count() < px(20)
        {
            return Err("missing-selected-row");
        }
        let center = (stripe_rows[0] + stripe_rows[stripe_rows.len() - 1]) / 2;
        if (center - px(9)..=center + px(9))
            .flat_map(|y| (left + px(22)..left + px(112)).map(move |x| (x, y)))
            .filter(|&(x, y)| matches(x, y, [0x25, 0x24, 0x2c]))
            .count()
            < 8
        {
            return Err("missing-selected-row-label");
        }

        // Exclude the rounded chrome edge only for measurement. Save the whole
        // source frame. A blank or a top-left Servo fragment has no centered card.
        let (x0, x1) = match side {
            Side::Left => (right + px(24), width - px(24)),
            Side::Right => (px(24), left - px(24)),
        };
        let y0 = top + px(24);
        let y1 = height - px(24);
        let (mut l, mut r, mut t, mut b) = (x1, x0, y1, y0);
        let (mut total, mut white, mut different) = (0usize, 0usize, 0usize);
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(2) {
                total += 1;
                if !matches(x, y, [0xf3, 0xf3, 0xf7]) {
                    different += 1;
                    white += usize::from(matches(x, y, [255, 255, 255]));
                    l = l.min(x);
                    r = r.max(x);
                    t = t.min(y);
                    b = b.max(y);
                }
            }
        }
        let (w, h) = (x1 - x0, y1 - y0);
        if white * 100 < total * 7
            || different * 100 > total * 60
            || r.saturating_sub(l) * 100 < w * 30
            || b.saturating_sub(t) * 100 < h * 23
            || (l + r).abs_diff(x0 + x1) * 100 > w * 13
            || (t + b).abs_diff(y0 + y1) * 100 > h * 18
            || l <= x0
            || r >= x1 - 2
            || t <= y0
            || b >= y1 - 2
        {
            return Err("blank-clipped-or-off-center-start-card");
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const SIZE: Extent = Extent {
            width: 960,
            height: 640,
            dpi: 96,
        };

        fn paint(data: &mut [u8], [x, y, right, bottom]: [usize; 4], [r, g, b]: [u8; 3]) {
            for j in y..bottom {
                for i in x..right {
                    let at = (j * SIZE.width as usize + i) * 4;
                    data[at..at + 4].copy_from_slice(&[b, g, r, 255]);
                }
            }
        }

        #[test]
        fn right_window_requires_right_column_and_the_same_row_alignment() {
            let mut data = vec![0; SIZE.width as usize * SIZE.height as usize * 4];
            paint(&mut data, [0, 0, 960, 640], [0xf3, 0xf3, 0xf7]);
            paint(&mut data, [704, 52, 960, 640], [0xed, 0xed, 0xf3]);
            paint(&mut data, [712, 88, 952, 126], [0xe8, 0xe1, 0xfa]);
            // A mirrored accent/label does not count: row content remains LTR.
            paint(&mut data, [944, 100, 947, 114], [0x80, 0x63, 0xc9]);
            paint(&mut data, [927, 101, 934, 110], [0x25, 0x24, 0x2c]);
            assert_eq!(
                check_side(SIZE, &data, Side::Right),
                Err("missing-selected-row")
            );
            paint(&mut data, [712, 88, 952, 126], [0xe8, 0xe1, 0xfa]);
            paint(&mut data, [716, 100, 719, 114], [0x80, 0x63, 0xc9]);
            paint(&mut data, [730, 101, 737, 110], [0x25, 0x24, 0x2c]);
            assert_eq!(
                check_side(SIZE, &data, Side::Right),
                Err("blank-clipped-or-off-center-start-card")
            );
            paint(&mut data, [72, 239, 632, 453], [255, 255, 255]);
            assert_eq!(check_side(SIZE, &data, Side::Right), Ok(()));
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("missing-left-column")
            );
        }

        #[test]
        fn window_content_requires_selected_row_and_centered_start() {
            let mut data = vec![0; SIZE.width as usize * SIZE.height as usize * 4];
            paint(&mut data, [0, 0, 960, 640], [0xf3, 0xf3, 0xf7]);
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("missing-left-column")
            );
            paint(&mut data, [0, 52, 256, 640], [0xed, 0xed, 0xf3]);
            paint(&mut data, [8, 88, 248, 126], [0xe8, 0xe1, 0xfa]);
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("missing-selected-row")
            );
            paint(&mut data, [12, 100, 15, 114], [0x80, 0x63, 0xc9]);
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("missing-selected-row-label")
            );
            paint(&mut data, [26, 101, 33, 110], [0x25, 0x24, 0x2c]);
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("blank-clipped-or-off-center-start-card")
            );
            paint(&mut data, [280, 76, 424, 180], [255, 255, 255]);
            assert_eq!(
                check_side(SIZE, &data, Side::Left),
                Err("blank-clipped-or-off-center-start-card")
            );
            paint(&mut data, [280, 76, 424, 180], [0xf3, 0xf3, 0xf7]);
            paint(&mut data, [328, 239, 888, 453], [255, 255, 255]);
            assert_eq!(check_side(SIZE, &data, Side::Left), Ok(()));
            assert_eq!(
                check_side(SIZE, &data, Side::Right),
                Err("unexpected-left-column")
            );
            assert_eq!(
                check_side(SIZE, &data[..data.len() - 4], Side::Left),
                Err("unmatched-window-extent-or-readback")
            );
        }
    }
}

#[cfg(any(windows, test))]
mod split_evidence {
    const COLUMNS: usize = 20;
    const POINTS: usize = 220;
    type Grid = Vec<Option<[u8; 3]>>;

    struct Pane {
        x: usize,
        y: usize,
        grid: Grid,
    }

    pub(super) struct Receipt {
        width: usize,
        height: usize,
        chrome: [u8; 3],
        panes: [Pane; 2],
        witnesses: Vec<usize>,
    }

    fn color(hex: &str) -> Option<[u8; 3]> {
        (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(hex, 16).ok())?
            .map(|value| [(value >> 16) as u8, (value >> 8) as u8, value as u8])
    }

    impl Receipt {
        pub(super) fn parse(text: &str, pid: u32) -> Option<Self> {
            if text.len() > 4096 || !text.is_ascii() || !text.ends_with('\n') {
                return None;
            }
            let mut lines = text.lines();
            let header: Vec<_> = lines.next()?.split_ascii_whitespace().collect();
            let ["ae02-final-v1", owner, width, height, chrome] = header.as_slice() else {
                return None;
            };
            let (width, height) = (width.parse().ok()?, height.parse().ok()?);
            if owner.parse::<u32>().ok()? != pid
                || !(700..=780).contains(&width)
                || !(270..=350).contains(&height)
                || lines.next()? != "A=/about B=/ focus=B scroll=B unchanged=A"
            {
                return None;
            }
            let mut pane = |label| {
                let fields: Vec<_> = lines.next()?.split_ascii_whitespace().collect();
                let [archive_label, x, y, sequence, grid] = fields.as_slice() else {
                    return None;
                };
                let (x, y): (usize, usize) = (x.parse().ok()?, y.parse().ok()?);
                if archive_label != &label
                    || sequence.parse::<u64>().ok()? == 0
                    || x < 8
                    || y < 8
                    || x.checked_add(328)? >= width
                    || y.checked_add(188)? >= height
                    || grid.len() != POINTS * 6
                {
                    return None;
                }
                let grid: Grid = grid
                    .as_bytes()
                    .as_chunks::<6>()
                    .0
                    .iter()
                    .map(|hex| {
                        if hex == b"------" {
                            Some(None)
                        } else {
                            Some(Some(color(std::str::from_utf8(hex).ok()?)?))
                        }
                    })
                    .collect::<Option<_>>()?;
                (grid.iter().flatten().count() >= 100).then_some(Pane { x, y, grid })
            };
            let [a, b] = [pane("A")?, pane("B")?];
            if a.x + 320 >= b.x || a.y != b.y {
                return None;
            }
            let mut delta = lines.next()?.split_ascii_whitespace();
            if delta.next()? != "B" || lines.next().is_some() {
                return None;
            }
            let mut witnesses = Vec::new();
            for index in delta {
                let index = index.parse::<usize>().ok()?;
                if b.grid.get(index)?.is_none() || witnesses.contains(&index) {
                    return None;
                }
                witnesses.push(index);
            }
            if !(8..=20).contains(&witnesses.len()) {
                return None;
            }
            Some(Self {
                width,
                height,
                chrome: color(chrome)?,
                panes: [a, b],
                witnesses,
            })
        }

        pub(super) fn supports_frame(&self, width: u32, height: u32) -> bool {
            // CreateForWindow supplies the whole target including any native
            // frame around the demo canvas. The content must fit unscaled.
            (self.width..=self.width + 16).contains(&(width as usize))
                && (self.height..=self.height + 64).contains(&(height as usize))
        }

        pub(super) fn check(
            &self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            if !self.supports_frame(width, height)
                || bgra.len() != width as usize * height as usize * 4
            {
                return Err("unmatched-full-split-window-extent");
            }
            let matches = |x, y, [r, g, b]: [u8; 3]| {
                let at: usize = (y * width as usize + x) * 4;
                let [blue, green, red, alpha] = bgra[at..at + 4].try_into().unwrap();
                alpha >= 250
                    && r.abs_diff(red) <= 6
                    && g.abs_diff(green) <= 6
                    && b.abs_diff(blue) <= 6
            };
            for dy in 0..=height as usize - self.height {
                for dx in 0..=width as usize - self.width {
                    if ![6, self.width - 7].into_iter().all(|x| {
                        [6, self.height - 7]
                            .into_iter()
                            .all(|y| matches(dx + x, dy + y, self.chrome))
                    }) {
                        continue;
                    }
                    if self.panes.iter().enumerate().all(|(i, pane)| {
                        let same = |index, color| {
                            matches(
                                dx + pane.x + 8 + (index % COLUMNS) * 16,
                                dy + pane.y + 8 + (index / COLUMNS) * 16,
                                color,
                            )
                        };
                        let (mut count, mut good) = (0usize, 0usize);
                        for (index, expected) in pane.grid.iter().enumerate() {
                            if let Some(expected) = *expected {
                                count += 1;
                                good += usize::from(same(index, expected));
                            }
                        }
                        good * 100 >= count * 96
                            && (i == 0
                                || self
                                    .witnesses
                                    .iter()
                                    .filter(|&&j| same(j, pane.grid[j].unwrap()))
                                    .count()
                                    >= 8.max((self.witnesses.len() * 3).div_ceil(4)))
                    }) {
                        return Ok(());
                    }
                }
            }
            Err("full-owned-canvas-or-current-split-pane-landmarks-did-not-match")
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn current_two_pane_landmarks_require_the_whole_canvas_and_scrolled_b() {
            let a = "ded4af".repeat(220);
            let b = "3261a7".repeat(220);
            let text = format!(
                "ae02-final-v1 42 736 320 f3f3f7\nA=/about B=/ focus=B scroll=B unchanged=A\n\
                                A 19 75 4 {a}\nB 367 75 9 {b}\nB 0 1 2 3 4 5 6 7\n"
            );
            assert!(Receipt::parse(&text, 41).is_none());
            let receipt = Receipt::parse(&text, 42).unwrap();
            let (w, h) = (736u32, 320u32);
            let mut frame = [247, 243, 243, 255].repeat(w as usize * h as usize);
            assert!(receipt.check(w, h, &frame).is_err());
            for (pane, color) in receipt
                .panes
                .iter()
                .zip([[175, 212, 222, 255], [167, 97, 50, 255]])
            {
                for j in 0..POINTS {
                    let i = ((pane.y + 8 + (j / COLUMNS) * 16) * w as usize
                        + pane.x
                        + 8
                        + (j % COLUMNS) * 16)
                        * 4;
                    frame[i..i + 4].copy_from_slice(&color);
                }
            }
            assert_eq!(receipt.check(w, h, &frame), Ok(()));
            // Measurement may locate the whole canvas inside native chrome;
            // it cannot substitute a clipped frame or crop the captured PNG.
            let (whole_w, whole_h) = (w + 6, h + 24);
            let mut framed = [26, 26, 26, 255].repeat(whole_w as usize * whole_h as usize);
            let row = w as usize * 4;
            for y in 0..h as usize {
                let x = ((y + 22) * whole_w as usize + 3) * 4;
                framed[x..x + row].copy_from_slice(&frame[y * row..(y + 1) * row]);
            }
            assert_eq!(receipt.check(whole_w, whole_h, &framed), Ok(()));
            assert!(receipt.check(w - 1, h, &frame).is_err());
            let b0 = ((75 + 8) * w as usize + 367 + 8) * 4;
            frame[b0..b0 + 4].copy_from_slice(&[255, 255, 255, 255]);
            assert!(receipt.check(w, h, &frame).is_err());
        }
    }
}

#[cfg(any(windows, test))]
mod toolbar_evidence {
    #[derive(Clone, Copy)]
    pub(super) struct ToolbarReceipt {
        view: [usize; 2],
        centers: [usize; 3],
        row: usize,
        radius: usize,
        secondary: u32,
        text: u32,
        held: bool,
    }

    impl ToolbarReceipt {
        pub(super) fn parse(receipt: &str, pid: u32, phase: &str) -> Option<Self> {
            let fields: Vec<_> = receipt.split_ascii_whitespace().collect();
            let [
                "toolbar-v1",
                owner,
                stage,
                width,
                height,
                back,
                forward,
                reload,
                row,
                radius,
                secondary,
                text,
            ] = fields.as_slice()
            else {
                return None;
            };
            let color = |value: &str| {
                (value.len() == 6)
                    .then(|| u32::from_str_radix(value, 16).ok())
                    .flatten()
            };
            if *stage != phase
                || !matches!(phase, "held" | "ready")
                || owner.parse::<u32>().ok()? != pid
            {
                return None;
            }
            let result = Self {
                view: [width.parse().ok()?, height.parse().ok()?],
                centers: [
                    back.parse().ok()?,
                    forward.parse().ok()?,
                    reload.parse().ok()?,
                ],
                row: row.parse().ok()?,
                radius: radius.parse().ok()?,
                secondary: color(secondary)?,
                text: color(text)?,
                held: phase == "held",
            };
            let [w, h] = result.view;
            let r = result.radius;
            ((320..=1250).contains(&w)
                && (240..=750).contains(&h)
                && (4..=24).contains(&r)
                && (r..=90).contains(&result.row)
                && result
                    .centers
                    .iter()
                    .all(|cx| (r..=200).contains(cx) && cx + r < w)
                && result
                    .centers
                    .windows(2)
                    .all(|pair| pair[1] > pair[0] + 2 * r)
                && result.secondary != result.text)
                .then_some(result)
        }

        pub(super) fn supports_frame(self, width: u32, height: u32) -> bool {
            let [w, h] = self.view;
            (w..=(w + 24).min(1280)).contains(&(width as usize))
                && (h..=(h + 56).min(800)).contains(&(height as usize))
        }

        pub(super) fn check(
            self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            if !self.supports_frame(width, height)
                || bgra.len() != width as usize * height as usize * 4
            {
                return Err("unexpected-owned-toolbar-extent-or-readback");
            }
            let (width, height) = (width as usize, height as usize);
            let [w, h] = self.view;
            let radius = self.radius;
            let tone = if self.held { self.secondary } else { self.text };
            let matches = |x: usize, y: usize, rgb: u32, tolerance: u8| {
                let offset = (y * width + x) * 4;
                let pixel = &bgra[offset..offset + 4];
                pixel[3] >= 240
                    && [0, 8, 16]
                        .into_iter()
                        .zip(pixel)
                        .all(|(shift, channel)| channel.abs_diff((rgb >> shift) as u8) <= tolerance)
            };
            // WGC includes the native caption and small frame insets. Look for
            // all three controls with one shared content offset, never crop.
            for top in 0..=height - h {
                for left in 0..=width - w {
                    let body = [(0, 0), (8, 8), (16, 16)]
                        .into_iter()
                        .all(|(dx, dy)| matches(left + w / 2 + dx, top + h / 2 + dy, 0x283c50, 8));
                    if body == self.held {
                        continue;
                    }
                    let y = top + self.row;
                    let includes_all = self.centers.iter().all(|center| {
                        let x = left + center;
                        let mut ink = 0;
                        for j in y - radius..=y + radius {
                            for i in x - radius..=x + radius {
                                if self.held && matches(i, j, self.text, 12) {
                                    return false;
                                }
                                ink += usize::from(matches(i, j, tone, 18));
                            }
                        }
                        ink >= 2
                    });
                    if includes_all {
                        return Ok(());
                    }
                }
            }
            Err("toolbar-stage-pixels-not-present")
        }
    }

    #[derive(Clone, Copy)]
    pub(super) struct PaletteReceipt {
        view: [usize; 2],
        center: usize,
        search: usize,
        first: usize,
        third: usize,
        label: usize,
        radius: usize,
        colors: [u32; 4],
        unknown: bool,
    }

    impl PaletteReceipt {
        pub(super) fn parse(receipt: &str, pid: u32, phase: &str) -> Option<Self> {
            let fields: Vec<_> = receipt.split_ascii_whitespace().collect();
            let [
                "palette-v1",
                owner,
                stage,
                w,
                h,
                center,
                search,
                first,
                third,
                label,
                radius,
                accent,
                active,
                surface,
                text,
            ] = fields.as_slice()
            else {
                return None;
            };
            let color = |hex: &str| {
                (hex.len() == 6)
                    .then(|| u32::from_str_radix(hex, 16).ok())
                    .flatten()
            };
            if *stage != phase
                || !matches!(phase, "known-back" | "known-forward" | "unknown")
                || owner.parse::<u32>().ok()? != pid
            {
                return None;
            }
            let value = Self {
                view: [w.parse().ok()?, h.parse().ok()?],
                center: center.parse().ok()?,
                search: search.parse().ok()?,
                first: first.parse().ok()?,
                third: third.parse().ok()?,
                label: label.parse().ok()?,
                radius: radius.parse().ok()?,
                colors: [
                    color(accent)?,
                    color(active)?,
                    color(surface)?,
                    color(text)?,
                ],
                unknown: phase == "unknown",
            };
            let [w, h] = value.view;
            let r = value.radius;
            ((320..=1250).contains(&w)
                && (240..=750).contains(&h)
                && (4..=20).contains(&r)
                && value.center.abs_diff(w / 2) <= 1
                && (32..=120).contains(&value.search)
                && value.first > value.search + r
                && value.third > value.first + r
                && value.third < h.saturating_sub(r)
                && (12..=w / 3).contains(&value.label)
                && value.label + 8 * r < w)
                .then_some(value)
        }

        pub(super) fn supports_frame(self, width: u32, height: u32) -> bool {
            let [w, h] = self.view;
            (w..=(w + 24).min(1280)).contains(&(width as usize))
                && (h..=(h + 56).min(800)).contains(&(height as usize))
        }

        pub(super) fn check(
            self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            if !self.supports_frame(width, height)
                || bgra.len() != width as usize * height as usize * 4
            {
                return Err("unexpected-owned-palette-extent-or-readback");
            }
            let (width, height) = (width as usize, height as usize);
            let [w, h] = self.view;
            let [accent, active, surface, text] = self.colors;
            let matches = |x: usize, y: usize, rgb: u32, tolerance: u8| {
                let pixel = &bgra[(y * width + x) * 4..][..4];
                pixel[3] >= 240
                    && [0, 8, 16]
                        .into_iter()
                        .zip(pixel)
                        .all(|(shift, channel)| channel.abs_diff((rgb >> shift) as u8) <= tolerance)
            };
            for top in 0..=height - h {
                for left in 0..=width - w {
                    let center = left + self.center;
                    let search = top + self.search;
                    if !(search - 2..=search + 2).any(|y| matches(center, y, accent, 15))
                        || !matches(center, top + self.first, active, 10)
                    {
                        continue;
                    }
                    if self.unknown {
                        let row = top + self.third;
                        let label = left + self.label;
                        let r = self.radius;
                        // The full unfiltered list keeps a visible third command.
                        let ink = (row - r..=row + r)
                            .any(|y| (label..label + 8 * r).any(|x| matches(x, y, text, 24)));
                        if !matches(center, row, surface, 10) || !ink {
                            continue;
                        }
                    }
                    return Ok(());
                }
            }
            Err("focused-palette-stage-pixels-not-present")
        }
    }

    #[derive(Clone, Copy)]
    pub(super) struct AppearanceReceipt {
        view: [usize; 2],
        band: [usize; 2],
        accent: u32,
    }

    impl AppearanceReceipt {
        pub(super) fn parse(receipt: &str, pid: u32, phase: &str) -> Option<Self> {
            let mut words = receipt.strip_suffix('\n')?.split(' ');
            if words.next()? != "appearance-v1"
                || words.next()?.parse::<u32>().ok()? != pid
                || words.next()? != phase
            {
                return None;
            }
            let mut number = || words.next()?.parse::<usize>().ok();
            let (w, h, top, bottom) = (number()?, number()?, number()?, number()?);
            let color = words.next()?;
            if words.next().is_some()
                || !(320..=1250).contains(&w)
                || !(240..=750).contains(&h)
                || bottom > h / 2
                || top.checked_add(24)? > bottom
                || !match phase {
                    "opened-standard" => top >= 24,
                    "escaped-trigger" => top == 0,
                    _ => false,
                }
                || color.len() != 6
                || !color
                    .bytes()
                    .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
            {
                return None;
            }
            Some(Self {
                view: [w, h],
                band: [top, bottom],
                accent: u32::from_str_radix(color, 16).ok()?,
            })
        }

        pub(super) fn supports_frame(self, width: u32, height: u32) -> bool {
            let [w, h] = self.view;
            (w..=(w + 24).min(1280)).contains(&(width as usize))
                && (h..=(h + 56).min(800)).contains(&(height as usize))
        }

        pub(super) fn check(
            self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            if !self.supports_frame(width, height)
                || bgra.len() != width as usize * height as usize * 4
            {
                return Err("unexpected-owned-Appearance-extent-or-readback");
            }
            let [top, bottom] = self.band;
            // Include the possible native caption inset, but only sample owned
            // toolbar or menu rows. Two separated accent strokes are required;
            // a selected row's background or dot is not a focus outline.
            let end = bottom + height as usize - self.view[1];
            let mut first = None;
            for (y, row) in bgra
                .chunks_exact(width as usize * 4)
                .enumerate()
                .take(end)
                .skip(top)
            {
                let mut run = 0;
                let stroke = row.as_chunks::<4>().0.iter().any(|pixel| {
                    let accent = pixel[3] >= 240
                        && [0, 8, 16].into_iter().zip(pixel).all(|(shift, value)| {
                            value.abs_diff((self.accent >> shift) as u8) <= 12
                        });
                    run = if accent { run + 1 } else { 0 };
                    run >= 10
                });
                if stroke {
                    if first.is_some_and(|previous| y - previous >= 14) {
                        return Ok(());
                    }
                    first.get_or_insert(y);
                }
            }
            Err("Appearance-focus-outline-not-in-owned-chrome")
        }
    }

    #[derive(Clone, Copy)]
    enum SidebarLandmark {
        Grip {
            x: usize,
            radius: usize,
        },
        Rail {
            left: bool,
            width: usize,
            row: usize,
        },
    }

    #[derive(Clone, Copy)]
    pub(super) struct SidebarWidthReceipt {
        view: [usize; 2],
        landmark: SidebarLandmark,
        accent: u32,
    }

    impl SidebarWidthReceipt {
        pub(super) fn parse(text: &str, pid: u32, phase: &str) -> Option<Self> {
            if matches!(phase, "left-rail" | "right-rail") {
                return Self::parse_rail(text, pid, phase);
            }
            let fields: Vec<_> = text.strip_suffix('\n')?.split(' ').collect();
            let [schema, owner, stage, w, h, width, x, radius, accent] = fields.as_slice() else {
                return None;
            };
            let (w, h, x, radius): (usize, usize, usize, usize) = (
                w.parse().ok()?,
                h.parse().ok()?,
                x.parse().ok()?,
                radius.parse().ok()?,
            );
            if owner.parse::<u32>().ok()? != pid
                || *stage != phase
                || !(320..=1250).contains(&w)
                || !(240..=750).contains(&h)
                || !(4..=7).contains(&radius)
                || x <= radius
                || x.checked_add(radius)? >= w
                || !match (phase, *schema, *width) {
                    ("left-resized", "sidebar-width-v1", "264")
                    | ("left-dragged", "sidebar-drag-v1", "420") => x < w / 2,
                    ("right-resized", "sidebar-width-v1", "264")
                    | ("right-dragged", "sidebar-drag-v1", "420") => x > w / 2,
                    _ => false,
                }
                || accent.len() != 6
                || !accent
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return None;
            }
            Some(Self {
                view: [w, h],
                landmark: SidebarLandmark::Grip { x, radius },
                accent: u32::from_str_radix(accent, 16).ok()?,
            })
        }

        fn parse_rail(text: &str, pid: u32, phase: &str) -> Option<Self> {
            let mut fields = text.strip_suffix('\n')?.split(' ');
            if fields.next()? != "sidebar-rail-v1"
                || fields.next()?.parse::<u32>().ok()? != pid
                || fields.next()? != phase
            {
                return None;
            }
            let mut number = || fields.next()?.parse::<usize>().ok();
            let (w, h) = (number()?, number()?);
            if number()? != 56 {
                return None;
            }
            let (width, row, page) = (number()?, number()?, number()?);
            let accent = fields.next()?;
            if fields.next().is_some()
                || !(320..=1250).contains(&w)
                || !(240..=750).contains(&h)
                || !(42..=84).contains(&width)
                || !(20..h / 2).contains(&row)
                || !(320..=1700).contains(&page)
                || (page + 56) * width > (w + 12) * 56
                || accent.len() != 6
                || !accent
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return None;
            }
            Some(Self {
                view: [w, h],
                landmark: SidebarLandmark::Rail {
                    left: phase == "left-rail",
                    width,
                    row,
                },
                accent: u32::from_str_radix(accent, 16).ok()?,
            })
        }

        pub(super) fn supports_frame(self, width: u32, height: u32) -> bool {
            let [w, h] = self.view;
            (w..=(w + 24).min(1280)).contains(&(width as usize))
                && (h..=(h + 56).min(800)).contains(&(height as usize))
        }

        pub(super) fn check(
            self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            if !self.supports_frame(width, height)
                || bgra.len() != width as usize * height as usize * 4
            {
                return Err("unexpected-owned-sidebar-width-extent");
            }
            let width = width as usize;
            let (x, radius) = match self.landmark {
                SidebarLandmark::Grip { x, radius } => (x, radius),
                SidebarLandmark::Rail {
                    left,
                    width: rail,
                    row,
                } => {
                    return self.check_rail(width, height as usize, bgra, left, rail, row);
                }
            };
            let middle = self.view[1] / 2;
            // Locate two vertical strokes inside the measured grip band. The
            // small native frame inset may move the full client, never crop it.
            let vertical = |x: usize| {
                (middle - 10..=middle + 10).all(|y| {
                    let offset = (width * y + x) * 4;
                    let pixel = &bgra[offset..offset + 4];
                    pixel[3] >= 240
                        && [0, 8, 16].into_iter().zip(pixel).all(|(shift, value)| {
                            value.abs_diff((self.accent >> shift) as u8) <= 12
                        })
                })
            };
            for left in 0..=width - self.view[0] {
                let band = x + left - radius..=x + left + radius;
                if let Some(first) = band.clone().find(|x| vertical(*x))
                    && band.rev().any(|x| x >= first + 3 && vertical(x))
                {
                    return Ok(());
                }
            }
            Err("focused-resized-sidebar-grip-not-in-owned-frame")
        }

        fn check_rail(
            self,
            width: usize,
            height: usize,
            bgra: &[u8],
            left: bool,
            rail: usize,
            row: usize,
        ) -> Result<(), &'static str> {
            let [w, h] = self.view;
            let center = rail / 2;
            let half_toggle = (2 * rail + 3) / 7; // 16 of the rail's 56 logical px
            for x0 in 0..=width - w {
                for y0 in 0..=height - h {
                    let pixel = |inward: usize, y: usize| {
                        let x = if left { inward } else { w - 1 - inward };
                        let offset = (width * (y0 + y) + x0 + x) * 4;
                        &bgra[offset..offset + 4]
                    };
                    // The light root gutter is slightly brighter than opaque
                    // sidebar chrome. Verify the transition at the measured
                    // edge, independently of the toggle outline in that rail.
                    if !(h / 2 - 3..=h / 2 + 3).all(|y| {
                        let (inside, gutter) = (pixel(rail - 3, y), pixel(rail + 1, y));
                        inside[3].min(gutter[3]) >= 240
                            && [1, 2].into_iter().all(|channel| {
                                (4..=10).contains(
                                    &(i16::from(gutter[channel]) - i16::from(inside[channel])),
                                )
                            })
                    }) {
                        continue;
                    }
                    let stroke = |around: usize| {
                        (around - 2..=around + 2).any(|x| {
                            (row - 3..=row + 3).all(|y| {
                                let sample = pixel(x, y);
                                sample[3] >= 240
                                    && [0, 8, 16].into_iter().zip(sample).all(|(shift, value)| {
                                        value.abs_diff((self.accent >> shift) as u8) <= 12
                                    })
                            })
                        })
                    };
                    if stroke(center - half_toggle) && stroke(center + half_toggle - 1) {
                        return Ok(());
                    }
                }
            }
            Err("owned-sidebar-rail-edge-or-focused-toggle-not-in-frame")
        }
    }

    #[cfg(windows)]
    #[derive(Clone, Copy)]
    pub(super) enum ChromeReceipt {
        Toolbar(ToolbarReceipt),
        Palette(PaletteReceipt),
        Appearance(AppearanceReceipt),
        SidebarWidth(SidebarWidthReceipt),
        StockSplit(
            super::stock_split_evidence::Receipt,
            super::stock_split_evidence::CaptureGeometry,
        ),
    }

    #[cfg(windows)]
    impl ChromeReceipt {
        pub(super) fn name(self) -> &'static str {
            match self {
                Self::Toolbar(_) => "startup toolbar",
                Self::Palette(_) => "palette history",
                Self::Appearance(_) => "Appearance focus",
                Self::SidebarWidth(_) => "stock sidebar width",
                Self::StockSplit(..) => "stock local split",
            }
        }

        pub(super) fn supports_frame(self, width: u32, height: u32) -> bool {
            match self {
                Self::Toolbar(receipt) => receipt.supports_frame(width, height),
                Self::Palette(receipt) => receipt.supports_frame(width, height),
                Self::Appearance(receipt) => receipt.supports_frame(width, height),
                Self::SidebarWidth(receipt) => receipt.supports_frame(width, height),
                Self::StockSplit(receipt, geometry) => {
                    receipt.supports_frame(width, height, geometry)
                }
            }
        }

        pub(super) fn check(
            self,
            width: u32,
            height: u32,
            bgra: &[u8],
        ) -> Result<(), &'static str> {
            match self {
                Self::Toolbar(receipt) => receipt.check(width, height, bgra),
                Self::Palette(receipt) => receipt.check(width, height, bgra),
                Self::Appearance(receipt) => receipt.check(width, height, bgra),
                Self::SidebarWidth(receipt) => receipt.check(width, height, bgra),
                Self::StockSplit(receipt, geometry) => {
                    receipt.b_crop(width, height, bgra, geometry).map(|_| ())
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn rail_pixels_require_the_owned_side_edge_and_real_toggle_outline() {
            for (phase, left) in [("left-rail", true), ("right-rail", false)] {
                let record = format!("sidebar-rail-v1 17 {phase} 480 320 56 56 76 408 8063c9\n");
                let receipt = SidebarWidthReceipt::parse(&record, 17, phase).unwrap();
                assert!(SidebarWidthReceipt::parse(&record, 18, phase).is_none());
                assert!(SidebarWidthReceipt::parse(&record, 17, "left-dragged").is_none());
                assert!(
                    SidebarWidthReceipt::parse(&record.replace("408", "319"), 17, phase).is_none()
                );
                let mut bytes = vec![0; 480 * 320 * 4];
                let offset = |distance: usize, y: usize| {
                    let x = if left { distance } else { 479 - distance };
                    (y * 480 + x) * 4
                };
                let mut paint = |distance, y, color: [u8; 4]| {
                    let i = offset(distance, y);
                    bytes[i..i + 4].copy_from_slice(&color);
                };
                for y in 157..=163 {
                    paint(53, y, [0xf3, 0xed, 0xed, 255]);
                    paint(57, y, [0xf7, 0xf3, 0xf3, 255]);
                }
                for y in 73..=79 {
                    paint(12, y, [0xc9, 0x63, 0x80, 255]);
                    paint(43, y, [0xc9, 0x63, 0x80, 255]);
                }
                assert!(receipt.check(480, 320, &bytes).is_ok());
                let lost = offset(43, 76);
                bytes[lost + 3] = 0;
                assert!(receipt.check(480, 320, &bytes).is_err());
            }
        }

        #[test]
        fn pointer_receipts_require_the_exact_owned_side_schema_and_width() {
            let record = "sidebar-drag-v1 17 left-dragged 960 640 420 416 5 694ab0\n";
            assert!(SidebarWidthReceipt::parse(record, 17, "left-dragged").is_some());
            assert!(SidebarWidthReceipt::parse(record, 18, "left-dragged").is_none());
            assert!(SidebarWidthReceipt::parse(record, 17, "left-resized").is_none());
            for stale in [
                record.replace("420", "264"),
                record.replace("416", "544"),
                record.replace("sidebar-drag-v1", "sidebar-width-v1"),
            ] {
                assert!(SidebarWidthReceipt::parse(&stale, 17, "left-dragged").is_none());
            }
            let right = record
                .replace("left-dragged", "right-dragged")
                .replace("416", "544");
            assert!(SidebarWidthReceipt::parse(&right, 17, "right-dragged").is_some());
        }

        #[test]
        fn sidebar_width_requires_the_owned_side_and_the_resized_grip() {
            let record = "sidebar-width-v1 17 left-resized 960 640 264 260 5 694ab0\n";
            let receipt = SidebarWidthReceipt::parse(record, 17, "left-resized").unwrap();
            assert!(SidebarWidthReceipt::parse(record, 18, "left-resized").is_none());
            assert!(SidebarWidthReceipt::parse(record, 17, "right-resized").is_none());
            assert!(
                SidebarWidthReceipt::parse(&record.replace("264", "256"), 17, "left-resized")
                    .is_none()
            );
            let (w, h) = (962, 672);
            let frame = |columns: [usize; 2]| {
                let mut pixels = [247, 243, 243, 255].repeat(w * h);
                for x in columns {
                    for y in 310..=330 {
                        let at = (y * w + x) * 4;
                        pixels[at..at + 4].copy_from_slice(&[176, 74, 105, 255]);
                    }
                }
                pixels
            };
            assert!(
                receipt
                    .check(w as u32, h as u32, &frame([249, 254]))
                    .is_err()
            );
            assert!(
                receipt
                    .check(w as u32, h as u32, &frame([258, 258]))
                    .is_err()
            );
            assert_eq!(
                receipt.check(w as u32, h as u32, &frame([258, 264])),
                Ok(())
            );
        }

        #[test]
        fn appearance_requires_the_current_phase_owner_and_two_accent_strokes() {
            let line = "appearance-v1 17 opened-standard 640 480 52 128 694ab0\n";
            let receipt = AppearanceReceipt::parse(line, 17, "opened-standard").unwrap();
            assert!(AppearanceReceipt::parse(line, 18, "opened-standard").is_none());
            assert!(AppearanceReceipt::parse(line, 17, "escaped-trigger").is_none());
            assert!(
                AppearanceReceipt::parse(&line.replace("52 128", "0 128"), 17, "opened-standard")
                    .is_none()
            );
            let (width, height) = (642, 512);
            let mut pixels = [247, 243, 243, 255].repeat(width * height);
            assert!(receipt.check(width as u32, height as u32, &pixels).is_err());
            for y in [34, 72] {
                let row = (width * y + 120) * 4;
                for pixel in pixels[row..row + 4 * 32].as_chunks_mut::<4>().0 {
                    pixel.copy_from_slice(&[176, 74, 105, 255]);
                }
            }
            // The closed toolbar's upper stroke is outside the opened panel band.
            assert!(receipt.check(width as u32, height as u32, &pixels).is_err());
            for y in [100, 136] {
                let row = (width * y + 120) * 4;
                for pixel in pixels[row..row + 4 * 32].as_chunks_mut::<4>().0 {
                    pixel.copy_from_slice(&[176, 74, 105, 255]);
                }
            }
            assert_eq!(receipt.check(width as u32, height as u32, &pixels), Ok(()));
            assert!(receipt.check(639, height as u32, &pixels).is_err());
        }

        const HELD: &str = "toolbar-v1 17 held 840 480 26 66 106 26 10 666671 25242c\n";
        const READY: &str = "toolbar-v1 17 ready 840 480 26 66 106 26 10 666671 25242c\n";

        #[test]
        fn receipt_requires_exact_owner_and_phase() {
            assert!(ToolbarReceipt::parse(HELD, 17, "held").is_some());
            assert!(ToolbarReceipt::parse(HELD, 18, "held").is_none());
            assert!(ToolbarReceipt::parse(HELD, 17, "ready").is_none());
            assert!(
                ToolbarReceipt::parse(&HELD.replace(" 26 10 ", " 26 99 "), 17, "held").is_none()
            );
        }

        #[test]
        fn palette_receipts_require_actual_focus_selection_and_unknown_list_ink() {
            let line =
                "palette-v1 17 unknown 640 480 320 70 131 223 28 10 8063c9 e8e1fa fdfdff 25242c\n";
            let palette = PaletteReceipt::parse(line, 17, "unknown").unwrap();
            assert!(PaletteReceipt::parse(line, 18, "unknown").is_none());
            assert!(PaletteReceipt::parse(line, 17, "known-back").is_none());
            let known =
                PaletteReceipt::parse(&line.replace("unknown", "known-back"), 17, "known-back")
                    .unwrap();
            let mut pixels = vec![255; 640 * 480 * 4];
            let set = |data: &mut [u8], x: usize, y: usize, rgb: u32| {
                let at = (y * 640 + x) * 4;
                data[at..at + 4].copy_from_slice(&[
                    rgb as u8,
                    (rgb >> 8) as u8,
                    (rgb >> 16) as u8,
                    255,
                ]);
            };
            assert!(palette.check(640, 480, &pixels).is_err());
            set(&mut pixels, 320, 70, 0x8063c9);
            set(&mut pixels, 320, 131, 0xe8e1fa);
            assert!(known.check(640, 480, &pixels).is_ok());
            assert!(palette.check(640, 480, &pixels).is_err());
            set(&mut pixels, 320, 223, 0xfdfdff);
            set(&mut pixels, 46, 221, 0x25242c);
            assert!(palette.check(640, 480, &pixels).is_ok());
            #[cfg(windows)]
            {
                let dispatch = ChromeReceipt::Palette(palette);
                assert_eq!(dispatch.name(), "palette history");
                assert!(dispatch.supports_frame(640, 480));
                assert!(dispatch.check(640, 480, &pixels).is_ok());
                let old = ChromeReceipt::Toolbar(ToolbarReceipt::parse(HELD, 17, "held").unwrap());
                assert_eq!(old.name(), "startup toolbar");
            }
        }

        #[test]
        fn both_phases_require_three_buttons_and_the_expected_body() {
            let held = ToolbarReceipt::parse(HELD, 17, "held").unwrap();
            let ready = ToolbarReceipt::parse(READY, 17, "ready").unwrap();
            let mut data = vec![255; 842 * 502 * 4];
            let set = |data: &mut [u8], x: usize, y: usize, color: [u8; 4]| {
                let start = (y * 842 + x) * 4;
                data[start..start + 4].copy_from_slice(&color);
            };
            for x in [27, 67, 107] {
                for y in [48, 49] {
                    set(&mut data, x, y, [0x71, 0x66, 0x66, 255]);
                }
            }
            assert_eq!(held.check(842, 502, &data), Ok(()));
            assert!(ready.check(842, 502, &data).is_err());
            for x in [27, 67, 107] {
                for y in [48, 49] {
                    set(&mut data, x, y, [0x2c, 0x24, 0x25, 255]);
                }
            }
            // An actual window image is never fabricated by this in-memory validator test.
            assert!(ready.check(842, 502, &data).is_err());
            for y in 240..282 {
                for x in 405..444 {
                    set(&mut data, x, y, [0x50, 0x3c, 0x28, 255]);
                }
            }
            assert_eq!(ready.check(842, 502, &data), Ok(()));
            assert!(held.check(842, 502, &data).is_err());
        }
    }
}

#[cfg(windows)]
mod wgc {
    use super::{
        evidence::{self, Extent},
        split_evidence::Receipt,
        stock_split_evidence::CaptureGeometry,
        toolbar_evidence::{
            AppearanceReceipt, ChromeReceipt, PaletteReceipt, SidebarWidthReceipt, ToolbarReceipt,
        },
    };
    use std::{
        env,
        fs::{self, OpenOptions},
        io::{Read, Write},
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };
    use windows_capture::{
        capture::{Context, GraphicsCaptureApiHandler},
        encoder::ImageEncoder,
        frame::{Frame, ImageFormat},
        graphics_capture_api::InternalCaptureControl,
        settings::{
            ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
            MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
        },
        window::Window,
    };

    struct OwnedWindow {
        window: Window,
        pid: u32,
        extent: Option<Extent>,
        split: Option<Receipt>,
        toolbar: Option<ChromeReceipt>,
        output: PathBuf,
        written: Arc<AtomicBool>,
    }

    impl OwnedWindow {
        fn name(&self) -> &'static str {
            if let Some(chrome) = self.toolbar {
                chrome.name()
            } else if self.split.is_some() {
                "split"
            } else {
                "sidebar"
            }
        }

        fn verify(&self) -> Result<(), &'static str> {
            if self.window.process_id().ok() != Some(self.pid) || !self.window.is_valid() {
                return Err("exact-hwnd-ownership-or-visibility-changed");
            }
            Ok(())
        }
    }

    struct Capture {
        target: OwnedWindow,
        last_rejected: Option<&'static str>,
        saw_frame: bool,
    }

    impl GraphicsCaptureApiHandler for Capture {
        type Flags = OwnedWindow;
        type Error = &'static str;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            // Called just before the dependency's exact HWND CreateForWindow.
            ctx.flags.verify()?;
            eprintln!(
                "Aether {} WGC phase=CreateForWindow-and-session",
                ctx.flags.name()
            );
            Ok(Self {
                target: ctx.flags,
                last_rejected: None,
                saw_frame: false,
            })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            self.target.verify()?;
            if self.target.written.load(Ordering::Acquire) {
                control.stop();
                return Ok(());
            }
            let (width, height) = (frame.width(), frame.height());
            if !self.saw_frame {
                eprintln!(
                    "Aether {} WGC phase=full-frame-d3d11-readback",
                    self.target.name()
                );
                self.saw_frame = true;
            }
            if let Some(extent) = self.target.extent {
                if (width, height) != (extent.width, extent.height) {
                    eprintln!(
                        "Aether sidebar WGC observed frame={width}x{height} expected={}x{}",
                        extent.width, extent.height
                    );
                    return Err("frame-extent-differs-from-current-dwm-window");
                }
            } else if let Some(toolbar) = self.target.toolbar {
                if !toolbar.supports_frame(width, height) {
                    return Err("frame-extent-differs-from-current-toolbar-window");
                }
            } else if !self
                .target
                .split
                .as_ref()
                .expect("split profile")
                .supports_frame(width, height)
            {
                return Err("frame-extent-differs-from-current-split-canvas");
            }
            let mut buffer = frame.buffer().map_err(|_| "d3d11-readback-failed")?;
            let bgra = buffer
                .as_nopadding_buffer()
                .map_err(|_| "readback-row-packing-failed")?;
            self.target.verify()?;
            let verified = if let Some(extent) = self.target.extent {
                evidence::check(extent, bgra)
            } else if let Some(toolbar) = self.target.toolbar {
                toolbar.check(width, height, bgra)
            } else {
                self.target
                    .split
                    .as_ref()
                    .expect("split profile")
                    .check(width, height, bgra)
            };
            if let Err(reason) = verified {
                if self.last_rejected != Some(reason) {
                    eprintln!(
                        "Aether {} WGC awaiting authentic pixels: {reason}",
                        self.target.name()
                    );
                    self.last_rejected = Some(reason);
                }
                return Ok(());
            }
            eprintln!(
                "Aether {} WGC phase=encode-validated-full-window",
                self.target.name()
            );
            let png = ImageEncoder::new(ImageFormat::Png, ColorFormat::Bgra8)
                .encode(bgra, width, height)
                .map_err(|_| "encode-full-window-png-failed")?;
            self.target.verify()?;
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&self.target.output)
                .and_then(|mut file| file.write_all(&png))
                .map_err(|_| "write-private-png-failed")?;
            if let Some(ChromeReceipt::StockSplit(receipt, geometry)) = self.target.toolbar {
                let crop = receipt.b_crop(width, height, bgra, geometry)?;
                // Only the owning runner compares these bounded bytes; never
                // upload them as a separate artifact or read a desktop region.
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(self.target.output.with_extension("bgra"))
                    .and_then(|mut file| file.write_all(&crop))
                    .map_err(|_| "write-private-stock-B-crop-failed")?;
            }
            self.target.written.store(true, Ordering::Release);
            eprintln!(
                "Aether {} WGC phase=close-capture-session",
                self.target.name()
            );
            control.stop();
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            if self.target.written.load(Ordering::Acquire) {
                Ok(())
            } else {
                Err("owned-window-closed-before-verified-frame")
            }
        }
    }

    enum ChromeMode {
        Toolbar,
        Palette,
        Appearance,
        SidebarWidth,
        StockSplit(CaptureGeometry),
    }

    pub(super) fn run() -> Result<(), String> {
        if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || env::var("RUNNER_OS").as_deref() != Ok("Windows")
        {
            return Err("capture-is-hosted-windows-ci-only".into());
        }
        let args: Vec<_> = env::args().skip(1).collect();
        let (pid, hwnd, extent, chrome_phase) = match args.as_slice() {
            [pid, hwnd, width, height, dpi] => {
                let extent = Extent {
                    width: width.parse().map_err(|_| "invalid-dwm-width")?,
                    height: height.parse().map_err(|_| "invalid-dwm-height")?,
                    dpi: dpi.parse().map_err(|_| "invalid-window-dpi")?,
                };
                if !extent.allowed() {
                    return Err("unexpected-stock-window-extent-or-dpi".into());
                }
                (pid, hwnd, Some(extent), None)
            }
            [mode, pid, hwnd] if mode == "--split-preview" => (pid, hwnd, None, None),
            [mode, pid, hwnd, phase, width, height, client_x, client_y]
                if mode == "--stock-local-split"
                    && matches!(phase.as_str(), "stock-before" | "stock-after") =>
            {
                let geometry = CaptureGeometry {
                    extent: [
                        width.parse().map_err(|_| "invalid-stock-dwm-width")?,
                        height.parse().map_err(|_| "invalid-stock-dwm-height")?,
                    ],
                    client_origin: [
                        client_x.parse().map_err(|_| "invalid-stock-client-x")?,
                        client_y.parse().map_err(|_| "invalid-stock-client-y")?,
                    ],
                };
                (
                    pid,
                    hwnd,
                    None,
                    Some((ChromeMode::StockSplit(geometry), phase.as_str())),
                )
            }
            [mode, pid, hwnd, phase]
                if mode == "--toolbar-startup" && matches!(phase.as_str(), "held" | "ready") =>
            {
                (pid, hwnd, None, Some((ChromeMode::Toolbar, phase.as_str())))
            }
            [mode, pid, hwnd, phase]
                if mode == "--palette-history"
                    && matches!(phase.as_str(), "known-back" | "known-forward" | "unknown") =>
            {
                (pid, hwnd, None, Some((ChromeMode::Palette, phase.as_str())))
            }
            [mode, pid, hwnd, phase]
                if mode == "--appearance-focus"
                    && matches!(phase.as_str(), "opened-standard" | "escaped-trigger") =>
            {
                (
                    pid,
                    hwnd,
                    None,
                    Some((ChromeMode::Appearance, phase.as_str())),
                )
            }
            [mode, pid, hwnd, phase]
                if mode == "--sidebar-width"
                    && matches!(
                        phase.as_str(),
                        "left-resized"
                            | "right-resized"
                            | "left-dragged"
                            | "right-dragged"
                            | "left-rail"
                            | "right-rail"
                    ) =>
            {
                (
                    pid,
                    hwnd,
                    None,
                    Some((ChromeMode::SidebarWidth, phase.as_str())),
                )
            }
            _ => {
                return Err("expected an explicit owned capture profile and exact PID/HWND".into());
            }
        };
        let pid = pid
            .parse::<u32>()
            .ok()
            .filter(|&n| n != 0)
            .ok_or("invalid-own-pid")?;
        let hwnd = usize::from_str_radix(hwnd, 16)
            .ok()
            .filter(|&n| n != 0)
            .ok_or("invalid-own-hwnd")?;
        let temp = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing-runner-temp")?);
        let (output, split, toolbar) = if extent.is_some() {
            (temp.join("aether-sidebar-wgc.pending.png"), None, None)
        } else if let Some((mode, phase)) = chrome_phase {
            if env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted") {
                return Err("toolbar-capture-requires-github-hosted-windows".into());
            }
            let variable = match mode {
                ChromeMode::Palette => "AETHER_PALETTE_CAPTURE_DIR",
                ChromeMode::Toolbar => "AETHER_STARTUP_CAPTURE_DIR",
                ChromeMode::Appearance => "AETHER_APPEARANCE_CAPTURE_DIR",
                ChromeMode::SidebarWidth => "AETHER_SIDEBAR_WIDTH_CAPTURE_DIR",
                ChromeMode::StockSplit(_) => "AETHER_STOCK_AE02_PROOF_DIR",
            };
            let dir = PathBuf::from(env::var_os(variable).ok_or("missing-chrome-evidence-dir")?)
                .canonicalize()
                .map_err(|_| "invalid-toolbar-evidence-dir")?;
            let temp = temp.canonicalize().map_err(|_| "missing-runner-temp")?;
            if dir == temp || !dir.starts_with(&temp) {
                return Err("toolbar-evidence-dir-is-not-private".into());
            }
            let receipt = dir.join(format!("{phase}.ready"));
            let info = fs::symlink_metadata(&receipt).map_err(|_| "missing-toolbar-receipt")?;
            if !info.is_file() || !(1..=160).contains(&info.len()) {
                return Err("invalid-toolbar-receipt".into());
            }
            let mut text = String::new();
            fs::File::open(receipt)
                .and_then(|file| file.take(161).read_to_string(&mut text))
                .map_err(|_| "read-toolbar-receipt-failed")?;
            let receipt = match mode {
                ChromeMode::Palette => {
                    PaletteReceipt::parse(&text, pid, phase).map(ChromeReceipt::Palette)
                }
                ChromeMode::Toolbar => {
                    ToolbarReceipt::parse(&text, pid, phase).map(ChromeReceipt::Toolbar)
                }
                ChromeMode::Appearance => {
                    AppearanceReceipt::parse(&text, pid, phase).map(ChromeReceipt::Appearance)
                }
                ChromeMode::SidebarWidth => {
                    SidebarWidthReceipt::parse(&text, pid, phase).map(ChromeReceipt::SidebarWidth)
                }
                ChromeMode::StockSplit(geometry) => {
                    let [w, h] = geometry.extent;
                    super::stock_split_evidence::Receipt::parse(&text, pid, phase)
                        .filter(|receipt| receipt.supports_frame(w, h, geometry))
                        .map(|receipt| ChromeReceipt::StockSplit(receipt, geometry))
                }
            };
            (
                dir.join(format!("{phase}.png")),
                None,
                Some(receipt.ok_or("chrome-receipt-mismatches-owned-phase")?),
            )
        } else {
            let dir = PathBuf::from(
                env::var_os("AETHER_AE02_CAPTURE_DIR")
                    .ok_or("missing-owned-split-evidence-directory")?,
            )
            .canonicalize()
            .map_err(|_| "invalid-owned-split-evidence-directory")?;
            let temp = temp.canonicalize().map_err(|_| "missing-runner-temp")?;
            if dir == temp || !dir.starts_with(&temp) {
                return Err("split-evidence-directory-is-not-private".into());
            }
            let receipt = dir.join("split.receipt");
            let info = fs::symlink_metadata(&receipt).map_err(|_| "missing-owned-split-receipt")?;
            if !info.is_file() || !(1..=4096).contains(&info.len()) {
                return Err("invalid-owned-split-receipt".into());
            }
            let mut text = String::new();
            fs::File::open(receipt)
                .and_then(|file| file.take(4097).read_to_string(&mut text))
                .map_err(|_| "read-owned-split-receipt-failed")?;
            (
                dir.join("ae02-final-split.png"),
                Some(
                    Receipt::parse(&text, pid)
                        .ok_or("owned-split-receipt-does-not-match-final-state")?,
                ),
                None,
            )
        };
        if !output.is_absolute() || output.try_exists().unwrap_or(true) {
            return Err("private-png-path-is-not-new".into());
        }
        let target = OwnedWindow {
            window: Window::from_raw_hwnd(hwnd as *mut std::ffi::c_void),
            pid,
            extent,
            split,
            toolbar,
            output,
            written: Arc::new(AtomicBool::new(false)),
        };
        target.verify()?;
        let written = target.written.clone();
        let capture_name = target.name();
        let settings = Settings::new(
            target.window,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Exclude,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            target,
        );
        // The pinned implementation uses D3D_DRIVER_TYPE_HARDWARE only. The
        // owning PowerShell launcher bounds the worker even if WinRT stalls.
        eprintln!("Aether {capture_name} WGC phase=winrt-and-hardware-d3d11");
        Capture::start(settings).map_err(|error| format!("{error:?}"))?;
        if !written.load(Ordering::Acquire) {
            return Err("capture-ended-without-an-authentic-frame".into());
        }
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = wgc::run() {
        let profile = if std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--split-preview")
        {
            "split"
        } else {
            "sidebar"
        };
        eprintln!("Aether {profile} WGC BLOCKED: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Aether sidebar WGC is only used on hosted Windows");
    std::process::exit(1);
}
