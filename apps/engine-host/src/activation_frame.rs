//! One outstanding opt-in frame observation for the selected local view.
use super::reveal_readback::RevealMark;
use render_bridge::split::{Change, RequestId, Surface};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) struct Ticket {
    pub(super) request: RequestId,
    pub(super) activation: RequestId,
    pub(super) mark: RevealMark,
    deadline: Instant,
}

#[derive(Default)]
pub(super) struct Activation {
    selected: Option<(RequestId, Surface)>,
    pending: Option<Ticket>,
}

impl Activation {
    /// Called only after an accepted topology command. Closing a hidden peer
    /// leaves the exactly same visible opening selected.
    pub(super) fn changed(
        &mut self,
        request: RequestId,
        change: Change,
        before: Option<Surface>,
        after: Option<Surface>,
    ) -> Option<Ticket> {
        if before == after && !matches!(change, Change::Select(_)) {
            return None;
        }
        self.selected = match change {
            Change::Open(_) | Change::Select(_) | Change::Close(_) => after.map(|s| (request, s)),
            _ => None,
        };
        self.pending.take()
    }

    /// Legacy focus can change the selected surface, but does not mint a
    /// request-backed activation. Focus/blur on the same surface preserves it.
    pub(super) fn focus_changed(
        &mut self,
        before: Option<Surface>,
        after: Option<Surface>,
    ) -> Option<Ticket> {
        if before == after {
            return None;
        }
        self.selected = None;
        self.pending.take()
    }

    pub(super) fn accepts(&self, activation: RequestId, target: Surface) -> bool {
        self.selected == Some((activation, target)) && self.pending.is_none()
    }

    pub(super) fn begin(
        &mut self,
        request: RequestId,
        activation: RequestId,
        mark: RevealMark,
        now: Instant,
        limit: Duration,
    ) {
        debug_assert!(self.accepts(activation, mark.binding.surface));
        self.pending = Some(Ticket {
            request,
            activation,
            mark,
            deadline: now + limit,
        });
    }

    pub(super) fn remaining(&self, now: Instant) -> Option<Duration> {
        self.pending
            .map(|ticket| ticket.deadline.saturating_duration_since(now))
    }

    pub(super) fn expire(&mut self, now: Instant) -> Option<Ticket> {
        self.pending.take_if(|ticket| now >= ticket.deadline)
    }

    pub(super) fn complete(&mut self, mark: RevealMark) -> Option<Ticket> {
        self.pending.take_if(|ticket| ticket.mark == mark)
    }
}

#[cfg(test)]
mod tests {
    use super::super::reveal_readback::Binding;
    use super::*;
    use render_bridge::split::{BindingGeneration, Extent, SizeGeneration, Slot, View};

    fn request(id: u64) -> RequestId {
        RequestId::new(id).unwrap()
    }

    fn binding(slot: Slot, generation: u64) -> Binding {
        Binding {
            surface: Surface {
                view: View {
                    slot,
                    generation: BindingGeneration::new(generation).unwrap(),
                },
                size: SizeGeneration::new(1).unwrap(),
            },
            extent: Extent::new(320, 180).unwrap(),
        }
    }

