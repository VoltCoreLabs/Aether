//! In-process routing of frames captured for the selected local view.
//!
//! The producer retains the activation it was given and stamps the frame when
//! it is received, before queuing it. It must not stamp an older frame with
//! whichever view is selected when the consumer sees it. These are not wire
//! tokens or evidence of GPU buffer ownership.

use std::{num::NonZeroU64, sync::Arc};

use crate::registry::{Binding, EngineEpoch, Registry};

#[derive(Debug)]
struct CaptureRoute {
    binding: Binding,
    epoch: EngineEpoch,
    number: NonZeroU64,
}

/// One activation of a live binding. Returning to the same binding produces a
/// fresh token, as does selecting it in a different presentation.
#[derive(Clone, Debug)]
pub struct Activation(Arc<CaptureRoute>);

impl Activation {
    pub fn binding(&self) -> Binding {
        self.0.binding
    }

    pub fn engine_epoch(&self) -> EngineEpoch {
        self.0.epoch
    }

    /// The activation's number within its own presentation.
    pub fn number(&self) -> NonZeroU64 {
        self.0.number
    }

    /// Capture metadata before handing off the frame. Sequence numbers are
    /// strictly increasing within this activation; dropping frames is allowed.
    pub fn stamp(&self, sequence: NonZeroU64) -> FrameStamp {
        FrameStamp {
            activation: self.clone(),
            sequence,
        }
    }
}

/// Routing metadata only. Surface and pixel-buffer lifetime remain separate.
#[derive(Clone, Debug)]
pub struct FrameStamp {
    activation: Activation,
    sequence: NonZeroU64,
}

impl FrameStamp {
    pub fn activation(&self) -> &Activation {
        &self.activation
    }

    pub fn sequence(&self) -> NonZeroU64 {
        self.sequence
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActivationError {
    StaleBinding,
    Exhausted,
}

struct Active {
    activation: Activation,
    last_sequence: Option<NonZeroU64>,
}

/// The current frame destination for one presentation.
#[derive(Default)]
pub struct Presentation {
    last_activation: u64,
    active: Option<Active>,
}

impl Presentation {
    /// Activate a binding that this registry still owns. Call after the view
    /// selection succeeds, and pass the returned token to its frame producer.
    pub fn activate(
        &mut self,
        registry: &Registry,
        binding: Binding,
    ) -> Result<Activation, ActivationError> {
        if registry.lookup(binding.view()) != Some(binding) {
            return Err(ActivationError::StaleBinding);
        }
        let Some(number) = self
            .last_activation
            .checked_add(1)
            .and_then(NonZeroU64::new)
        else {
            self.deactivate();
            return Err(ActivationError::Exhausted);
        };
        self.last_activation = number.get();
        let activation = Activation(Arc::new(CaptureRoute {
            binding,
            epoch: registry.engine_epoch(),
            number,
        }));
        self.active = Some(Active {
            activation: activation.clone(),
            last_sequence: None,
        });
        Ok(activation)
    }

    /// Stop accepting frames until another activation. The counter is retained.
    pub fn deactivate(&mut self) {
        self.active = None;
    }

    /// Accept a capture only for the current live activation, and only if it
    /// advances the last accepted sequence.
    pub fn accept(&mut self, registry: &Registry, stamp: &FrameStamp) -> bool {
        let Some(active) = &mut self.active else {
            return false;
        };
        let route = &stamp.activation.0;
        // A queued stamp keeps its own route alive. Two presenters with the
        // same binding, epoch, and counter still have different activations.
        if !Arc::ptr_eq(&active.activation.0, route)
            || registry.engine_epoch() != route.epoch
            || registry.lookup(route.binding.view()) != Some(route.binding)
            || active
                .last_sequence
                .is_some_and(|last| last >= stamp.sequence)
        {
            return false;
        }
        active.last_sequence = Some(stamp.sequence);
        true
    }
}
