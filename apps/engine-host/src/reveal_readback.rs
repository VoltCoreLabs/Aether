//! Each unpublished AE02 reveal readback owns its slot and buffer capacity until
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

#[derive(Clone, Copy)]
pub(super) enum RevealPolicy {
    ReturningOnly,
    FirstSplitPeer,
}

/// Keep a mark only while its exact surface is visible. First reveal of the
/// newly enabled split peer uses the same fence as a previously shown view.
pub(super) fn reveal_after_visibility_change(
    policy: RevealPolicy,
    previous: Option<RevealMark>,
    before: Option<Binding>,
    visible: Option<Binding>,
    published: Option<Binding>,
    visibility: &mut u64,
) -> io::Result<Option<RevealMark>> {
    let Some(binding) = visible else {
        return Ok(None);
    };
    // A closed slot may still have the prior incarnation's publication.
    // It does not establish readiness for the same slot's newer binding.
    let needs_fence = published == Some(binding)
        || (matches!(policy, RevealPolicy::FirstSplitPeer)
            && published.is_none_or(|last| {
                last.surface.view.slot == binding.surface.view.slot
                    && last.surface.view.generation < binding.surface.view.generation
            }));
    if before.is_none() && needs_fence {
        *visibility = visibility
            .checked_add(1)
            .ok_or_else(|| io::Error::other("AE02 visibility identity exhausted"))?;
        return Ok(Some(RevealMark {
            binding,
            visibility: *visibility,
        }));
    }
    Ok(previous.filter(|mark| mark.binding == binding))
}

/// Closing a peer may preserve an existing mark, but never starts a reveal.
pub(super) fn retain_reveal_on_close(
    mark: Option<RevealMark>,
    before: Option<Binding>,
    visible: Option<Binding>,
) -> Option<RevealMark> {
    mark.filter(|mark| before == Some(mark.binding) && visible == before)
}

