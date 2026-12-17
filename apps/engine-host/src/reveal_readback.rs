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
    VisibleRecovery { deadline: Instant },
    RecoveryExhausted,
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
    recovery_limit: Duration,
    reply: Reply<T>,
    phase: Phase,
}

impl<T> Readback<T> {
    pub(super) fn new(mark: RevealMark, now: Instant, limit: Duration, reply: Reply<T>) -> Self {
        Self {
            mark,
            deadline: now + limit,
            recovery_limit: limit,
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
        let deadline = match self.phase {
            Phase::Current | Phase::CancelledDraining => self.deadline,
            Phase::VisibleRecovery { deadline } => deadline,
            Phase::Quarantined | Phase::RecoveryExhausted => return None,
        };
        Some(deadline.saturating_duration_since(now))
    }

    pub(super) fn advance(
        &mut self,
        now: Instant,
        visible: Option<Binding>,
        visible_mark: Option<RevealMark>,
        paint: impl FnOnce(bool) -> io::Result<()>,
    ) -> io::Result<RevealStep<T>> {
        let exact_visible = visible == Some(self.mark.binding);
        if self.phase == Phase::Current && (!exact_visible || visible_mark != Some(self.mark)) {
            self.phase = Phase::CancelledDraining;
        }
        let current = self.phase == Phase::Current;
        let awaiting_pixels = self.reply.borrow().is_none();
        let mut entered_quarantine = false;
        if awaiting_pixels && Rc::strong_count(&self.reply) > 1 {
            if self.phase == Phase::CancelledDraining && now >= self.deadline {
                self.phase = Phase::Quarantined;
                entered_quarantine = true;
            }
            if self.phase == Phase::Quarantined && exact_visible {
                // A returning WebView needs one chance to service the old
                // producer. No later visibility event can renew this budget.
                self.phase = Phase::VisibleRecovery {
                    deadline: now + self.recovery_limit,
                };
                entered_quarantine = false;
            }
            let can_paint = match self.phase {
                Phase::Current | Phase::CancelledDraining => now < self.deadline,
                Phase::VisibleRecovery { deadline } if now >= deadline => {
                    self.phase = Phase::RecoveryExhausted;
                    entered_quarantine = true;
                    false
                }
                Phase::VisibleRecovery { .. } => exact_visible,
                Phase::Quarantined | Phase::RecoveryExhausted => false,
            };
            if can_paint {
                paint(current)?;
            }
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
        if current && now >= self.deadline {
            return Ok(RevealStep::Expired);
        }
        if entered_quarantine {
            return Ok(RevealStep::Quarantined);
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
        let mut pending = Readback::new(a, now, limit, reply);
        assert!(matches!(
            pending
                .advance(now, Some(a.binding), Some(a), |current| {
                    assert!(current);
                    Ok(())
                })
                .unwrap(),
            RevealStep::Pending
        ));
        assert!(matches!(
            pending
                .advance(now, None, None, |current| {
                    assert!(!current);
                    Ok(())
                })
                .unwrap(),
            RevealStep::Pending
        ));
        assert_eq!(pending.next_wake(now), Some(limit));
        assert!(matches!(
            pending
                .advance(now + limit, None, None, |_| panic!(
                    "no paint beyond deadline"
                ))
                .unwrap(),
            RevealStep::Quarantined
        ));
        assert_eq!(pending.next_wake(now + limit), None);
        assert!(pending.blocks_frame(a.binding, 0, pair_limit));
        assert!(pending.blocks_frame(b.binding, resized_a, pair_limit));
        assert!(!pending.blocks_frame(b.binding, 0, pair_limit));

        let next_show = mark(Slot::A, 2);
        let replacement = Binding {
            surface: Surface {
                view: View {
                    generation: BindingGeneration::new(2).unwrap(),
                    ..a.binding.surface.view
                },
                ..a.binding.surface
            },
            ..a.binding
        };
        let wrong_extent = Binding {
            extent: b.binding.extent,
            ..a.binding
        };
        for wrong_binding in [b.binding, replacement, wrong_extent] {
            assert!(matches!(
                pending
                    .advance(now + limit, Some(wrong_binding), Some(next_show), |_| {
                        panic!("a different slot, binding or extent cannot drain A")
                    })
                    .unwrap(),
                RevealStep::Pending
            ));
        }
        producer.replace(Some(10));
        drop(producer);
        assert!(matches!(
            pending
                .advance(
                    now + limit,
                    Some(next_show.binding),
                    Some(next_show),
                    |_| panic!("already retired by producer")
                )
                .unwrap(),
            RevealStep::Retired
        ));

        let fresh = Reply::default();
        let fresh_producer = Rc::clone(&fresh);
        let mut new_request = Readback::new(next_show, now + limit, limit, fresh);
        assert!(matches!(
            new_request
                .advance(
                    now + limit,
                    Some(next_show.binding),
                    Some(next_show),
                    |current| {
                        assert!(current);
                        fresh_producer.replace(Some(20));
                        Ok(())
                    }
                )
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
            let mut pending = Readback::new(a, now, Duration::from_secs(10), reply);
            if completes_with_error {
                producer.replace(Some(Err(io::Error::other("old readback"))));
            }
            drop(producer);
            assert!(matches!(
                pending
                    .advance(now, None, None, |_| panic!("callback is already gone"))
                    .unwrap(),
                RevealStep::Retired
            ));
        }
    }

    #[test]
    fn exact_visibility_gets_one_recovery_deadline_without_a_show_mark() {
        let start = Instant::now();
        let limit = Duration::from_secs(10);
        let a = mark(Slot::A, 1);
        let reply = Reply::<()>::default();
        let producer = Rc::clone(&reply);
        let mut pending = Readback::new(a, start, limit, reply);
        let expired = start + limit;
        assert!(matches!(
            pending
                .advance(expired, None, None, |_| panic!("hidden past deadline"))
                .unwrap(),
            RevealStep::Quarantined
        ));

        let visible = expired + limit;
        let mut recovery_paints = 0;
        assert!(matches!(
            pending
                .advance(visible, Some(a.binding), None, |publishing| {
                    assert!(!publishing);
                    recovery_paints += 1;
                    Ok(())
                })
                .unwrap(),
            RevealStep::Pending
        ));
        assert_eq!(recovery_paints, 1);
        assert_eq!(pending.next_wake(visible), Some(limit));
        let hidden_again = visible + limit / 2;
        assert!(matches!(
            pending
                .advance(hidden_again, None, None, |_| panic!(
                    "no hidden recovery extension"
                ))
                .unwrap(),
            RevealStep::Pending
        ));
        assert_eq!(pending.next_wake(hidden_again), Some(limit / 2));
        let spent = visible + limit;
        assert!(matches!(
            pending
                .advance(spent, Some(a.binding), Some(mark(Slot::A, 3)), |_| {
                    panic!("another Show cannot renew the deadline")
                })
                .unwrap(),
            RevealStep::Quarantined
        ));
        assert!(matches!(
            pending
                .advance(spent + limit, Some(a.binding), None, |_| panic!(
                    "already spent"
                ))
                .unwrap(),
            RevealStep::Pending
        ));
        assert_eq!(pending.next_wake(spent + limit), None);
        drop(producer);
        assert!(matches!(
            pending
                .advance(spent + limit, None, None, |_| panic!(
                    "producer dropped on close"
                ))
                .unwrap(),
            RevealStep::Retired
        ));
    }

    #[test]
    fn current_reveal_keeps_timeout_and_missing_producer_distinct() {
        let now = Instant::now();
        let a = mark(Slot::A, 1);
        let reply = Reply::<()>::default();
        let producer = Rc::clone(&reply);
        let mut pending = Readback::new(a, now, Duration::ZERO, reply);
        assert!(matches!(
            pending
                .advance(now, Some(a.binding), Some(a), |_| panic!("expired"))
                .unwrap(),
            RevealStep::Expired
        ));
        drop(producer);
        assert!(matches!(
            pending
                .advance(now, Some(a.binding), Some(a), |_| panic!(
                    "producer dropped"
                ))
                .unwrap(),
            RevealStep::Lost
        ));
    }
}
