//! Experimental per-view ownership model. A release must follow GPU completion.
//! Tickets are local to this process; they are not IPC or GPU handles.

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ticket {
    owner: u64,
    slot: usize,
    sequence: u64,
    generation: u64,
}

pub struct Pool {
    id: u64,
    stopped: bool,
    pending: [Option<Ticket>; 2],
    sequence: u64,
    generation: u64,
}

impl Default for Pool {
    fn default() -> Self {
        let id = NEXT_POOL_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("frame pool identity exhausted");
        Self {
            id,
            stopped: false,
            pending: [None; 2],
            sequence: 0,
            generation: 0,
        }
    }
}

impl Pool {
    /// Skip production rather than overwrite a frame still owned by the consumer.
    pub fn acquire(&mut self) -> Option<Ticket> {
        if self.stopped {
            return None;
        }
        let slot = self.pending.iter().position(Option::is_none)?;
        self.sequence = self.sequence.checked_add(1)?;
        let ticket = Ticket {
            owner: self.id,
            slot,
            sequence: self.sequence,
            generation: self.generation,
        };
        self.pending[slot] = Some(ticket);
        Some(ticket)
    }
    pub fn current(&self, ticket: Ticket) -> bool {
        !self.stopped
            && self.pending[ticket.slot] == Some(ticket)
            && ticket.generation == self.generation
    }
    pub fn release(&mut self, ticket: Ticket) -> bool {
        let slot = &mut self.pending[ticket.slot];
        if *slot != Some(ticket) {
            return false;
        }
        *slot = None;
        true
    }

    /// Permanently stop issuing and presenting frames. Keep outstanding tickets
    /// until the consumer releases them after completion, including across resize.
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    /// True only when stopped and no in-flight ticket remains. This does not
    /// wait on the GPU; the caller must keep processing completion events.
    pub fn is_drained(&self) -> bool {
        self.stopped && self.pending.iter().all(Option::is_none)
    }

    pub fn resize(&mut self) {
        if self.stopped {
            return;
        }
        self.generation = self
            .generation
            .checked_add(1)
            .expect("generation exhausted");
    }
}