    #[test]
    fn exact_activation_changes_only_for_selected_topology_and_does_not_reuse_old_mark() {
        let a = binding(Slot::A, 1);
        let b = binding(Slot::B, 1);
        let mut current = Activation::default();
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        let old = RevealMark {
            binding: a,
            visibility: 1,
        };

        current.changed(
            request(1),
            Change::Open(a.surface.view),
            None,
            Some(a.surface),
        );
        current.changed(
            request(2),
            Change::Open(b.surface.view),
            Some(a.surface),
            Some(a.surface),
        );
        assert!(current.accepts(request(1), a.surface));
        current.begin(request(3), request(1), old, now, limit);
        assert!(!current.accepts(request(1), a.surface));
        assert_eq!(
            current
                .changed(
                    request(4),
                    Change::Select(b.surface.view),
                    Some(a.surface),
                    Some(b.surface)
                )
                .map(|ticket| ticket.request),
            Some(request(3))
        );
        current.changed(
            request(5),
            Change::Select(a.surface.view),
            Some(b.surface),
            Some(a.surface),
        );
        assert!(!current.accepts(request(1), a.surface));
        assert!(current.accepts(request(5), a.surface));
        let current_mark = RevealMark {
            visibility: 2,
            ..old
        };
        current.begin(request(6), request(5), current_mark, now, limit);
        assert!(current.complete(old).is_none());
        let ticket = current.complete(current_mark).unwrap();
        assert_eq!(
            (ticket.request, ticket.activation),
            (request(6), request(5))
        );
        assert!(current.complete(current_mark).is_none());

        current.changed(
            request(7),
            Change::Select(b.surface.view),
            Some(a.surface),
            Some(b.surface),
        );
        current.changed(
            request(8),
            Change::Close(b.surface.view),
            Some(b.surface),
            Some(a.surface),
        );
        assert!(!current.accepts(request(5), a.surface));
        assert!(current.accepts(request(8), a.surface));
        current.changed(
            request(9),
            Change::Close(a.surface.view),
            Some(a.surface),
            None,
        );
        let reopened = binding(Slot::A, 2).surface;
        current.changed(
            request(10),
            Change::Open(reopened.view),
            None,
            Some(reopened),
        );
        assert!(!current.accepts(request(10), a.surface));
        assert!(current.accepts(request(10), reopened));
    }

    #[test]
    fn legacy_focus_only_revokes_when_the_selected_surface_actually_changes() {
        let a = binding(Slot::A, 1);
        let b = binding(Slot::B, 1);
        let mut current = Activation::default();
        let mark = RevealMark {
            binding: a,
            visibility: 1,
        };
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        current.changed(
            request(1),
            Change::Open(a.surface.view),
            None,
            Some(a.surface),
        );
        assert!(
            current
                .focus_changed(Some(a.surface), Some(a.surface))
                .is_none()
        );
        assert!(current.accepts(request(1), a.surface));
        current.begin(request(2), request(1), mark, now, limit);
        assert!(
            current
                .focus_changed(Some(a.surface), Some(a.surface))
                .is_none()
        );
        assert_eq!(current.remaining(now), Some(limit));
        assert_eq!(
            current
                .focus_changed(Some(a.surface), Some(b.surface))
                .map(|ticket| ticket.request),
            Some(request(2))
        );
        assert!(current.complete(mark).is_none());
        assert!(!current.accepts(request(1), b.surface));

        assert!(
            current
                .focus_changed(Some(b.surface), Some(a.surface))
                .is_none()
        );
        assert!(!current.accepts(request(1), a.surface));
        current.changed(
            request(3),
            Change::Select(a.surface.view),
            Some(a.surface),
            Some(a.surface),
        );
        assert!(current.accepts(request(3), a.surface));
    }

    #[test]
    fn pending_budget_includes_waiting_for_credit_and_is_not_renewed_by_hidden_peer_close() {
        let a = binding(Slot::A, 1);
        let b = binding(Slot::B, 1);
        let mut current = Activation::default();
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        let mark = RevealMark {
            binding: a,
            visibility: 1,
        };
        current.changed(
            request(1),
            Change::Open(a.surface.view),
            None,
            Some(a.surface),
        );
        current.begin(request(2), request(1), mark, now, limit);
        assert!(
            current
                .changed(
                    request(3),
                    Change::Close(b.surface.view),
                    Some(a.surface),
                    Some(a.surface)
                )
                .is_none()
        );
        assert_eq!(
            current.remaining(now + Duration::from_secs(9)),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            current.expire(now + limit).map(|ticket| ticket.request),
            Some(request(2))
        );
        assert!(current.complete(mark).is_none());
        assert!(current.expire(now + limit).is_none());
    }
}
