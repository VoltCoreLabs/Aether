//! Hosted CI handoff for two real owned startup-window captures.
use super::Window;
use crate::density::ToolbarMetrics;
use aether::{
    sidebar::{DEFAULT_WIDTH, MAX_WIDTH, MIN_PAGE_WIDTH, PreviewSide, RAIL_WIDTH, WIDTH_STEP},
    theme::Theme,
};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum KnownBackEnterFailure {
    PaletteClosed,
    SearchFocusLost,
    SurfaceNotLive,
    Loading,
    LocalPageChanged,
    HistoryChanged,
}

pub(crate) enum KnownBackMark {
    ProcessEntry,
    OwnedWindow,
    LiveAboutKnownHistory,
    PaletteSearchFocused,
    SearchDispatchReturned,
    EnterStageReached,
    EnterRejected(KnownBackEnterFailure),
    BeforeCheckpoint,
    ReceiptCommitted,
}

impl KnownBackMark {
    pub(crate) fn emit(self) {
        if !cfg!(windows) {
            return;
        }
        let marker = match self {
            Self::ProcessEntry => "process-entry",
            Self::OwnedWindow => "owned-window",
            Self::LiveAboutKnownHistory => "live-about-known-history",
            Self::PaletteSearchFocused => "palette-search-focused",
            Self::SearchDispatchReturned => "search-dispatch-returned",
            Self::EnterStageReached => "enter-stage-reached",
            Self::EnterRejected(reason) => match reason {
                KnownBackEnterFailure::PaletteClosed => "enter-palette-closed",
                KnownBackEnterFailure::SearchFocusLost => "enter-search-focus-lost",
                KnownBackEnterFailure::SurfaceNotLive => "enter-surface-not-live",
                KnownBackEnterFailure::Loading => "enter-loading",
                KnownBackEnterFailure::LocalPageChanged => "enter-local-page-changed",
                KnownBackEnterFailure::HistoryChanged => "enter-history-changed",
            },
            Self::BeforeCheckpoint => "before-checkpoint",
            Self::ReceiptCommitted => "receipt-committed",
        };
        let mut log = io::stderr().lock();
        let _ = writeln!(log, "Aether owned Known Back marker: {marker}");
        let _ = log.flush();
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Phase {
    Held,
    Ready,
    KnownBack,
    KnownForward,
    Unknown,
    AppearanceOpened,
    AppearanceRestored,
    SidebarWidth(PreviewSide),
    SidebarDrag(PreviewSide),
    SidebarRail(PreviewSide),
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Ready => "ready",
            Self::KnownBack => "known-back",
            Self::KnownForward => "known-forward",
            Self::Unknown => "unknown",
            Self::AppearanceOpened => "opened-standard",
            Self::AppearanceRestored => "escaped-trigger",
            Self::SidebarWidth(PreviewSide::Left) => "left-resized",
            Self::SidebarWidth(PreviewSide::Right) => "right-resized",
            Self::SidebarDrag(PreviewSide::Left) => "left-dragged",
            Self::SidebarDrag(PreviewSide::Right) => "right-dragged",
            Self::SidebarRail(PreviewSide::Left) => "left-rail",
            Self::SidebarRail(PreviewSide::Right) => "right-rail",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Geometry {
    width: u32,
    height: u32,
    centers: [u32; 3],
    row: u32,
    radius: u32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CaptureGeometry {
    Toolbar(Geometry),
    Palette([u32; 8]),
    Appearance([u32; 2]),
    SidebarWidth(SidebarGeometry),
    SidebarDrag(SidebarGeometry),
    SidebarRail {
        frame: SidebarGeometry,
        row: u32,
        page_width: u16,
    },
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct SidebarGeometry {
    owner: u64,
    side: PreviewSide,
    extent: [u32; 2],
    scale_bits: u32,
    x: u32,
    radius: u32,
}

fn sidebar_drag_geometry(
    previous: Option<CaptureGeometry>,
    pending: Option<Phase>,
    frame: SidebarGeometry,
) -> Option<CaptureGeometry> {
    let next = CaptureGeometry::SidebarDrag(frame);
    match (previous, pending) {
        // receive() sets both geometry and pending when it schedules a receipt.
        // A retained Width geometry with no pending phase means that the exact
        // keyboard ACK was read, not merely that the ready path appeared.
        (Some(CaptureGeometry::SidebarWidth(before)), None)
            if before.owner == frame.owner
                && before.side == frame.side
                && before.extent == frame.extent
                && before.scale_bits == frame.scale_bits
                && before.radius == frame.radius
                && before.x != frame.x =>
        {
            Some(next)
        }
        (Some(before), Some(Phase::SidebarDrag(side))) if side == frame.side && before == next => {
            Some(next)
        }
        _ => None,
    }
}

fn sidebar_rail_geometry(
    previous: Option<CaptureGeometry>,
    pending: Option<Phase>,
    frame: SidebarGeometry,
    row: u32,
    page_width: u16,
) -> Option<CaptureGeometry> {
    let next = CaptureGeometry::SidebarRail {
        frame,
        row,
        page_width,
    };
    match (previous, pending) {
        // Drag geometry only stays here with no pending phase after its ACK.
        (Some(CaptureGeometry::SidebarDrag(before)), None)
            if before.owner == frame.owner
                && before.side == frame.side
                && before.extent == frame.extent
                && before.scale_bits == frame.scale_bits
                && before.radius == frame.radius =>
        {
            Some(next)
        }
        (Some(before), Some(Phase::SidebarRail(side))) if side == frame.side && before == next => {
            Some(next)
        }
        _ => None,
    }
}

#[cfg(test)]
mod sidebar_geometry_tests {
    use super::*;

    #[test]
    fn rail_only_follows_the_owned_acknowledged_drag_and_pins_geometry() {
        let frame = SidebarGeometry {
            owner: 7,
            side: PreviewSide::Left,
            extent: [960, 640],
            scale_bits: 1_f32.to_bits(),
            x: 56,
            radius: 5,
        };
        let drag = SidebarGeometry { x: 416, ..frame };
        let previous = Some(CaptureGeometry::SidebarDrag(drag));
        let rail = sidebar_rail_geometry(previous, None, frame, 76, 888);
        assert!(rail.is_some());
        assert!(sidebar_rail_geometry(None, None, frame, 76, 888).is_none());
        assert!(
            sidebar_rail_geometry(
                Some(CaptureGeometry::SidebarWidth(drag)),
                None,
                frame,
                76,
                888
            )
            .is_none()
        );
        assert!(
            sidebar_rail_geometry(
                previous,
                Some(Phase::SidebarDrag(PreviewSide::Left)),
                frame,
                76,
                888
            )
            .is_none()
        );
        for wrong in [
            SidebarGeometry { owner: 8, ..frame },
            SidebarGeometry {
                side: PreviewSide::Right,
                ..frame
            },
            SidebarGeometry {
                extent: [961, 640],
                ..frame
            },
            SidebarGeometry {
                scale_bits: 1.25_f32.to_bits(),
                ..frame
            },
        ] {
            assert!(sidebar_rail_geometry(previous, None, wrong, 76, 888).is_none());
        }
        let pending = Some(Phase::SidebarRail(PreviewSide::Left));
        assert!(sidebar_rail_geometry(rail, pending, frame, 76, 888) == rail);
        assert!(sidebar_rail_geometry(rail, pending, frame, 76, 887).is_none());
        assert!(sidebar_rail_geometry(rail, pending, frame, 75, 888).is_none());
        assert!(sidebar_rail_geometry(rail, None, frame, 76, 888).is_none());
    }

    #[test]
    fn pointer_geometry_needs_the_acknowledged_keyboard_phase_in_the_same_window() {
        let keyboard = SidebarGeometry {
            owner: 7,
            side: PreviewSide::Left,
            extent: [960, 640],
            scale_bits: 1.0_f32.to_bits(),
            x: 260,
            radius: 5,
        };
        let drag = SidebarGeometry { x: 416, ..keyboard };
        let previous = Some(CaptureGeometry::SidebarWidth(keyboard));
        let pointer = Some(CaptureGeometry::SidebarDrag(drag));
        assert!(sidebar_drag_geometry(None, None, drag).is_none());
        assert!(
            sidebar_drag_geometry(Some(CaptureGeometry::Appearance([960, 640])), None, drag)
                .is_none()
        );
        assert!(
            sidebar_drag_geometry(previous, Some(Phase::SidebarWidth(PreviewSide::Left)), drag)
                .is_none()
        );
        assert!(sidebar_drag_geometry(previous, None, drag) == pointer);
        for mismatch in [
            SidebarGeometry { owner: 8, ..drag },
            SidebarGeometry {
                side: PreviewSide::Right,
                ..drag
            },
            SidebarGeometry {
                extent: [961, 640],
                ..drag
            },
            SidebarGeometry {
                scale_bits: 1.25_f32.to_bits(),
                ..drag
            },
            SidebarGeometry { radius: 6, ..drag },
            keyboard,
        ] {
            assert!(sidebar_drag_geometry(previous, None, mismatch).is_none());
        }
        assert!(
            sidebar_drag_geometry(pointer, Some(Phase::SidebarDrag(PreviewSide::Left)), drag)
                == pointer
        );
        assert!(
            sidebar_drag_geometry(pointer, Some(Phase::SidebarDrag(PreviewSide::Right)), drag)
                .is_none()
        );
        assert!(
            sidebar_drag_geometry(
                pointer,
                Some(Phase::SidebarDrag(PreviewSide::Left)),
                SidebarGeometry { x: 417, ..drag }
            )
            .is_none()
        );
        assert!(sidebar_drag_geometry(pointer, None, drag).is_none());
    }
}

pub(crate) struct WindowCapture {
    directory: PathBuf,
    geometry: Option<CaptureGeometry>,
    pending: Option<Phase>,
}

impl WindowCapture {
    pub(super) fn from_hosted_ci() -> io::Result<Self> {
        Self::from_hosted_directory("AETHER_STARTUP_CAPTURE_DIR")
    }

    pub(crate) fn palette_from_hosted_ci() -> io::Result<Self> {
        Self::from_hosted_directory("AETHER_PALETTE_CAPTURE_DIR")
    }

    pub(crate) fn appearance_from_hosted_ci() -> io::Result<Self> {
        Self::from_hosted_directory("AETHER_APPEARANCE_CAPTURE_DIR")
    }

    fn from_hosted_directory(variable: &str) -> io::Result<Self> {
        let invalid =
            || io::Error::other("toolbar capture requires a fresh owned hosted CI directory");
        let os = if cfg!(windows) { "Windows" } else { "Linux" };
        if !cfg!(any(windows, target_os = "linux"))
            || env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
            || env::var("RUNNER_OS").as_deref() != Ok(os)
            || env::var("AETHER_THEME").as_deref() != Ok("light")
        {
            return Err(invalid());
        }
        let temp = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or_else(invalid)?).canonicalize()?;
        let directory = PathBuf::from(env::var_os(variable).ok_or_else(invalid)?).canonicalize()?;
        if directory == temp
            || !directory.starts_with(&temp)
            || fs::read_dir(&directory)?.next().is_some()
        {
            return Err(invalid());
        }
        Ok(Self {
            directory,
            geometry: None,
            pending: None,
        })
    }

    pub(super) fn checkpoint(
        &mut self,
        phase: Phase,
        window: &mut Window,
        metrics: ToolbarMetrics,
    ) -> io::Result<bool> {
        if !matches!(phase, Phase::Held | Phase::Ready) {
            return Err(io::Error::other("invalid startup toolbar capture phase"));
        }
        let Some((scale, w, h, _)) = viewport(window)? else {
            return Ok(false);
        };
        let px = |value: f32| (value * scale).round() as u32;
        let geometry = Geometry {
            width: w,
            height: h,
            centers: [0., 1., 2.]
                .map(|column| px(8. + metrics.button / 2. + column * (metrics.button + 4.))),
            row: px(metrics.height / 2.),
            radius: px(metrics.icon / 2. + 1.),
        };
        self.receive(phase, window, CaptureGeometry::Toolbar(geometry), || {
            let Geometry {
                width,
                height,
                centers: [back, forward, reload],
                row,
                radius,
            } = geometry;
            let colors = Theme::Light.palette(false);
            format!(
                "toolbar-v1 {} {} {width} {height} {back} {forward} {reload} {row} {radius} {:06x} {:06x}\n",
                std::process::id(),
                phase.name(),
                colors.secondary,
                colors.text,
            )
        })
    }

    pub(crate) fn palette_checkpoint(
        &mut self,
        phase: Phase,
        window: &mut Window,
        metrics: ToolbarMetrics,
    ) -> io::Result<bool> {
        if !matches!(
            phase,
            Phase::KnownBack | Phase::KnownForward | Phase::Unknown
        ) {
            return Err(io::Error::other("invalid palette capture phase"));
        }
        let Some((scale, w, h, logical_width)) = viewport(window)? else {
            return Ok(false);
        };
        let px = |value: f32| (value * scale).round() as u32;
        let dialog_width = (logical_width - 16.).clamp(0., 640.);
        let left = (logical_width - dialog_width) / 2.;
        let top = metrics.height + 8.;
        // Match the real dialog: inset 8 plus border 1, 36 px search box,
        // 4 px gap, then 44 px rows separated by 2 px. No paint is added.
        let first_row = top + 9. + 36. + 4. + 22.;
        let points = [
            w,
            h,
            px(logical_width / 2.),
            px(top + 10.),
            px(first_row),
            px(first_row + 2. * 46.),
            px(left + 20.),
            px(10.),
        ];
        self.receive(phase, window, CaptureGeometry::Palette(points), || {
            let [w, h, x, search, first, third, label, radius] = points;
            let colors = Theme::Light.palette(false);
            format!(
                "palette-v1 {} {} {w} {h} {x} {search} {first} {third} {label} {radius} {:06x} {:06x} {:06x} {:06x}\n",
                std::process::id(),
                phase.name(),
                colors.accent,
                colors.active,
                colors.surface,
                colors.text,
            )
        })
    }

    pub(crate) fn appearance_checkpoint(
        &mut self,
        phase: Phase,
        window: &mut Window,
        toolbar_height: f32,
        content_top: f32,
    ) -> io::Result<bool> {
        let Some((scale, w, h, _)) = viewport(window)? else {
            return Ok(false);
        };
        let px = |value: f32| (value * scale).round() as u32;
        let (top, bottom) = match phase {
            Phase::AppearanceOpened => (px(toolbar_height), px(content_top)),
            Phase::AppearanceRestored => (0, px(toolbar_height)),
            _ => return Err(io::Error::other("invalid Appearance capture phase")),
        };
        if top.checked_add(24).is_none_or(|minimum| minimum > bottom) || bottom > h / 2 {
            return Err(io::Error::other(
                "Appearance focus band outside owned chrome",
            ));
        }
        self.receive(phase, window, CaptureGeometry::Appearance([w, h]), || {
            let accent = Theme::Light.palette(false).accent;
            format!(
                "appearance-v1 {} {} {w} {h} {top} {bottom} {accent:06x}\n",
                std::process::id(),
                phase.name(),
            )
        })
    }

    pub(crate) fn sidebar_width_from_hosted_ci() -> io::Result<Self> {
        Self::from_hosted_directory("AETHER_SIDEBAR_WIDTH_CAPTURE_DIR")
    }

    pub(crate) fn sidebar_width_checkpoint(
        &mut self,
        side: PreviewSide,
        window: &mut Window,
        width: u16,
        grip_x: f32,
    ) -> io::Result<bool> {
        self.sidebar_sizing_checkpoint(Phase::SidebarWidth(side), window, width, grip_x)
    }

    pub(crate) fn sidebar_drag_checkpoint(
        &mut self,
        side: PreviewSide,
        window: &mut Window,
        width: u16,
        grip_x: f32,
    ) -> io::Result<bool> {
        self.sidebar_sizing_checkpoint(Phase::SidebarDrag(side), window, width, grip_x)
    }

    pub(crate) fn sidebar_rail_checkpoint(
        &mut self,
        side: PreviewSide,
        window: &mut Window,
        toggle_y: f32,
        page_width: u16,
    ) -> io::Result<bool> {
        let Some((scale, w, h, _)) = viewport(window)? else {
            return Ok(false);
        };
        let row = toggle_y * scale;
        if !(20. ..(h / 2) as f32).contains(&row) || page_width < MIN_PAGE_WIDTH {
            return Err(io::Error::other("invalid owned sidebar rail geometry"));
        }
        let row = row.round() as u32;
        let rail = (f32::from(RAIL_WIDTH) * scale).round() as u32;
        let frame = SidebarGeometry {
            owner: window.window_handle().window_id().as_u64(),
            side,
            extent: [w, h],
            scale_bits: scale.to_bits(),
            x: rail,
            radius: (4. * scale).ceil() as u32 + 1,
        };
        let phase = Phase::SidebarRail(side);
        let geometry = sidebar_rail_geometry(self.geometry, self.pending, frame, row, page_width)
            .ok_or_else(|| io::Error::other("invalid owned sidebar rail transition"))?;
        self.geometry = Some(geometry);
        self.receive(phase, window, geometry, || {
            let accent = Theme::Light.palette(false).accent;
            format!(
                "sidebar-rail-v1 {} {} {w} {h} {RAIL_WIDTH} {rail} {row} {page_width} {accent:06x}\n",
                std::process::id(),
                phase.name(),
            )
        })
    }

    fn sidebar_sizing_checkpoint(
        &mut self,
        phase: Phase,
        window: &mut Window,
        width: u16,
        grip_x: f32,
    ) -> io::Result<bool> {
        let Some((scale, w, h, _)) = viewport(window)? else {
            return Ok(false);
        };
        let x = (grip_x * scale).round() as u32;
        let radius = (4. * scale).ceil() as u32 + 1;
        let (side, schema, expected_width) = match phase {
            Phase::SidebarDrag(side) => (side, "sidebar-drag-v1", MAX_WIDTH),
            Phase::SidebarWidth(side) => (side, "sidebar-width-v1", DEFAULT_WIDTH + WIDTH_STEP),
            _ => return Err(io::Error::other("invalid owned sidebar phase")),
        };
        if width != expected_width || !(radius + 1..w - radius).contains(&x) {
            return Err(io::Error::other(
                "invalid owned sidebar width or grip geometry",
            ));
        }
        let frame = SidebarGeometry {
            owner: window.window_handle().window_id().as_u64(),
            side,
            extent: [w, h],
            scale_bits: scale.to_bits(),
            x,
            radius,
        };
        let geometry = if matches!(phase, Phase::SidebarDrag(_)) {
            let geometry =
                sidebar_drag_geometry(self.geometry, self.pending, frame).ok_or_else(|| {
                    io::Error::other("invalid owned sidebar drag geometry transition")
                })?;
            self.geometry = Some(geometry);
            geometry
        } else {
            CaptureGeometry::SidebarWidth(frame)
        };
        self.receive(phase, window, geometry, || {
            let accent = Theme::Light.palette(false).accent;
            format!(
                "{schema} {} {} {w} {h} {width} {x} {radius} {accent:06x}\n",
                std::process::id(),
                phase.name()
            )
        })
    }

    fn receive(
        &mut self,
        phase: Phase,
        window: &mut Window,
        geometry: CaptureGeometry,
        receipt: impl FnOnce() -> String,
    ) -> io::Result<bool> {
        if self.geometry.is_some_and(|previous| previous != geometry)
            || self.pending.is_some_and(|pending| pending != phase)
        {
            return Err(io::Error::other(
                "toolbar capture phase or viewport changed",
            ));
        }
        let name = phase.name();
        let ack = self.directory.join(format!("{name}.ack"));
        match fs::symlink_metadata(&ack) {
            Ok(metadata)
                if metadata.is_file()
                    && metadata.len() == 9
                    && self.pending == Some(phase)
                    && fs::read(ack)? == b"captured\n" =>
            {
                self.pending = None;
                return Ok(true);
            }
            Ok(_) => {
                return Err(io::Error::other(
                    "invalid owned toolbar capture acknowledgement",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if self.pending.is_none() {
            let marker = self.directory.join(format!("{name}.ready"));
            let receipt = receipt();
            // Publish only after two native frame callbacks, as in history capture.
            // The observer must still verify pixels; this isn't a GPU present fence.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, _| {
                    let pending = marker.with_extension("pending");
                    if fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(&pending)
                        .and_then(|mut file| file.write_all(receipt.as_bytes()))
                        .and_then(|()| fs::rename(pending, marker))
                        .is_err()
                    {
                        eprintln!(
                            "Aether startup toolbar could not publish its owned capture receipt"
                        );
                    } else if phase == Phase::KnownBack {
                        KnownBackMark::ReceiptCommitted.emit();
                    }
                });
                window.refresh();
            });
            self.geometry = Some(geometry);
            self.pending = Some(phase);
            window.refresh();
        }
        Ok(false)
    }
}

fn viewport(window: &Window) -> io::Result<Option<(f32, u32, u32, f32)>> {
    if !window.is_visible() {
        return Ok(None);
    }
    let scale = window.scale_factor();
    let view = window.viewport_size();
    let logical_width = f32::from(view.width);
    let (w, h) = (logical_width * scale, f32::from(view.height) * scale);
    if !(0.75..=1.5).contains(&scale)
        || !(320. ..=1250.).contains(&w)
        || !(240. ..=750.).contains(&h)
    {
        return Err(io::Error::other(
            "toolbar capture viewport outside owned bounds",
        ));
    }
    Ok(Some((
        scale,
        w.round() as u32,
        h.round() as u32,
        logical_width,
    )))
}
