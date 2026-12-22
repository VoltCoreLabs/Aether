//! Keep AE01's first frame after a resize on Servo's ready-screenshot path.
//! The local serial associates replies; it is not a Servo layout epoch.

use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

// Same visible readback budget as AE02. Do not retry on failure.
const PAINT_LIMIT: Duration = Duration::from_secs(10);
const IDLE_WAIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    scale_bits: u32,
}

impl Viewport {
    const INITIAL: Self = Self {
        width: 320,
        height: 180,
        scale_bits: 1_f32.to_bits(),
    };

    pub fn scale(self) -> f32 {
        f32::from_bits(self.scale_bits)
    }
}

#[derive(Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub enum Output {
    Waiting,
    Ordinary(Viewport),
    Painted(Pixels),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Callback {
    Pending,
    ImageRecorded,
    EmptyRecorded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeoutProgress {
    pending_is_current: bool,
    ready_paint_called: bool,
    callback: Callback,
    accepted_navigate_before_pending_screenshot: bool,
    accepted_navigate_while_pending: bool,
}

#[derive(Debug)]
pub enum OutputError {
    TimedOut(TimeoutProgress),
    ReadFailed,
    ExtentMismatch,
}

impl fmt::Display for OutputError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut(progress) => write!(
                out,
                "timed out waiting for Servo's resize paint: pending_is_current={} \
                 ready_paint_called={} callback={:?} \
                 accepted_navigate_before_pending_screenshot={} accepted_navigate_while_pending={}",
                progress.pending_is_current,
                progress.ready_paint_called,
                progress.callback,
                progress.accepted_navigate_before_pending_screenshot,
                progress.accepted_navigate_while_pending,
            ),
            Self::ReadFailed => out.write_str("Servo could not read the resize paint"),
            Self::ExtentMismatch => {
                out.write_str("Servo's resize paint did not match the requested extent")
            }
        }
    }
}

impl std::error::Error for OutputError {}

type Completion = RefCell<Option<Option<Pixels>>>;

pub struct Reply(Weak<Completion>);

impl Reply {
    pub fn complete(self, pixels: Option<Pixels>) {
        if let Some(completion) = self.0.upgrade() {
            *completion.borrow_mut() = Some(pixels);
        }
    }
}

enum Deadline {
    Visible(Instant),
    Hidden(Duration),
}

struct Pending {
    serial: u64,
    deadline: Deadline,
    completion: Rc<Completion>,
    ready_paint_called: bool,
    accepted_navigate_before_pending_screenshot: bool,
    accepted_navigate_while_pending: bool,
}

pub struct ResizePaint {
    requested: Viewport,
    configured: Viewport,
    serial: u64,
    released: u64,
    visible: bool,
    accepted_navigate_before_pending_screenshot: bool,
    pending: Option<Pending>,
}

impl Default for ResizePaint {
    fn default() -> Self {
        Self {
            requested: Viewport::INITIAL,
            configured: Viewport::INITIAL,
            serial: 0,
            released: 0,
            visible: true,
            accepted_navigate_before_pending_screenshot: false,
            pending: None,
        }
    }
}

