//! CI-only Windows Graphics Capture of the literal stock sidebar window.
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

#[cfg(windows)]
mod wgc {
    use super::evidence::{self, Extent};
    use std::{
        env,
        fs::OpenOptions,
        io::Write,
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
        extent: Extent,
        output: PathBuf,
        written: Arc<AtomicBool>,
    }

    impl OwnedWindow {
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
            eprintln!("Aether sidebar WGC phase=CreateForWindow-and-session");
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
            let extent = self.target.extent;
            if !self.saw_frame {
                eprintln!("Aether sidebar WGC phase=full-frame-d3d11-readback");
                self.saw_frame = true;
            }
            if (frame.width(), frame.height()) != (extent.width, extent.height) {
                eprintln!(
                    "Aether sidebar WGC observed frame={}x{} expected={}x{}",
                    frame.width(),
                    frame.height(),
                    extent.width,
                    extent.height
                );
                return Err("frame-extent-differs-from-current-dwm-window");
            }
            let mut buffer = frame.buffer().map_err(|_| "d3d11-readback-failed")?;
            let bgra = buffer
                .as_nopadding_buffer()
                .map_err(|_| "readback-row-packing-failed")?;
            self.target.verify()?;
            if let Err(reason) = evidence::check(extent, bgra) {
                if self.last_rejected != Some(reason) {
                    eprintln!("Aether sidebar WGC awaiting authentic pixels: {reason}");
                    self.last_rejected = Some(reason);
                }
                return Ok(());
            }
            eprintln!("Aether sidebar WGC phase=encode-validated-full-window");
            let png = ImageEncoder::new(ImageFormat::Png, ColorFormat::Bgra8)
                .encode(bgra, extent.width, extent.height)
                .map_err(|_| "encode-full-window-png-failed")?;
            self.target.verify()?;
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&self.target.output)
                .and_then(|mut file| file.write_all(&png))
                .map_err(|_| "write-private-png-failed")?;
            self.target.written.store(true, Ordering::Release);
            eprintln!("Aether sidebar WGC phase=close-capture-session");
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
        let [pid, hwnd, width, height, dpi] = args.as_slice() else {
            return Err("expected-owned-pid-hwnd-and-dwm-extent".into());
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
        let extent = Extent {
            width: width.parse().map_err(|_| "invalid-dwm-width")?,
            height: height.parse().map_err(|_| "invalid-dwm-height")?,
            dpi: dpi.parse().map_err(|_| "invalid-window-dpi")?,
        };
        if !extent.allowed() {
            return Err("unexpected-stock-window-extent-or-dpi".into());
        }
        let output = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing-runner-temp")?)
            .join("aether-sidebar-wgc.pending.png");
        if !output.is_absolute() || output.try_exists().unwrap_or(true) {
            return Err("private-png-path-is-not-new".into());
        }
        let target = OwnedWindow {
            window: Window::from_raw_hwnd(hwnd as *mut std::ffi::c_void),
            pid,
            extent,
            output,
            written: Arc::new(AtomicBool::new(false)),
        };
        target.verify()?;
        let written = target.written.clone();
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
        eprintln!("Aether sidebar WGC phase=winrt-and-hardware-d3d11");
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
        eprintln!("Aether sidebar WGC BLOCKED: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Aether sidebar WGC is only used on hosted Windows");
    std::process::exit(1);
}
