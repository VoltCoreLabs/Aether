//! The one unpublished AE02 reveal readback still owns buffer capacity until
//! its producer replies or drops the callback, even after visibility changes.
use render_bridge::split::{Extent, Surface};
use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Binding {
    pub(super) surface: Surface,
    pub(super) extent: Extent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RevealMark {
    pub(super) binding: Binding,
    pub(super) visibility: u64,
}

pub(super) type Reply<T> = Rc<RefCell<Option<T>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Current,
    CancelledDraining,
    Quarantined,
}

pub(super) enum RevealStep<T> {
    Pending,
    Quarantined,
    Retired,
    Ready(T),
    Lost,
    Expired,
}

pub(super) struct Readback<T> {
    pub(super) mark: RevealMark,
    deadline: Instant,
    reply: Reply<T>,
    phase: Phase,
}

impl<T> Readback<T> {
    pub(super) fn new(mark: RevealMark, deadline: Instant, reply: Reply<T>) -> Self {
        Self {
            mark,
            deadline,
            reply,
            phase: Phase::Current,
        }
    }

    pub(super) fn blocks_frame(&self, candidate: Binding, leased: usize, limit: usize) -> bool {
        let binding = self.mark.binding;
        binding.surface.view.slot == candidate.surface.view.slot
            || leased + binding.extent.rgba_bytes() + candidate.extent.rgba_bytes() > limit
    }

    pub(super) fn next_wake(&self, now: Instant) -> Option<Duration> {
        (self.phase != Phase::Quarantined).then(|| self.deadline.saturating_duration_since(now))
    }

    pub(super) fn advance(
        &mut self,
        now: Instant,
        visible_mark: Option<RevealMark>,
        paint: impl FnOnce(bool) -> io::Result<()>,
    ) -> io::Result<RevealStep<T>> {
        if self.phase == Phase::Current && visible_mark != Some(self.mark) {
            self.phase = Phase::CancelledDraining;
        }
        let current = self.phase == Phase::Current;
        let awaiting_pixels = self.reply.borrow().is_none();
        if self.phase != Phase::Quarantined
            && now < self.deadline
            && awaiting_pixels
            && Rc::strong_count(&self.reply) > 1
        {
            paint(current)?;
        }
        if let Some(result) = self.reply.borrow_mut().take() {
            return Ok(if current {
                RevealStep::Ready(result)
            } else {
                RevealStep::Retired
            });
        }
        if Rc::strong_count(&self.reply) == 1 {
            // The producer callback went away without sending pixels.
            return Ok(if current {
                RevealStep::Lost
            } else {
                RevealStep::Retired
            });
        }
        if now >= self.deadline {
            if current {
                return Ok(RevealStep::Expired);
            }
            if self.phase == Phase::CancelledDraining {
                self.phase = Phase::Quarantined;
                return Ok(RevealStep::Quarantined);
            }
        }
        Ok(RevealStep::Pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::split::{BindingGeneration, SizeGeneration, Slot, View};

    fn mark(slot: Slot, visibility: u64) -> RevealMark {
        RevealMark {
            binding: Binding {
                surface: Surface {
                    view: View {
                        slot,
                        generation: BindingGeneration::new(1).unwrap(),
                    },
                    size: SizeGeneration::new(if slot == Slot::A { 2 } else { 1 }).unwrap(),
                },
                extent: if slot == Slot::A {
                    Extent::new(640, 90).unwrap()
                } else {
                    Extent::new(320, 180).unwrap()
                },
            },
            visibility,
        }
    }

    #[test]
    fn cancelled_reveal_quarantines_only_a_and_does_not_publish_late_pixels() {
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        let a = mark(Slot::A, 1);
        let b = mark(Slot::B, 1);
        let resized_a = a.binding.extent.rgba_bytes();
        let pair_limit = 2 * resized_a;
        let reply = Reply::default();
        let producer = Rc::clone(&reply);
        let mut pending = Readback::new(a, now + limit, reply);
        assert!(matches!(
            pending
                .advance(now, Some(a), |current| {
                    assert!(current);
                    Ok(())
                })
                .unwrap(),
            RevealStep::Pending
        ));
        assert!(matches!(
            pending
                .advance(now, None, |current| {
                    assert!(!current);
                    Ok(())
                })
                .unwrap(),
            RevealStep::Pending
        ));
        assert_eq!(pending.next_wake(now), Some(limit));
        assert!(matches!(
            pending
                .advance(now + limit, None, |_| panic!("no paint beyond deadline"))
                .unwrap(),
            RevealStep::Quarantined
        ));
        assert_eq!(pending.next_wake(now + limit), None);
        assert!(pending.blocks_frame(a.binding, 0, pair_limit));
        assert!(pending.blocks_frame(b.binding, resized_a, pair_limit));
        assert!(!pending.blocks_frame(b.binding, 0, pair_limit));

        let next_show = mark(Slot::A, 2);
        assert!(matches!(
            pending
                .advance(now + limit, Some(next_show), |_| panic!(
                    "no pump or restart in quarantine"
                ))
                .unwrap(),
            RevealStep::Pending
        ));
        producer.replace(Some(10));
        drop(producer);
        assert!(matches!(
            pending
                .advance(now + limit, Some(next_show), |_| panic!(
                    "already retired by producer"
                ))
                .unwrap(),
            RevealStep::Retired
        ));

        let fresh = Reply::default();
        let fresh_producer = Rc::clone(&fresh);
        let mut new_request = Readback::new(next_show, now + 2 * limit, fresh);
        assert!(matches!(
            new_request
                .advance(now + limit, Some(next_show), |current| {
                    assert!(current);
                    fresh_producer.replace(Some(20));
                    Ok(())
                })
                .unwrap(),
            RevealStep::Ready(20)
        ));
    }

    #[test]
    fn cancelled_reveal_retires_on_producer_drop_or_error() {
        let now = Instant::now();
        for completes_with_error in [true, false] {
            let a = mark(Slot::A, 1);
            let reply = Reply::<io::Result<()>>::default();
            let producer = Rc::clone(&reply);
            let mut pending = Readback::new(a, now + Duration::from_secs(10), reply);
            if completes_with_error {
                producer.replace(Some(Err(io::Error::other("old readback"))));
            }
            drop(producer);
            assert!(matches!(
                pending
                    .advance(now, None, |_| panic!("callback is already gone"))
                    .unwrap(),
                RevealStep::Retired
            ));
        }
    }

    #[test]
    fn current_reveal_keeps_timeout_and_missing_producer_distinct() {
        let now = Instant::now();
        let a = mark(Slot::A, 1);
        let reply = Reply::<()>::default();
        let producer = Rc::clone(&reply);
        let mut pending = Readback::new(a, now, reply);
        assert!(matches!(
            pending
                .advance(now, Some(a), |_| panic!("expired"))
                .unwrap(),
            RevealStep::Expired
        ));
        drop(producer);
        assert!(matches!(
            pending
                .advance(now, Some(a), |_| panic!("producer dropped"))
                .unwrap(),
            RevealStep::Lost
        ));
    }
}