impl ResizePaint {
    fn advance(&mut self) -> Result<(), &'static str> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or("resize serial exhausted")?;
        self.accepted_navigate_before_pending_screenshot = false;
        Ok(())
    }

    pub fn request(&mut self, width: u32, height: u32, scale: f32) -> Result<(), &'static str> {
        // The existing AE01 decoder validates the dimensions and finite DPI.
        let view = Viewport {
            width,
            height,
            scale_bits: scale.to_bits(),
        };
        if self.requested != view {
            self.advance()?;
            self.requested = view;
        }
        Ok(())
    }

    pub fn configure(&mut self, apply: impl FnOnce(Viewport) -> bool) -> bool {
        if self.configured != self.requested {
            if !apply(self.requested) {
                return false;
            }
            self.configured = self.requested;
        }
        true
    }

    pub fn set_visible(&mut self, visible: bool, now: Instant) -> Result<(), &'static str> {
        if self.visible == visible {
            return Ok(());
        }
        if !visible && self.pending.is_some() {
            // Hide retains the WebView, but retires this unpresented paint.
            self.advance()?;
        }
        self.visible = visible;
        if let Some(pending) = &mut self.pending {
            // Do not time out a deliberately hidden retained tab. Showing
            // it resumes the same outstanding callback's remaining budget.
            pending.deadline = match pending.deadline {
                Deadline::Visible(until) => Deadline::Hidden(until.saturating_duration_since(now)),
                Deadline::Hidden(left) => Deadline::Visible(now + left),
            };
        }
        Ok(())
    }

    pub fn begin(&mut self, now: Instant) -> Option<Reply> {
        if !self.visible
            || self.pending.is_some()
            || self.serial == self.released
            || self.requested != self.configured
        {
            return None;
        }
        // One screenshot per WebView: Servo's readiness reply is per view,
        // not per call. A superseded callback must drain before another starts.
        let completion = Rc::new(RefCell::new(None));
        let reply = Reply(Rc::downgrade(&completion));
        let accepted_navigate_before_pending_screenshot =
            std::mem::take(&mut self.accepted_navigate_before_pending_screenshot);
        self.pending = Some(Pending {
            serial: self.serial,
            deadline: Deadline::Visible(now + PAINT_LIMIT),
            completion,
            ready_paint_called: false,
            accepted_navigate_before_pending_screenshot,
            accepted_navigate_while_pending: false,
        });
        Some(reply)
    }

    pub fn note_ready_paint_called(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.ready_paint_called = true;
        }
    }

    /// The caller reports only an accepted Navigate command, never its URL.
    pub fn note_navigation(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.accepted_navigate_while_pending = true;
        }
        // An older request may be draining while the new size awaits install.
        if self.serial != self.released
            && self
                .pending
                .as_ref()
                .is_none_or(|pending| pending.serial != self.serial)
        {
            self.accepted_navigate_before_pending_screenshot = true;
        }
    }

    pub fn can_pump(&self, now: Instant) -> bool {
        self.pending.as_ref().is_some_and(
            |pending| matches!(pending.deadline, Deadline::Visible(until) if now < until),
        )
    }

    pub fn output(&mut self, now: Instant) -> Result<Output, OutputError> {
        if let Some(pending) = &self.pending {
            if matches!(pending.deadline, Deadline::Visible(until) if now >= until) {
                // Peek only. The existing deadline still wins even if the
                // callback was recorded before we entered this poll.
                let callback = match pending.completion.borrow().as_ref() {
                    None => Callback::Pending,
                    Some(Some(_)) => Callback::ImageRecorded,
                    Some(None) => Callback::EmptyRecorded,
                };
                return Err(OutputError::TimedOut(TimeoutProgress {
                    pending_is_current: pending.serial == self.serial,
                    ready_paint_called: pending.ready_paint_called,
                    callback,
                    accepted_navigate_before_pending_screenshot: pending
                        .accepted_navigate_before_pending_screenshot,
                    accepted_navigate_while_pending: pending.accepted_navigate_while_pending,
                }));
            }
            if let Some(reply) = pending.completion.take() {
                let serial = pending.serial;
                self.pending = None;
                if self.visible && serial == self.serial {
                    let pixels = reply.ok_or(OutputError::ReadFailed)?;
                    let view = self.requested;
                    if (pixels.width, pixels.height) != (view.width, view.height)
                        || pixels.rgba.len() != view.width as usize * view.height as usize * 4
                    {
                        return Err(OutputError::ExtentMismatch);
                    }
                    self.released = serial;
                    return Ok(Output::Painted(pixels));
                }
            }
        }

        if self.visible && self.serial == self.released && self.pending.is_none() {
            Ok(Output::Ordinary(self.configured))
        } else {
            Ok(Output::Waiting)
        }
    }

    pub fn wait_for_event(&self, now: Instant) -> Duration {
        match self.pending.as_ref().map(|pending| &pending.deadline) {
            Some(Deadline::Visible(until)) => until.saturating_duration_since(now),
            Some(Deadline::Hidden(_)) => IDLE_WAIT,
            // A superseded reply was drained. Start the newest exact request
            // on the next pass, after again giving stdin first chance.
            None if self.visible && self.serial != self.released => Duration::ZERO,
            None => IDLE_WAIT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(paint: &mut ResizePaint, width: u32, scale: f32) {
        paint.request(width, 2, scale).unwrap();
        assert!(paint.configure(|view| view.width == width && view.scale_bits == scale.to_bits()));
    }

    fn image(width: u32, value: u8) -> Pixels {
        Pixels {
            width,
            height: 2,
            rgba: vec![value; width as usize * 8],
        }
    }

    #[test]
    fn only_the_ready_callback_supplies_the_first_new_pixels() {
        let mut paint = ResizePaint::default();
        let now = Instant::now();
        assert!(matches!(
            paint.output(now),
            Ok(Output::Ordinary(Viewport::INITIAL))
        ));
        size(&mut paint, 6, 1.);
        assert!(matches!(paint.output(now), Ok(Output::Waiting)));
        let callback = paint.begin(now).unwrap();
        assert!(paint.can_pump(now));
        assert!(paint.begin(now).is_none());
        callback.complete(Some(image(6, 23)));
        let Output::Painted(pixels) = paint.output(now).unwrap() else {
            panic!()
        };
        assert_eq!(pixels.rgba, vec![23; 48]);
        assert!(matches!(paint.output(now), Ok(Output::Ordinary(view)) if view.width == 6));
    }

    #[test]
    fn a_b_a_and_dpi_only_changes_cannot_reuse_an_older_reply() {
        let mut paint = ResizePaint::default();
        let now = Instant::now();
        size(&mut paint, 6, 1.);
        let old_a = paint.begin(now).unwrap();
        paint.request(9, 2, 1.).unwrap();
        paint.request(6, 2, 1.).unwrap();
        assert!(paint.configure(|_| panic!("coalesced viewport was already configured")));
        assert!(paint.begin(now).is_none());
        old_a.complete(Some(image(6, 1)));
        assert!(matches!(paint.output(now), Ok(Output::Waiting)));
        assert_eq!(paint.wait_for_event(now), Duration::ZERO);
        let same_size = paint.begin(now).unwrap();
        size(&mut paint, 6, 1.25);
        same_size.complete(Some(image(6, 2)));
        assert!(matches!(paint.output(now), Ok(Output::Waiting)));
        let latest = paint.begin(now).unwrap();
        latest.complete(Some(image(6, 3)));
        assert!(matches!(paint.output(now), Ok(Output::Painted(pixels)) if pixels.rgba[0] == 3));
    }

    #[test]
    fn current_callback_failure_or_wrong_extent_never_releases_raw_output() {
        let now = Instant::now();
        for reply in [
            None,
            Some(image(7, 1)),
            Some(Pixels {
                width: 6,
                height: 2,
                rgba: vec![1],
            }),
        ] {
            let mut paint = ResizePaint::default();
            size(&mut paint, 6, 1.);
            paint.begin(now).unwrap().complete(reply);
            assert!(paint.output(now).is_err());
            assert!(matches!(paint.output(now), Ok(Output::Waiting)));
        }
    }

    #[test]
    fn hide_keeps_the_retained_view_and_visible_budget_without_publishing_old_pixels() {
        let mut paint = ResizePaint::default();
        let now = Instant::now();
        size(&mut paint, 6, 1.);
        let old = paint.begin(now).unwrap();
        paint
            .set_visible(false, now + Duration::from_secs(2))
            .unwrap();
        assert!(!paint.can_pump(now));
        assert!(paint.begin(now).is_none());
        assert!(matches!(paint.output(now + IDLE_WAIT), Ok(Output::Waiting)));
        paint.set_visible(true, now + IDLE_WAIT).unwrap();
        assert_eq!(
            paint.wait_for_event(now + IDLE_WAIT),
            PAINT_LIMIT - Duration::from_secs(2)
        );
        old.complete(Some(image(6, 1)));
        assert!(matches!(paint.output(now + IDLE_WAIT), Ok(Output::Waiting)));
        let fresh = paint.begin(now + IDLE_WAIT).unwrap();
        fresh.complete(Some(image(6, 2)));
        assert!(
            matches!(paint.output(now + IDLE_WAIT), Ok(Output::Painted(pixels)) if pixels.rgba[0] == 2)
        );
    }

    fn timeout_progress(paint: &mut ResizePaint, now: Instant) -> TimeoutProgress {
        let OutputError::TimedOut(progress) = paint.output(now).unwrap_err() else {
            panic!("expected an exact resize timeout");
        };
        progress
    }

    #[test]
    fn timeout_progress_distinguishes_a_ready_paint_call() {
        let now = Instant::now();
        for ready_paint_called in [false, true] {
            let mut paint = ResizePaint::default();
            paint.note_navigation();
            size(&mut paint, 6, 1.);
            let _reply = paint.begin(now).unwrap();
            if ready_paint_called {
                paint.note_ready_paint_called();
                paint.note_ready_paint_called(); // A second paint does not grow the summary.
            }
            assert_eq!(
                timeout_progress(&mut paint, now + PAINT_LIMIT),
                TimeoutProgress {
                    pending_is_current: true,
                    ready_paint_called,
                    callback: Callback::Pending,
                    accepted_navigate_before_pending_screenshot: false,
                    accepted_navigate_while_pending: false,
                }
            );
        }
    }

    #[test]
    fn timeout_marks_a_superseded_callback_as_not_current() {
        let now = Instant::now();
        let mut paint = ResizePaint::default();
        size(&mut paint, 6, 1.);
        let _old = paint.begin(now).unwrap();
        paint.note_ready_paint_called();
        size(&mut paint, 7, 1.);
        paint.note_navigation();
        assert_eq!(
            timeout_progress(&mut paint, now + PAINT_LIMIT),
            TimeoutProgress {
                pending_is_current: false,
                ready_paint_called: true,
                callback: Callback::Pending,
                accepted_navigate_before_pending_screenshot: false,
                accepted_navigate_while_pending: true,
            }
        );
    }

    #[test]
    fn timeout_reports_a_recorded_callback_without_consuming_it_or_releasing_pixels() {
        let now = Instant::now();
        for (reply, callback) in [
            (Some(image(6, 23)), Callback::ImageRecorded),
            (None, Callback::EmptyRecorded),
        ] {
            let mut paint = ResizePaint::default();
            size(&mut paint, 6, 1.);
            paint.note_navigation();
            let producer = paint.begin(now).unwrap();
            paint.note_ready_paint_called();
            paint.note_navigation();
            producer.complete(reply);

            let expected = TimeoutProgress {
                pending_is_current: true,
                ready_paint_called: true,
                callback,
                accepted_navigate_before_pending_screenshot: true,
                accepted_navigate_while_pending: true,
            };
            assert_eq!(timeout_progress(&mut paint, now + PAINT_LIMIT), expected);
            assert_eq!(timeout_progress(&mut paint, now + PAINT_LIMIT), expected);
            let line = OutputError::TimedOut(expected).to_string();
            assert_eq!(line.lines().count(), 1);
            assert_eq!(
                line,
                format!(
                    "timed out waiting for Servo's resize paint: pending_is_current=true \
                     ready_paint_called=true callback={callback:?} \
                     accepted_navigate_before_pending_screenshot=true \
                     accepted_navigate_while_pending=true"
                )
            );
        }
    }

    #[test]
    fn hidden_old_callback_drains_without_leaking_its_progress_into_the_new_serial() {
        let now = Instant::now();
        let hidden = now + Duration::from_secs(2);
        let shown = hidden + IDLE_WAIT;
        let mut paint = ResizePaint::default();
        size(&mut paint, 6, 1.);
        let old = paint.begin(now).unwrap();
        paint.note_ready_paint_called();
        paint.set_visible(false, hidden).unwrap();
        paint.note_navigation();
        assert!(matches!(paint.output(shown), Ok(Output::Waiting)));
        paint.set_visible(true, shown).unwrap();
        let time_left = PAINT_LIMIT - Duration::from_secs(2);
        assert_eq!(paint.wait_for_event(shown), time_left);
        old.complete(Some(image(6, 23)));
        assert!(matches!(paint.output(shown), Ok(Output::Waiting)));

        let _current = paint.begin(shown).unwrap();
        assert_eq!(
            timeout_progress(&mut paint, shown + PAINT_LIMIT),
            TimeoutProgress {
                pending_is_current: true,
                ready_paint_called: false,
                callback: Callback::Pending,
                accepted_navigate_before_pending_screenshot: true,
                accepted_navigate_while_pending: false,
            }
        );
    }

    #[test]
    fn expiry_does_not_fall_back_and_shutdown_revokes_the_reply_sink() {
        let mut paint = ResizePaint::default();
        let now = Instant::now();
        size(&mut paint, 6, 1.);
        let pending = paint.begin(now).unwrap();
        assert_eq!(paint.wait_for_event(now), PAINT_LIMIT);
        assert!(!paint.can_pump(now + PAINT_LIMIT));
        assert!(paint.output(now + PAINT_LIMIT).is_err());
        assert!(paint.begin(now + PAINT_LIMIT).is_none());
        drop(paint);
        assert!(pending.0.upgrade().is_none());
        pending.complete(Some(image(6, 9)));
    }
}
