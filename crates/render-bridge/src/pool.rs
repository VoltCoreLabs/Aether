//! Experimental per-view ownership model. A release must follow GPU completion.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ticket {
    slot: usize,
    sequence: u64,
    generation: u64,
}

#[derive(Default)]
pub struct Pool {
    pending: [Option<Ticket>; 2],
    sequence: u64,
    generation: u64,
}

impl Pool {
    /// Skip production rather than overwrite a frame still owned by the consumer.
    pub fn acquire(&mut self) -> Option<Ticket> {
        let slot = self.pending.iter().position(Option::is_none)?;
        self.sequence = self.sequence.checked_add(1)?;
        let ticket = Ticket {
            slot,
            sequence: self.sequence,
            generation: self.generation,
        };
        self.pending[slot] = Some(ticket);
        Some(ticket)
    }
    pub fn current(&self, ticket: Ticket) -> bool {
        self.pending[ticket.slot] == Some(ticket) && ticket.generation == self.generation
    }
    pub fn release(&mut self, ticket: Ticket) -> bool {
        let slot = &mut self.pending[ticket.slot];
        if *slot != Some(ticket) {
            return false;
        }
        *slot = None;
        true
    }
    pub fn resize(&mut self) {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("generation exhausted");
    }
}
