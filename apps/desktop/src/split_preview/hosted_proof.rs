//! Private hosted instrumentation for the literal stock preview command.
use super::{LocalPage, Preview, Slot, proof_frame};
use gpui::{
    App, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, TouchPhase, WeakEntity, Window, point, px,
};
use proof_frame::{Phase, Receipt};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(75);
const ACK_LIMIT: Duration = Duration::from_secs(14);
const ACK: &[u8] = b"captured\n";

#[derive(Clone, Copy)]
enum Stage {
    Pair,
    Before(Receipt, Instant),
    Focus(u64),
    Scrolled(u64, u64),
    About(Receipt),
    After(Receipt, Instant),
}

enum Wheel {
    NotNeeded,
    SentAndObserved(u64),
}

#[derive(Clone)]
pub(super) struct Proof {
    dir: PathBuf,
    began: Instant,
    stage: Stage,
}

enum Action {
    FocusA,
    ScrollA(Point<Pixels>),
    ClickA(Point<Pixels>),
    Complete,
}

impl Proof {
    pub(super) fn from_environment() -> io::Result<Option<Self>> {
        let Some(dir) = env::var_os("AETHER_STOCK_AE02_PROOF_DIR") else {
            return Ok(None);
        };
        let invalid = || io::Error::other("stock AE02 proof needs a fresh hosted runner directory");
        if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
            || !matches!(env::var("RUNNER_OS").as_deref(), Ok("Linux" | "Windows"))
        {
            return Err(invalid());
        }
        let requested = PathBuf::from(dir);
        if fs::symlink_metadata(&requested)?.file_type().is_symlink() {
            return Err(invalid());
        }
        let dir = requested.canonicalize()?;
        let temp = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or_else(invalid)?).canonicalize()?;
        if dir == temp
            || !dir.starts_with(&temp)
            || !dir.is_dir()
            || dir.read_dir()?.next().is_some()
        {
            return Err(invalid());
        }
        let began = Instant::now();
        mark_phase(&dir, "phase-pair")?;
        Ok(Some(Self {
            dir,
            began,
            stage: Stage::Pair,
        }))
    }

    fn stop_requested(&self) -> io::Result<bool> {
        match fs::symlink_metadata(self.dir.join("stop.request")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Ok(entry) if entry.is_dir() && !entry.file_type().is_symlink() => Ok(true),
            Ok(_) => Err(io::Error::other("invalid stock AE02 stop request")),
            Err(error) => Err(error),
        }
    }

    pub(super) fn schedule(self, page: WeakEntity<Preview>, window: &Window) {
        window.on_next_frame(move |window, cx| self.advance(page, window, cx));
    }

    fn advance(mut self, weak: WeakEntity<Preview>, window: &mut Window, cx: &mut App) {
        let Some(preview) = weak.upgrade() else {
            return;
        };
        let page = preview.read(cx);
        let stop = page.stop.clone();
        let next = self.stop_requested().and_then(|requested| {
            if requested {
                Err(io::Error::other(
                    "owned stock AE02 observer requested close",
                ))
            } else if self.began.elapsed() >= LIMIT || stop.life.failed.get() {
                Err(io::Error::other(
                    "owned stock AE02 proof deadline or stream failure",
                ))
            } else {
                self.next(page, window)
            }
        });
        match next {
            Ok(Some(Action::FocusA)) => {
                preview.update(cx, |page, cx| {
                    window.focus(&page.focus[0], cx);
                    page.sync_focus(window, cx);
                });
            }
            Ok(Some(Action::ScrollA(position))) => {
                stop.life.proof_wheel_queued.set(Some(false));
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.), px(-420.))),
                        touch_phase: TouchPhase::Moved,
                        modifiers: Modifiers::default(),
                        source: gpui::ScrollSource::Pointer,
                    }),
                    cx,
                );
                if stop.life.proof_wheel_queued.take() != Some(true) {
                    eprintln!("Owned stock AE02 capture: GPUI wheel was not queued for A");
                    stop.fail();
                    window.remove_window();
                    return;
                }
            }
            Ok(Some(Action::ClickA(position))) => {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position,
                        button: MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position,
                        button: MouseButton::Left,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
            }
            Ok(Some(Action::Complete)) => {
                stop.life.proof_complete.set(true);
                window.remove_window();
                return;
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("Owned stock AE02 capture: {error}");
                stop.fail();
                window.remove_window();
                return;
            }
        }
        window.refresh();
        self.schedule(weak, window);
    }

    fn next(&mut self, page: &Preview, window: &Window) -> io::Result<Option<Action>> {
        match self.stage {
            Stage::Pair => {
                if page.ready()
                    && window.is_window_active()
                    && page.bounds[0].get().is_some()
                    && page.routes.pages == [Some(LocalPage::Start); 2]
                    && bitmap(page, 1).is_some_and(|pixel| proof_frame::expected_page(pixel, false))
                    && let Some(b) = b_image_hash(page)
                {
                    mark_phase(&self.dir, "phase-focus")?;
                    self.stage = Stage::Focus(b);
                    return Ok(Some(Action::FocusA));
                }
            }
            Stage::Focus(b_before) => {
                let Some(rect) = page.bounds[0].get() else {
                    return Ok(None);
                };
                if page
                    .pointer(Slot::A, rect.center(), b'M', 0., window)
                    .is_some()
                {
                    if visible_link(page).is_some() {
                        self.before_click(page, window, b_before, Wheel::NotNeeded)?;
                    } else {
                        let sequence = page.panes[0]
                            .as_ref()
                            .expect("routed paint")
                            .key
                            .tag
                            .sequence
                            .get();
                        mark_phase(&self.dir, "phase-scrolled")?;
                        self.stage = Stage::Scrolled(b_before, sequence);
                        return Ok(Some(Action::ScrollA(rect.center())));
                    }
                }
            }
            Stage::Scrolled(b_before, sequence) => {
                if page.panes[0]
                    .as_ref()
                    .is_some_and(|pane| pane.key.tag.sequence.get() > sequence)
                    && let Some(link) = visible_link(page)
                    && page.pointer(Slot::A, link, b'M', 0., window).is_some()
                {
                    self.before_click(page, window, b_before, Wheel::SentAndObserved(sequence))?;
                }
            }
            Stage::Before(before, started) => {
                if self.acknowledged(page, window, before, started)? {
                    let link = visible_link(page)
                        .filter(|&link| page.pointer(Slot::A, link, b'M', 0., window).is_some())
                        .ok_or_else(|| {
                            io::Error::other("stock AE02 A lost its owned clickable link")
                        })?;
                    self.stage = Stage::About(before);
                    return Ok(Some(Action::ClickA(link)));
                }
            }
            Stage::About(before) => {
                if let Some(after) = snapshot(page, window, Phase::After)? {
                    if !same_geometry(before, after)
                        || after.sequences[0] <= before.sequences[0]
                        || after.sequences[1] < before.sequences[1]
                    {
                        return Err(io::Error::other(
                            "stock AE02 target or frame sequence changed",
                        ));
                    }
                    self.publish(after)?;
                    self.stage = Stage::After(after, Instant::now());
                }
            }
            Stage::After(after, started) => {
                if self.acknowledged(page, window, after, started)? {
                    return Ok(Some(Action::Complete));
                }
            }
        }
        Ok(None)
    }

    fn before_click(
        &mut self,
        page: &Preview,
        window: &Window,
        b_before: u64,
        wheel: Wheel,
    ) -> io::Result<()> {
        if b_image_hash(page) != Some(b_before) {
            return Err(io::Error::other(
                "stock AE02 wheel in A changed B's installed pixels",
            ));
        }
        if let Some(before) = snapshot(page, window, Phase::Before)? {
            // Expose the optional wheel evidence before publishing the atomic before receipt.
            let status = match wheel {
                Wheel::NotNeeded => "not_needed".to_owned(),
                Wheel::SentAndObserved(sequence) if before.sequences[0] > sequence => {
                    format!("sent_and_observed {sequence} {}", before.sequences[0])
                }
                Wheel::SentAndObserved(_) => {
                    return Err(io::Error::other(
                        "stock AE02 wheel did not advance A's frame",
                    ));
                }
            };
            writeln!(
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(self.dir.join("wheel.receipt"))?,
                "stock-ae02-wheel-v1 {} {} {status}",
                std::process::id(),
                before.session
            )?;
            self.publish(before)?;
            self.stage = Stage::Before(before, Instant::now());
        }
        Ok(())
    }

    fn publish(&self, receipt: Receipt) -> io::Result<()> {
        let phase = receipt.phase.name();
        let pending = self.dir.join(format!("{phase}.pending"));
        let target = self.dir.join(format!("{phase}.ready"));
        if fs::symlink_metadata(&target).is_ok() {
            return Err(io::Error::other("repeated stock AE02 readiness receipt"));
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?
            .write_all(receipt.encode(std::process::id()).as_bytes())?;
        fs::rename(pending, target)
    }

    fn acknowledged(
        &self,
        page: &Preview,
        window: &Window,
        receipt: Receipt,
        started: Instant,
    ) -> io::Result<bool> {
        if started.elapsed() >= ACK_LIMIT {
            return Err(io::Error::other(
                "stock AE02 capture acknowledgement deadline",
            ));
        }
        if !snapshot(page, window, receipt.phase)?.is_some_and(|now| same_geometry(receipt, now)) {
            return Err(io::Error::other(
                "stock AE02 pages or geometry changed during capture",
            ));
        }
        read_ack(&self.dir.join(format!("{}.ack", receipt.phase.name())))
    }
}