/// Unpublished callbacks cannot be ACKed. They still occupy their own slot and
/// share the same byte budget as the old leases until the producer is done.
pub(super) fn blocks_frame<T>(
    pending: &[Option<Readback<T>>; 2],
    candidate: Binding,
    leased: usize,
    limit: usize,
) -> bool {
    if pending
        .iter()
        .flatten()
        .any(|readback| readback.mark.binding.surface.view.slot == candidate.surface.view.slot)
    {
        return true;
    }
    pending
        .iter()
        .flatten()
        .try_fold(leased, |bytes, readback| {
            bytes.checked_add(readback.mark.binding.extent.rgba_bytes())
        })
        .and_then(|bytes| bytes.checked_add(candidate.extent.rgba_bytes()))
        .is_none_or(|bytes| bytes > limit)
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
    use render_bridge::split::{
        BindingGeneration, Command, FrameCredits, FrameKey, FrameSequence, FrameTag, Message,
        SessionId, SizeGeneration, Slot, View,
    };
    use std::num::NonZeroUsize;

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
    fn only_a_hidden_to_visible_exact_published_binding_starts_a_reveal() {
        let a = mark(Slot::A, 1).binding;
        let wrong_extent = Binding {
            extent: mark(Slot::B, 1).binding.extent,
            ..a
        };
        let wrong_size = Binding {
            surface: Surface {
                size: SizeGeneration::new(1).unwrap(),
                ..a.surface
            },
            ..a
        };
        let wrong_view = Binding {
            surface: Surface {
                view: View {
                    generation: BindingGeneration::new(2).unwrap(),
                    ..a.surface.view
                },
                ..a.surface
            },
            ..a
        };
        let mut visibility = 0;
        for previous in [None, Some(wrong_extent), Some(wrong_size), Some(wrong_view)] {
            assert!(
                reveal_after_visibility_change(
                    RevealPolicy::ReturningOnly,
                    None,
                    None,
                    Some(a),
                    previous,
                    &mut visibility
                )
                .unwrap()
                .is_none()
            );
        }
        assert!(
            reveal_after_visibility_change(
                RevealPolicy::ReturningOnly,
                None,
                Some(a),
                Some(a),
                Some(a),
                &mut visibility
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(visibility, 0);
        let fresh = reveal_after_visibility_change(
            RevealPolicy::ReturningOnly,
            None,
            None,
            Some(a),
            Some(a),
            &mut visibility,
        )
        .unwrap();
        assert!(fresh == Some(mark(Slot::A, 1)));
        assert_eq!(visibility, 1);
    }

    #[test]
    fn first_split_peer_cannot_publish_ordinary_pixels_before_its_ready_callback() {
        let a = mark(Slot::A, 1).binding;
        let peer = mark(Slot::B, 1);
        let mut visibility = 0;
        let next = |before, published, visibility: &mut u64| {
            reveal_after_visibility_change(
                RevealPolicy::FirstSplitPeer,
                None,
                before,
                Some(peer.binding),
                published,
                visibility,
            )
            .unwrap()
        };
        // Same pixels are not proof for a different surface, and an
        // already-visible view must not start a second screenshot.
        assert!(next(None, Some(a), &mut visibility).is_none());
        assert!(next(Some(peer.binding), None, &mut visibility).is_none());
        // Past geometry for the same open view is not a new incarnation.
        let mut old_size = peer.binding;
        old_size.surface.size = SizeGeneration::new(2).unwrap();
        assert!(next(None, Some(old_size), &mut visibility).is_none());
        let mark = next(None, None, &mut visibility).expect("fence the first visible split peer");
        assert!(mark == peer);

        let now = Instant::now();
        let reply = Reply::default();
        let mut pending = [
            None,
            Some(Readback::new(
                mark,
                now,
                Duration::from_secs(10),
                Rc::clone(&reply),
            )),
        ];
        let budget = 2 * peer.binding.extent.rgba_bytes();
        assert!(blocks_frame(&pending, peer.binding, 0, budget));
        assert!(!blocks_frame(&pending, a, 0, budget));

        let readback = pending[1].as_mut().unwrap();
        let paint = |current: bool| {
            assert!(current);
            Ok(())
        };
        assert!(matches!(
            readback
                .advance(now, Some(peer.binding), Some(mark), paint)
                .unwrap(),
            RevealStep::Pending,
        ));
        *reply.borrow_mut() = Some(17);
        assert!(matches!(
            readback
                .advance(now, Some(peer.binding), Some(mark), paint)
                .unwrap(),
            RevealStep::Ready(17),
        ));
    }

    #[test]
    fn reopened_split_peer_fences_first_pixels_despite_old_slot_publication() {
        let old = mark(Slot::B, 1);
        let mut reopened = old.binding;
        reopened.surface.view.generation = BindingGeneration::new(2).unwrap();
        let mut visibility = old.visibility;
        let new_mark = reveal_after_visibility_change(
            RevealPolicy::FirstSplitPeer,
            None,
            None,
            Some(reopened),
            Some(old.binding),
            &mut visibility,
        )
        .unwrap()
        .expect("a closed peer's pixels cannot satisfy the reopened peer");
        assert!(
            new_mark
                == RevealMark {
                    binding: reopened,
                    visibility: 2,
                }
        );

        let unchanged = reveal_after_visibility_change(
            RevealPolicy::FirstSplitPeer,
            Some(new_mark),
            Some(reopened),
            Some(reopened),
            Some(reopened),
            &mut visibility,
        )
        .unwrap();
        assert!(unchanged == Some(new_mark));
        assert_eq!(visibility, 2);
    }

    #[test]
    fn hide_then_return_in_one_batch_cannot_publish_the_old_callback() {
        let a = mark(Slot::A, 1);
        let b = mark(Slot::B, 2);
        let mut visibility = 2;
        let hidden = reveal_after_visibility_change(
            RevealPolicy::ReturningOnly,
            Some(a),
            Some(a.binding),
            None,
            Some(a.binding),
            &mut visibility,
        )
        .unwrap();
        assert!(hidden.is_none());
        let unchanged = reveal_after_visibility_change(
            RevealPolicy::ReturningOnly,
            Some(b),
            Some(b.binding),
            Some(b.binding),
            Some(b.binding),
            &mut visibility,
        )
        .unwrap();
        assert!(unchanged == Some(b));
        let returned = reveal_after_visibility_change(
            RevealPolicy::ReturningOnly,
            hidden,
            None,
            Some(a.binding),
            Some(a.binding),
            &mut visibility,
        )
        .unwrap();
        assert!(returned == Some(mark(Slot::A, 3)));

        let now = Instant::now();
        let reply = Reply::default();
        let producer = Rc::clone(&reply);
        let mut pending = Readback::new(a, now, Duration::from_secs(10), reply);
        producer.replace(Some(10));
        assert!(matches!(
            pending
                .advance(now, Some(a.binding), returned, |_| panic!(
                    "already completed"
                ))
                .unwrap(),
            RevealStep::Retired
        ));
    }

    #[test]
    fn closing_a_peer_preserves_reselection_before_ack_or_during_readback() {
        let a = mark(Slot::A, 1);
        let b = mark(Slot::B, 2);
        let session = SessionId::new(1).unwrap();
        let key = |sequence| FrameKey {
            session,
            tag: FrameTag {
                surface: a.binding.surface,
                sequence: FrameSequence::new(sequence).unwrap(),
            },
        };
        let limit = NonZeroUsize::new(2 * a.binding.extent.rgba_bytes()).unwrap();
        let now = Instant::now();
        for close_before_ack in [true, false] {
            let mut credits = FrameCredits::new(session, limit);
            credits.reserve(key(1), a.binding.extent).unwrap();
            let mut visibility = 0;
            let selected = reveal_after_visibility_change(
                RevealPolicy::ReturningOnly,
                None,
                None,
                Some(a.binding),
                Some(a.binding),
                &mut visibility,
            )
            .unwrap();
            assert!(selected == Some(a));

            let mut live_mark = selected;
            if close_before_ack {
                live_mark = retain_reveal_on_close(live_mark, Some(a.binding), Some(a.binding));
                assert_eq!(
                    credits.check(key(2), a.binding.extent).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
            }
            assert!(credits.acknowledge(&Message {
                session,
                body: Command::FrameAck(key(1).tag),
            }));
            assert!(credits.check(key(2), a.binding.extent).is_ok());
            let reply = Reply::default();
            let producer = Rc::clone(&reply);
            let mut pending = Readback::new(a, now, Duration::from_secs(10), reply);
            if !close_before_ack {
                live_mark = retain_reveal_on_close(live_mark, Some(a.binding), Some(a.binding));
            }
            assert!(live_mark == Some(a));
            assert!(retain_reveal_on_close(Some(b), Some(b.binding), None).is_none());
            assert!(matches!(
                pending
                    .advance(now, Some(a.binding), live_mark, |current| {
                        assert!(current, "Close(B) must not cancel A's existing readback");
                        producer.replace(Some(20));
                        Ok(())
                    })
                    .unwrap(),
                RevealStep::Ready(20)
            ));
        }
    }

    #[test]
    fn close_clears_changed_surfaces_and_does_not_create_new_marks() {
        let a = mark(Slot::A, 1);
        let changed_extent = Binding {
            extent: mark(Slot::B, 2).binding.extent,
            ..a.binding
        };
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
        for visible in [None, Some(changed_extent), Some(replacement)] {
            assert!(retain_reveal_on_close(Some(a), Some(a.binding), visible).is_none());
        }
        assert!(retain_reveal_on_close(Some(a), None, Some(a.binding)).is_none());
        assert!(retain_reveal_on_close(None, None, Some(a.binding)).is_none());
    }

    #[test]
    fn pending_callbacks_use_the_shared_budget_without_blocking_a_free_peer_slot() {
        let a = mark(Slot::A, 1);
        let b = mark(Slot::B, 2);
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        let slot_bytes = a.binding.extent.rgba_bytes();
        let pair_bytes = 2 * slot_bytes;
        let reply_a = Reply::<u8>::default();
        let producer_a = Rc::clone(&reply_a);
        let mut pending = [Some(Readback::new(a, now, limit, reply_a)), None];

        let session = SessionId::new(1).unwrap();
        let key = |sequence| FrameKey {
            session,
            tag: FrameTag {
                surface: b.binding.surface,
                sequence: FrameSequence::new(sequence).unwrap(),
            },
        };
        let mut credits = FrameCredits::new(session, NonZeroUsize::new(pair_bytes).unwrap());
        credits.reserve(key(1), b.binding.extent).unwrap();
        let ack = |tag| Message {
            session,
            body: Command::FrameAck(tag),
        };
        assert!(!credits.acknowledge(&ack(key(2).tag)));
        assert!(blocks_frame(
            &pending,
            b.binding,
            credits.in_flight_bytes(),
            pair_bytes
        ));
        assert!(credits.acknowledge(&ack(key(1).tag)));
        assert!(!blocks_frame(
            &pending,
            b.binding,
            credits.in_flight_bytes(),
            pair_bytes
        ));
        assert!(blocks_frame(
            &pending,
            a.binding,
            credits.in_flight_bytes(),
            pair_bytes
        ));

        let reply_b = Reply::<u8>::default();
        let producer_b = Rc::clone(&reply_b);
        pending[1] = Some(Readback::new(b, now, limit, reply_b));
        assert!(blocks_frame(&pending, b.binding, 0, pair_bytes));
        producer_b.replace(Some(20));
        let mut ready_b = pending[1].take().unwrap();
        assert!(matches!(
            ready_b
                .advance(now, Some(b.binding), Some(b), |_| panic!(
                    "already completed"
                ))
                .unwrap(),
            RevealStep::Ready(20)
        ));
        assert!(!blocks_frame(&pending, b.binding, 0, pair_bytes));
        credits.reserve(key(2), b.binding.extent).unwrap();
        assert_eq!(credits.in_flight_bytes(), slot_bytes);
        assert!(blocks_frame(
            &pending,
            a.binding,
            credits.in_flight_bytes(),
            pair_bytes
        ));
        drop(producer_a);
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
        let mut slots = [Some(pending), None];
        assert!(blocks_frame(&slots, a.binding, 0, pair_limit));
        assert!(blocks_frame(&slots, b.binding, resized_a, pair_limit));
        assert!(!blocks_frame(&slots, b.binding, 0, pair_limit));
        let mut pending = slots[0].take().unwrap();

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
