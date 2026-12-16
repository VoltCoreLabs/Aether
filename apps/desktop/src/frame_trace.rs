//! Opt-in desktop diagnostics. One stream owns one trace and at most one sample.
//! A GPUI next-frame callback is not a GPU fence or proof of display scanout.
use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
struct Sample {
    id: u64,
    received: Instant,
    scheduled: bool,
}

#[derive(Default)]
pub(super) struct Trace {
    sequence: Cell<u64>,
    pending: Cell<Option<Sample>>,
}

impl Trace {
    pub(super) fn received(&self, width: u32, height: u32, bytes: usize, closed: bool) {
        let received = Instant::now();
        self.skip("superseded");
        let Some(id) = self.sequence.get().checked_add(1) else {
            return;
        };
        self.sequence.set(id);
        eprintln!("WebContent received {width}x{height} frame ({bytes} bytes) seq={id}");
        self.pending.set(Some(Sample {
            id,
            received,
            scheduled: false,
        }));
        if closed {
            self.skip("closed");
        }
    }

    pub(super) fn schedule(&self, visible: bool) -> Option<u64> {
        if !visible {
            self.skip("hidden");
            return None;
        }
        let mut sample = self.pending.get()?;
        if sample.scheduled {
            return None;
        }
        sample.scheduled = true;
        self.pending.set(Some(sample));
        Some(sample.id)
    }

    pub(super) fn finish(
        source: &std::rc::Weak<Self>,
        active: &std::rc::Weak<Self>,
        id: u64,
        visible: bool,
    ) -> Option<Duration> {
        // The sequence starts over for each stream. Check the owner as well.
        if !source.ptr_eq(active) {
            return None;
        }
        source.upgrade()?.complete(id, visible)
    }

    fn complete(&self, id: u64, visible: bool) -> Option<Duration> {
        let sample = self.pending.get()?;
        if !sample.scheduled || sample.id != id {
            return None;
        }
        if !visible {
            self.skip("hidden");
            return None;
        }
        self.pending.set(None);
        Some(sample.received.elapsed())
    }

    fn skip(&self, reason: &str) {
        if let Some(sample) = self.pending.take() {
            eprintln!("WebContent skipped seq={} reason={reason}", sample.id);
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        self.skip("retired");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn receive(trace: &Trace) -> u64 {
        trace.received(24, 16, 1536, false);
        trace.schedule(true).expect("a new visible frame")
    }

    #[test]
    fn focus_and_chrome_rerenders_cannot_replay_a_frame() {
        let trace = Trace::default();
        assert_eq!(trace.schedule(true), None);
        let id = receive(&trace);
        assert_eq!(trace.schedule(true), None);
        assert!(trace.complete(id, true).is_some());
        assert_eq!(trace.schedule(true), None);
        assert!(trace.complete(id, true).is_none());
    }

    #[test]
    fn replacement_before_render_and_late_callbacks_keep_only_the_newest_frame() {
        let trace = Trace::default();
        trace.received(24, 16, 1536, false);
        let second = receive(&trace);
        assert_eq!(second, 2);
        let third = receive(&trace);
        assert!(trace.complete(second, true).is_none());
        assert!(trace.complete(third, true).is_some());
    }

    #[test]
    fn hidden_or_closed_frames_do_not_reappear_on_restore() {
        let trace = Trace::default();
        trace.received(24, 16, 1536, true);
        assert_eq!(trace.schedule(true), None);
        trace.received(24, 16, 1536, false);
        assert_eq!(trace.schedule(false), None);
        assert_eq!(trace.schedule(true), None);
        let id = receive(&trace);
        assert!(trace.complete(id, false).is_none());
        assert!(trace.complete(id, true).is_none());
        let next = receive(&trace);
        assert!(trace.complete(next, true).is_some());
    }

    #[test]
    fn callbacks_do_not_extend_the_stream_lifetime() {
        let stream = Rc::new(Trace::default());
        let id = receive(&stream);
        let callback = Rc::downgrade(&stream);
        drop(stream);
        assert!(Trace::finish(&callback, &callback, id, true).is_none());
    }

    #[test]
    fn a_replacement_stream_cannot_acknowledge_an_old_callback_with_the_same_id() {
        let old = Rc::new(Trace::default());
        let replacement = Rc::new(Trace::default());
        let id = receive(&old);
        assert_eq!(receive(&replacement), id);
        let source = Rc::downgrade(&old);
        let current = Rc::downgrade(&replacement);
        assert!(Trace::finish(&source, &current, id, true).is_none());
        assert!(Trace::finish(&current, &current, id, true).is_some());
    }
}
