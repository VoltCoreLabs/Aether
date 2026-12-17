//! CI-only Windows Graphics Capture of the literal stock sidebar or checked split demo.
//! The launcher owns the process and supplies its exact HWND. No target lookup.
#![forbid(unsafe_code)]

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

#[cfg(windows)]
mod wgc {
    use super::{
        evidence::{self, Extent},
        split_evidence::Receipt,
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
        output: PathBuf,
        written: Arc<AtomicBool>,
    }

    impl OwnedWindow {
        fn name(&self) -> &'static str {
            if self.split.is_some() {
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

    pub(super) fn run() -> Result<(), String> {
        if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || env::var("RUNNER_OS").as_deref() != Ok("Windows")
        {
            return Err("capture-is-hosted-windows-ci-only".into());
        }
        let args: Vec<_> = env::args().skip(1).collect();
        let (pid, hwnd, extent) = match args.as_slice() {
            [pid, hwnd, width, height, dpi] => {
                let extent = Extent {
                    width: width.parse().map_err(|_| "invalid-dwm-width")?,
                    height: height.parse().map_err(|_| "invalid-dwm-height")?,
                    dpi: dpi.parse().map_err(|_| "invalid-window-dpi")?,
                };
                if !extent.allowed() {
                    return Err("unexpected-stock-window-extent-or-dpi".into());
                }
                (pid, hwnd, Some(extent))
            }
            [mode, pid, hwnd] if mode == "--split-preview" => (pid, hwnd, None),
            _ => return Err("expected-owned-pid-hwnd-and-dwm-extent-or-explicit-split".into()),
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
        let (output, split) = if extent.is_some() {
            (temp.join("aether-sidebar-wgc.pending.png"), None)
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
