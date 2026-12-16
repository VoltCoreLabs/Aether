//! Two local WebViews sharing one Servo, with only the selected surface exposed.
//! This is an opt-in switching experiment, not split rendering or separate profiles.

use super::{Engine, Event, Probe};
use browser_engine::BrowserEngine;
use servo::{RenderingContext, SoftwareRenderingContext, WebView};
use std::mem::{replace, swap};
use std::num::NonZeroU16;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    First,
    Second,
}

struct Parked {
    view: WebView,
    probe: Rc<Probe>,
    context: Rc<dyn RenderingContext>,
    size: (u32, u32),
}

/// Both documents use the same fixed local origin. Only the selected document
/// accepts input or supplies frames; switching preserves its peer's DOM.
pub struct LocalViewPair {
    // Drop the parked WebView before its Servo owner, including on early return.
    parked: Parked,
    engine: Engine,
    selected: Slot,
}

impl LocalViewPair {
    /// Like `create()`, start one Servo in a fresh host process.
    pub fn open(port: NonZeroU16) -> Result<Self, &'static str> {
        let mut engine = super::create();
        #[cfg(any(windows, target_os = "linux"))]
        if engine._host.is_some() {
            engine.shutdown();
            return Err("local view pairs require software rendering");
        }

        // Open the initially hidden peer using the same builder, delegate and
        // origin checks as the active view. Both use the shared event-loop wake.
        engine.open_local(port);
        engine.hide();
        let other = SoftwareRenderingContext::new(engine.size.into())
            .map_err(|_| "create second local surface")?;
        other
            .make_current()
            .map_err(|_| "activate second local surface")?;
        let parked = Parked {
            view: engine.view.take().expect("opened local view"),
            probe: engine.probe.clone(),
            context: replace(&mut engine.context, Rc::new(other)),
            size: engine.size,
        };
        engine.open_local(port);
        engine.show();
        Ok(Self {
            parked,
            engine,
            selected: Slot::First,
        })
    }

    pub fn selected(&self) -> Slot {
        self.selected
    }

    pub fn focused(&self, slot: Slot) -> bool {
        if self.selected == slot {
            self.engine.view.as_ref().is_some_and(WebView::focused)
        } else {
            self.parked.view.focused()
        }
    }

    /// The borrow prevents a switch during input or readback. There is no
    /// mutable access to replace a WebView or change the shared origin.
    pub fn active(&self) -> &Engine {
        &self.engine
    }

    pub fn select(&mut self, slot: Slot) -> Result<(), &'static str> {
        if self.selected == slot {
            return Ok(());
        }
        let parked = &mut self.parked;
        let active = &mut self.engine;
        parked
            .context
            .make_current()
            .map_err(|_| "activate parked local surface")?;
        active.hide();
        swap(&mut parked.view, active.view.as_mut().expect("paired view"));
        swap(&mut parked.probe, &mut active.probe);
        swap(&mut parked.context, &mut active.context);
        swap(&mut parked.size, &mut active.size);
        self.selected = slot;
        active.show();
        // Repaint even a static document after its surface was hidden.
        active.probe.frame.set(true);
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> bool {
        self.engine.resize(width, height, scale)
    }

    /// Pump both documents. Drain idle notifications separately so they cannot
    /// accumulate between switches or masquerade as active-view events.
    pub fn tick(&mut self) -> Result<Vec<Event>, &'static str> {
        self.engine.tick();
        self.engine
            .context
            .make_current()
            .map_err(|_| "activate selected local surface")?;
        Ok(self.parked.probe.events.take())
    }

    /// Drop the parked view and take ownership of the already selected engine.
    /// Its view, focus, document and rendering context remain in place.
    pub fn into_active(self) -> Engine {
        drop(self.parked);
        self.engine
    }

    pub fn shutdown(self) {
        drop(self.parked);
        self.engine.shutdown();
    }
}