fn mark_phase(dir: &Path, name: &'static str) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(name))?;
    Ok(())
}

fn same_geometry(before: Receipt, after: Receipt) -> bool {
    before.session == after.session
        && before.viewport == after.viewport
        && before.origins == after.origins
        && before.chrome == after.chrome
}

fn read_ack(path: &Path) -> io::Result<bool> {
    let information = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    if !information.is_file() || information.len() != ACK.len() as u64 {
        return Err(io::Error::other("invalid stock AE02 acknowledgement"));
    }
    let mut bytes = Vec::with_capacity(ACK.len());
    fs::File::open(path)?
        .take(ACK.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != ACK {
        return Err(io::Error::other("invalid stock AE02 acknowledgement"));
    }
    Ok(true)
}

fn pixel(value: Pixels) -> io::Result<usize> {
    let value = f32::from(value);
    if value.is_finite() && (0. ..=1280.).contains(&value) {
        Ok(value.round() as usize)
    } else {
        Err(io::Error::other("invalid stock AE02 viewport coordinate"))
    }
}

fn bitmap(page: &Preview, slot: usize) -> Option<impl Fn(usize, usize) -> [u8; 4] + '_> {
    let bytes = page.panes[slot].as_ref()?.image.as_bytes(0)?;
    (bytes.len() == proof_frame::WIDTH * proof_frame::HEIGHT * 4).then_some(move |x, y| {
        let at = (y * proof_frame::WIDTH + x) * 4;
        [bytes[at + 2], bytes[at + 1], bytes[at], bytes[at + 3]]
    })
}

