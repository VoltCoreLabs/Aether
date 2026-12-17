//! Small, private receipt for measuring the real window captured by CI.
use super::{HEIGHT, LocalPage, RunMode, SESSION, SLOTS, Slot, SplitWindow, WIDTH, index, surface};
use gpui::{Bounds, Pixels, Window, WindowAppearance};
use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(18);
type Grid = Vec<Option<[u8; 3]>>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Geometry {
    width: u32,
    height: u32,
    panes: [(u32, u32); 2],
}

struct Ready {
    started: Instant,
    state: (u64, u64, u64),
    geometry: Geometry,
}

pub(super) struct Capture {
    directory: PathBuf,
    before_b: Option<Grid>,
    ready: Option<Ready>,
}

impl Capture {
    pub(super) fn from_ci(mode: RunMode) -> io::Result<Option<Self>> {
        let Some(directory) = env::var_os("AETHER_AE02_CAPTURE_DIR") else {
            return Ok(None);
        };
        let invalid = || io::Error::other("AE02 capture requires a fresh owned CI directory");
        if mode != RunMode::Check
            || env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || !matches!(env::var("RUNNER_OS").as_deref(), Ok("Linux" | "Windows"))
        {
            return Err(invalid());
        }
        let directory = PathBuf::from(directory).canonicalize()?;
        let temp = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or_else(invalid)?).canonicalize()?;
        if directory == temp
            || !directory.starts_with(temp)
            || !directory.is_dir()
            || ["split.receipt", "split.receipt.pending", "split.ack"]
                .into_iter()
                .any(|name| fs::symlink_metadata(directory.join(name)).is_ok())
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            directory,
            before_b: None,
            ready: None,
        }))
    }

    pub(super) fn before_scroll(&mut self, page: &SplitWindow) {
        // Missing capture witnesses must not interrupt the existing scroll.
        // Only the added proof stage may reject them after the live check.
        self.before_b = image_bytes(page, Slot::B).and_then(grid).ok();
    }

    pub(super) fn publish(&mut self, page: &SplitWindow, window: &Window) -> io::Result<()> {
        if self.ready.is_some() {
            return Err(io::Error::other("AE02 capture was already armed"));
        }
        let state = exact_state(page, window)?;
        let geometry = canvas_geometry(page, window)?;
        let Geometry {
            width,
            height,
            panes: [a, b],
        } = geometry;
        let before = self
            .before_b
            .take()
            .ok_or_else(|| io::Error::other("no exact pre-scroll B evidence"))?;
        let a_grid = grid(image_bytes(page, Slot::A)?)?;
        let b_grid = grid(image_bytes(page, Slot::B)?)?;
        let witnesses: Vec<_> = b_grid
            .iter()
            .zip(&before)
            .enumerate()
            .filter_map(|(i, (&new, &old))| distinct(new, old).then_some(i))
            .take(20)
            .collect();
        if witnesses.len() < 8
            || a_grid
                .iter()
                .zip(&b_grid)
                .filter(|&(&a, &b)| distinct(a, b))
                .count()
                < 8
        {
            return Err(io::Error::other(
                "no stable distinguishing AE02 capture landmarks",
            ));
        }

        let colors = aether::theme::Theme::System.palette(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let [aseq, bseq] = SLOTS.map(|slot| {
            page.panes[index(slot)]
                .as_ref()
                .expect("checked pane")
                .key
                .tag
                .sequence
                .get()
        });
        let mut receipt = format!(
            "ae02-final-v1 {} {width} {height} {:06x}\nA=/about B=/ focus=B scroll=B unchanged=A\n",
            std::process::id(),
            colors.window,
        );
        for (label, (x, y), seq, samples) in [('A', a, aseq, a_grid), ('B', b, bseq, b_grid)] {
            write!(receipt, "{label} {x} {y} {seq} ").expect("string write");
            for sample in samples {
                if let Some([r, g, b]) = sample {
                    write!(receipt, "{r:02x}{g:02x}{b:02x}").expect("string write");
                } else {
                    receipt.push_str("------");
                }
            }
            receipt.push('\n');
        }
        receipt.push('B');
        for index in witnesses {
            write!(receipt, " {index}").expect("string write");
        }
        receipt.push('\n');

        let pending = self.directory.join("split.receipt.pending");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?
            .write_all(receipt.as_bytes())?;
        fs::rename(pending, self.directory.join("split.receipt"))?;
        self.ready = Some(Ready {
            started: Instant::now(),
            state,
            geometry,
        });
        println!(
            "Aether AE02 GPUI check: owned final panes offered for capture, not a present fence"
        );
        Ok(())
    }

    pub(super) fn acknowledged(
        &self,
        page: &SplitWindow,
        window: &Window,
    ) -> io::Result<Option<Duration>> {
        let ready = self
            .ready
            .as_ref()
            .ok_or_else(|| io::Error::other("AE02 capture not armed"))?;
        let elapsed = ready.started.elapsed();
        if elapsed >= LIMIT {
            return Err(io::Error::other(
                "AE02 owned full PNG acknowledgement deadline",
            ));
        }
        if exact_state(page, window)? != ready.state
            || canvas_geometry(page, window)? != ready.geometry
        {
            return Err(io::Error::other(
                "AE02 panes, geometry or exact B focus changed during evidence capture",
            ));
        }
        let ack = self.directory.join("split.ack");
        let meta = match fs::symlink_metadata(&ack) {
            Ok(meta) if meta.is_file() && meta.len() == 9 => meta,
            Ok(_) => return Err(io::Error::other("invalid AE02 capture acknowledgement")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        fs::File::open(ack)?
            .take(meta.len() + 1)
            .read_to_end(&mut bytes)?;
        if bytes != b"captured\n" {
            return Err(io::Error::other("invalid AE02 capture acknowledgement"));
        }
        Ok(Some(elapsed))
    }
}

fn canvas_geometry(page: &SplitWindow, window: &Window) -> io::Result<Geometry> {
    if !window.is_visible() || window.scale_factor() != 1. {
        return Err(io::Error::other(
            "AE02 capture expected its own visible fixed 1x window",
        ));
    }
    let canvas = window.viewport_size();
    let (width, height) = (pixel(canvas.width)?, pixel(canvas.height)?);
    if !(700..=780).contains(&width) || !(270..=350).contains(&height) {
        return Err(io::Error::other(
            "AE02 capture viewport differs from the fixed demo",
        ));
    }
    let [a, b] = SLOTS.map(|slot| {
        let rect = page.hits.views[index(slot)]
            .get()
            .ok_or_else(|| io::Error::other("missing exact viewport for AE02 capture"))?;
        pane_origin(rect, width, height)
    });
    let (a, b) = (a?, b?);
    if a.0 + WIDTH >= b.0 || a.1 != b.1 {
        return Err(io::Error::other(
            "AE02 capture viewports overlap or are out of layout",
        ));
    }
    Ok(Geometry {
        width,
        height,
        panes: [a, b],
    })
}

fn pixel(value: Pixels) -> io::Result<u32> {
    let value = f32::from(value);
    if value.is_finite() && (0. ..=2048.).contains(&value) {
        Ok(value.round() as u32)
    } else {
        Err(io::Error::other("AE02 capture geometry is out of bounds"))
    }
}

fn pane_origin(rect: Bounds<Pixels>, width: u32, height: u32) -> io::Result<(u32, u32)> {
    let (x, y) = (pixel(rect.origin.x)?, pixel(rect.origin.y)?);
    if (pixel(rect.size.width)?, pixel(rect.size.height)?) != (WIDTH, HEIGHT)
        || x < 8
        || y < 8
        || x + WIDTH + 8 >= width
        || y + HEIGHT + 8 >= height
    {
        return Err(io::Error::other(
            "AE02 capture pane is outside the visible canvas",
        ));
    }
    Ok((x, y))
}

fn exact_state(page: &SplitWindow, window: &Window) -> io::Result<(u64, u64, u64)> {
    let wrong =
        || io::Error::other("AE02 capture requires exact A=/about, B=/ and confirmed B focus");
    if !window.is_window_active()
        || page.state.pages != [Some(LocalPage::About), Some(LocalPage::Start)]
        || !page.routes.matches(Slot::B)
        || !page.focus[index(Slot::B)].is_focused(window)
        || page.routes.displayed != page.routes.request
    {
        return Err(wrong());
    }
    let evidence = |slot| {
        page.panes[index(slot)]
            .as_ref()
            .filter(|p| p.key.session == SESSION && p.key.tag.surface == surface(slot))
            .and_then(|p| p.evidence)
    };
    let a = evidence(Slot::A)
        .filter(|p| p.painted && p.about)
        .ok_or_else(wrong)?;
    let b = evidence(Slot::B)
        .filter(|p| p.painted && !p.about)
        .ok_or_else(wrong)?;
    let focus = page.routes.request.ok_or_else(wrong)?.generation.get();
    Ok((a.signature, b.signature, focus))
}

fn image_bytes(page: &SplitWindow, slot: Slot) -> io::Result<&[u8]> {
    page.panes[index(slot)]
        .as_ref()
        .and_then(|pane| pane.image.as_bytes(0))
        .ok_or_else(|| io::Error::other("missing current installed AE02 image"))
}

fn distinct(a: Option<[u8; 3]>, b: Option<[u8; 3]>) -> bool {
    a.zip(b)
        .is_some_and(|(a, b)| a.into_iter().zip(b).any(|(x, y)| x.abs_diff(y) > 24))
}

fn grid(bgra: &[u8]) -> io::Result<Grid> {
    if bgra.len() != WIDTH as usize * HEIGHT as usize * 4 {
        return Err(io::Error::other("invalid installed AE02 image extent"));
    }
    let rgba = |x, y| {
        let i: usize = (y * WIDTH as usize + x) * 4;
        [bgra[i + 2], bgra[i + 1], bgra[i], bgra[i + 3]]
    };
    let mut samples = Vec::with_capacity(220);
    for y in (8..176).step_by(16) {
        for x in (8..320).step_by(16) {
            let [r, g, b, alpha] = rgba(x, y);
            // Reject mixed texels so subpixel placement cannot shift text ink
            // into or out of a witness point. Nothing is written as an image.
            let uniform = alpha >= 250
                && (y - 1..=y + 1).all(|j| {
                    (x - 1..=x + 1).all(|i| {
                        rgba(i, j)
                            .into_iter()
                            .zip([r, g, b, alpha])
                            .all(|(p, q)| p.abs_diff(q) <= 3)
                    })
                });
            samples.push(uniform.then_some([r, g, b]));
        }
    }
    if samples.iter().flatten().count() < 100
        || samples.iter().flatten().all(|rgb| {
            !samples
                .iter()
                .flatten()
                .any(|other| distinct(Some(*rgb), Some(*other)))
        })
    {
        return Err(io::Error::other(
            "insufficient stable colored landmarks across AE02 pane",
        ));
    }
    Ok(samples)
}