fn b_image_hash(page: &Preview) -> Option<u64> {
    let bytes = page.panes[1].as_ref()?.image.as_bytes(0)?;
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    Some(hash.finish())
}

fn visible_link(page: &Preview) -> Option<Point<Pixels>> {
    let (x, y) = proof_frame::link(bitmap(page, 0)?)?;
    Some(page.bounds[0].get()?.origin + point(px(x as f32), px(y as f32)))
}

fn snapshot(page: &Preview, window: &Window, phase: Phase) -> io::Result<Option<Receipt>> {
    if !page.ready()
        || !window.is_window_active()
        || !window.is_visible()
        || window.scale_factor() != 1.
    {
        return Ok(None);
    }
    let after = phase == Phase::After;
    let a = if after {
        LocalPage::About
    } else {
        LocalPage::Start
    };
    if page.routes.pages != [Some(a), Some(LocalPage::Start)]
        || !bitmap(page, 0).is_some_and(|pixel| {
            if after {
                proof_frame::expected_page(pixel, true)
            } else {
                proof_frame::link(pixel).is_some()
            }
        })
        || !bitmap(page, 1).is_some_and(|pixel| proof_frame::expected_page(pixel, false))
    {
        return Ok(None);
    }
    let [Some(a), Some(b)] = page.bounds.each_ref().map(|bound| bound.get()) else {
        return Ok(None);
    };
    for rect in [a, b] {
        if (pixel(rect.size.width)?, pixel(rect.size.height)?)
            != (proof_frame::WIDTH, proof_frame::HEIGHT)
        {
            return Err(io::Error::other(
                "stock AE02 content pane is not 320 by 180",
            ));
        }
    }
    let canvas = window.viewport_size();
    let colors = aether::theme::Theme::from_preference(env::var("AETHER_THEME").ok().as_deref())
        .palette(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
    let receipt = Receipt {
        session: page.routes.session.get(),
        viewport: [pixel(canvas.width)?, pixel(canvas.height)?],
        origins: [
            (pixel(a.origin.x)?, pixel(a.origin.y)?),
            (pixel(b.origin.x)?, pixel(b.origin.y)?),
        ],
        sequences: page
            .panes
            .each_ref()
            .map(|pane| pane.as_ref().expect("ready pane").key.tag.sequence.get()),
        chrome: [
            (colors.window >> 16) as u8,
            (colors.window >> 8) as u8,
            colors.window as u8,
        ],
        phase,
    };
    if !receipt.valid_geometry() {
        return Err(io::Error::other("invalid stock AE02 fixed client layout"));
    }
    Ok(Some(receipt))
}
