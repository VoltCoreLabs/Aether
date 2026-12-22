//! Two local WebViews sharing one Servo, with optional simultaneous readback.
//! Both software surfaces use the same local origin, not separate profiles.

use super::{Engine, Event, FrameState, Probe};
use browser_engine::BrowserEngine;
use servo::{RenderingContext, SoftwareRenderingContext, WebView, WebViewBuilder};
use std::mem::{replace, swap};
use std::num::NonZeroU16;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    First,
    Second,
}

/// A single owned RGBA frame. Slot identity does not follow input focus.
pub struct SlotFrame {
    pub slot: Slot,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Why an existing engine could not acquire an inactive local peer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PeerOpenError {
    NoVisibleLocalView,
    NoLocalOrigin,
    RequiresSoftware,
    CreatePeerSurface,
    ActivatePeerSurface,
    RestoreActiveSurface,
}

struct Parked {
    view: WebView,
    probe: Rc<Probe>,
    context: Rc<dyn RenderingContext>,
    size: (u32, u32),
}

/// Only the selected document accepts input. In split mode its peer stays
/// visible but unfocused. Switching selection preserves both documents.
pub struct LocalViewPair {
    // Drop the parked WebView before its Servo owner, including on early return.
    parked: Parked,
    engine: Engine,
    selected: Slot,
    split: bool,
}

/// Held only by the AE02 owner on the Servo thread. The delegate holds a
/// weak reference so revocation needs neither a callback queue nor native IDs
/// on the wire. Dropping this receipt does not cancel the underlying traversal.
pub struct TraversalReceipt(Rc<NativeTraversal>);

pub(super) struct NativeTraversal {
    view: servo::WebViewId,
    id: servo::TraversalId,
    observed: std::cell::Cell<bool>,
}

impl NativeTraversal {
    pub(super) fn observe(&self, view: servo::WebViewId, id: servo::TraversalId) {
        if self.view == view && self.id == id {
            self.observed.set(true);
        }
    }
}

impl TraversalReceipt {
    pub fn processed(&self) -> bool {
        self.0.observed.get()
    }
}

#[derive(Clone, Copy)]
pub enum Direction {
    Back,
    Forward,
}

impl Engine {
    pub fn traverse_and_observe(&self, direction: Direction) -> Option<TraversalReceipt> {
        let view = self.visible_view()?;
        // Never displace an existing owner. The Constellation response is
        // delivered later by spin_event_loop, not reentrantly by go_back.
        if self.probe.traversal.borrow().upgrade().is_some() {
            return None;
        }
        let id = match direction {
            Direction::Back if view.can_go_back() => view.go_back(1),
            Direction::Forward if view.can_go_forward() => view.go_forward(1),
            _ => return None,
        };
        let wait = Rc::new(NativeTraversal {
            view: view.id(),
            id,
            observed: std::cell::Cell::new(false),
        });
        self.probe.traversal.replace(Rc::downgrade(&wait));
        Some(TraversalReceipt(wait))
    }

    /// Backing extent only when the local WebView can actually be painted.
    pub fn visible_local_extent(&self) -> Option<(u32, u32)> {
        self.visible_view().map(|_| self.size)
    }

    /// Configured device-pixel scale, not evidence of rendered pixels.
    pub fn visible_local_scale(&self) -> Option<f32> {
        self.visible_view().map(|view| view.hidpi_scale_factor().0)
    }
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
            split: false,
        })
    }

    /// Attach an inactive peer without replacing or navigating the existing view.
    /// On error the caller keeps the original engine. A failed restore of its
    /// active surface is reported separately; the graphics context may not be usable.
    pub fn from_active(engine: Engine) -> Result<Self, (Box<Engine>, PeerOpenError)> {
        let parked = match Self::stage_peer(&engine) {
            Ok(parked) => parked,
            Err(error) => return Err((Box::new(engine), error)),
        };
        Ok(Self {
            parked,
            engine,
            selected: Slot::First,
            split: false,
        })
    }

    fn stage_peer(engine: &Engine) -> Result<Parked, PeerOpenError> {
        let active = engine
            .visible_view()
            .ok_or(PeerOpenError::NoVisibleLocalView)?;
        let port = engine.local_port.ok_or(PeerOpenError::NoLocalOrigin)?;
        if !active
            .url()
            .is_some_and(|url| super::is_allowed_local_url(Some(port), &url))
        {
            return Err(PeerOpenError::NoLocalOrigin);
        }
        #[cfg(any(windows, target_os = "linux"))]
        if engine._host.is_some() {
            return Err(PeerOpenError::RequiresSoftware);
        }

        // Even a failed allocation may have switched the thread's context.
        let staged = Self::build_hidden_peer(engine, active, port);
        if engine.context.make_current().is_err() {
            drop(staged);
            return Err(PeerOpenError::RestoreActiveSurface);
        }
        staged
    }

    fn build_hidden_peer(
        engine: &Engine,
        active: &WebView,
        port: NonZeroU16,
    ) -> Result<Parked, PeerOpenError> {
        let size = engine.size;
        let context = Rc::new(
            SoftwareRenderingContext::new(size.into())
                .map_err(|_| PeerOpenError::CreatePeerSurface)?,
        );
        context
            .make_current()
            .map_err(|_| PeerOpenError::ActivatePeerSurface)?;
        let probe = Rc::new(Probe::default());
        probe.local_port.set(Some(port.get()));
        probe.hidden.set(true);
        let view = WebViewBuilder::new(&engine.engine, context.clone())
            .url(
                format!("http://127.0.0.1:{port}/")
                    .parse()
                    .expect("local URL"),
            )
            .hidpi_scale_factor(active.hidpi_scale_factor())
            .delegate(probe.clone())
            .build();
        view.set_focused(false);
        view.hide();
        Ok(Parked {
            view,
            probe,
            context,
            size,
        })
    }

    pub fn selected(&self) -> Slot {
        self.selected
    }

    /// Read the visibility set by the same adapter that issues Show/Hide.
    pub fn visible_slot_extent(&self, slot: Slot) -> Option<(u32, u32)> {
        if slot == self.selected {
            self.engine.visible_local_extent()
        } else {
            (!self.parked.probe.hidden.get()).then_some(self.parked.size)
        }
    }

    /// The scale belongs to this WebView, even when its slot is reselected.
    pub fn visible_slot_scale(&self, slot: Slot) -> Option<f32> {
        if self.selected == slot {
            self.engine.visible_local_scale()
        } else {
            (!self.parked.probe.hidden.get()).then(|| self.parked.view.hidpi_scale_factor().0)
        }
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

    /// Show both surfaces without moving input focus. The default, and the
    /// state after disabling split, is one visible and one parked WebView.
    /// Hide/Show via active() applies to both surfaces while split is enabled.
    pub fn set_split(&mut self, split: bool) -> Result<(), &'static str> {
        if split && self.engine.visible_view().is_none() {
            self.sync_peer_visibility();
            return Err("split requires a visible selected document");
        }
        self.split = split;
        self.sync_peer_visibility();
        Ok(())
    }

    // active() exposes the existing Engine visibility API. Mirror its state
    // before pumping Servo, changing selection or reading either surface.
    fn sync_peer_visibility(&self) {
        let peer = &self.parked;
        let hide = !self.split || self.engine.visible_view().is_none();
        if peer.probe.hidden.get() == hide {
            return;
        }
        if hide {
            peer.probe.hide_view(&peer.view);
        } else {
            peer.view.set_focused(false);
            peer.probe.hidden.set(false);
            peer.view.show();
            peer.probe.request_repaint();
            self.engine.probe.request_repaint();
        }
    }

    /// Take at most one current frame for the stable slot, without selecting it.
    /// Each view has one coalescing ready flag; the pair never queues pixel data.
    /// A hidden or unready view yields None; a failed ready read is an error.
    pub fn take_slot_frame(&mut self, slot: Slot) -> Result<Option<SlotFrame>, &'static str> {
        self.sync_peer_visibility();
        let ((width, height), pixels) = if slot == self.selected {
            (self.engine.size, self.engine.try_take_frame()?)
        } else {
            let peer = &self.parked;
            let frame = &peer.probe.frame;
            let visible = (!peer.probe.hidden.get()).then_some(&peer.view);
            let pixels = super::read_ready_frame(visible, frame, |view| {
                read_peer_in_context(
                    || peer.context.make_current(),
                    || super::read_view_frame(view, peer.context.as_ref(), peer.size, frame),
                    || self.engine.context.make_current(),
                )
            })?;
            (peer.size, pixels)
        };
        Ok(pixels.map(|rgba| SlotFrame {
            slot,
            width,
            height,
            rgba,
        }))
    }

    /// Change the selected view only after activating its rendering context.
    /// On activation failure keep the old selection and try to restore its
    /// context. A restore failure is reported separately.
    pub fn select(&mut self, slot: Slot) -> Result<(), &'static str> {
        if self.selected == slot {
            self.sync_peer_visibility();
            return Ok(());
        }
        activate_surface_with_rollback(
            || self.parked.context.make_current(),
            || self.engine.context.make_current(),
        )?;
        self.sync_peer_visibility();
        let parked = &mut self.parked;
        let active = &mut self.engine;
        if self.split {
            active.focus(false);
        } else {
            active.hide();
        }
        swap(&mut parked.view, active.view.as_mut().expect("paired view"));
        swap(&mut parked.probe, &mut active.probe);
        swap(&mut parked.context, &mut active.context);
        swap(&mut parked.size, &mut active.size);
        self.selected = slot;
        // A selection made while the entire split is hidden is not a Show.
        if !self.split || !active.probe.hidden.get() {
            active.show();
            active.probe.request_repaint();
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> bool {
        self.engine.resize(width, height, scale)
    }

    /// Resize one visible software slot without selecting or focusing it.
    pub fn resize_visible_slot(
        &mut self,
        slot: Slot,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<bool, &'static str> {
        if self.engine.visible_view().is_none() || !(0.5..=4.).contains(&scale) {
            return Ok(false);
        }
        if slot == self.selected {
            return Ok(self.resize(width, height, scale));
        }
        self.sync_peer_visibility();
        if self.parked.probe.hidden.get()
            || !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
        {
            return Ok(false);
        }
        self.with_parked_context(|| {
            let view = &self.parked.view;
            let mut factor = view.hidpi_scale_factor();
            factor.0 = scale;
            view.set_hidpi_scale_factor(factor);
            view.resize((width, height).into());
        })?;
        self.parked.size = (width, height);
        Ok(true)
    }

    /// The callback owns Servo's fenced pixels for the requested slot only.
    pub fn request_ready_slot_screenshot(
        &self,
        slot: Slot,
        reply: impl FnOnce(Option<servo::RgbaImage>) + 'static,
    ) -> bool {
        if slot == self.selected {
            return self.engine.request_ready_screenshot(reply);
        }
        if self.parked.probe.hidden.get() {
            return false;
        }
        self.parked
            .view
            .take_screenshot(None, |result| reply(result.ok()));
        true
    }

    /// Allow the fenced screenshot paint to run without another RGBA readback.
    pub fn paint_pending_slot_screenshot(&self, slot: Slot) -> Result<(), &'static str> {
        if slot == self.selected {
            self.engine.paint_pending_screenshot();
            return Ok(());
        }
        let peer = &self.parked;
        if peer.probe.hidden.get() {
            return Err("cannot paint a hidden split peer");
        }
        if peer.probe.frame.get() == FrameState::Ready {
            self.with_parked_context(|| {
                peer.probe.frame.set(FrameState::Consumed);
                peer.view.paint();
            })?;
        }
        Ok(())
    }

    /// Drive only an already requested, unpublished screenshot for the
    /// exact retained slot. This does not show, focus or present a hidden view.
    /// If the peer cannot be activated but the selected context still works,
    /// leave the cancelled request with its producer for bounded drain/cleanup.
    pub fn drain_slot_screenshot(&self, slot: Slot) -> Result<(), &'static str> {
        if slot == self.selected {
            self.engine.paint_pending_screenshot();
            return Ok(());
        }
        let peer = &self.parked;
        if peer.probe.frame.get() == FrameState::Ready {
            self.with_parked_context_if_available(|| {
                peer.probe.frame.set(FrameState::Consumed);
                peer.view.paint();
            })?;
        }
        Ok(())
    }

    fn with_parked_context(&self, work: impl FnOnce()) -> Result<(), &'static str> {
        self.with_parked_context_if_available(work)?
            .then_some(())
            .ok_or("activate split peer surface")
    }

    fn with_parked_context_if_available(&self, work: impl FnOnce()) -> Result<bool, &'static str> {
        let activated = self.parked.context.make_current().is_ok();
        if activated {
            work();
        }
        // An unsuccessful activation can also leave the selected context
        // non-current. Treat any failed restore as an unusable session.
        self.engine
            .context
            .make_current()
            .map_err(|_| "restore selected local surface")?;
        Ok(activated)
    }

    /// Pump both documents. Drain peer notifications separately so they cannot
    /// accumulate between switches or masquerade as active-view events.
    pub fn tick(&mut self) -> Result<Vec<Event>, &'static str> {
        self.sync_peer_visibility();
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

fn read_peer_in_context<T, E>(
    activate: impl FnOnce() -> Result<(), E>,
    read: impl FnOnce() -> Option<T>,
    restore: impl FnOnce() -> Result<(), E>,
) -> Result<Option<T>, &'static str> {
    let pixels = activate().map(|()| read());
    // Restore even if activation failed or the pixel read returned no image.
    restore().map_err(|_| "restore selected local surface")?;
    pixels.map_err(|_| "activate split peer surface")
}

fn activate_surface_with_rollback<E>(
    activate: impl FnOnce() -> Result<(), E>,
    restore: impl FnOnce() -> Result<(), E>,
) -> Result<(), &'static str> {
    if activate().is_ok() {
        return Ok(());
    }

    // A failed activation need not leave the previous GL context current.
    restore().map_err(|_| "restore selected local surface after failed switch")?;
    Err("activate parked local surface")
}

#[cfg(test)]
mod tests {
    use super::{activate_surface_with_rollback, read_peer_in_context};
    use std::cell::RefCell;

    fn peer_read(
        activated: bool,
        pixels: Option<[u8; 4]>,
        restored: bool,
    ) -> (Result<Option<[u8; 4]>, &'static str>, Vec<&'static str>) {
        let calls = RefCell::new(Vec::new());
        let result = read_peer_in_context(
            || {
                calls.borrow_mut().push("activate");
                activated.then_some(()).ok_or(())
            },
            || {
                calls.borrow_mut().push("read");
                pixels
            },
            || {
                calls.borrow_mut().push("restore");
                restored.then_some(()).ok_or(())
            },
        );
        (result, calls.into_inner())
    }

    #[test]
    fn restores_selected_surface_after_either_readback_outcome() {
        let pixels = Some([1, 2, 3, 255]);
        for captured in [pixels, None] {
            assert_eq!(
                peer_read(true, captured, true),
                (Ok(captured), vec!["activate", "read", "restore"])
            );
        }
    }

    #[test]
    fn peer_readback_does_not_hide_context_errors() {
        assert_eq!(
            peer_read(false, None, true),
            (
                Err("activate split peer surface"),
                vec!["activate", "restore"]
            )
        );
        assert_eq!(
            peer_read(true, None, false),
            (
                Err("restore selected local surface"),
                vec!["activate", "read", "restore"]
            )
        );
    }

    fn attempt(activate: bool, restore: bool) -> (Result<(), &'static str>, Vec<&'static str>) {
        let calls = RefCell::new(Vec::new());
        let result = activate_surface_with_rollback(
            || {
                calls.borrow_mut().push("activate");
                activate.then_some(()).ok_or(())
            },
            || {
                calls.borrow_mut().push("restore");
                restore.then_some(()).ok_or(())
            },
        );
        (result, calls.into_inner())
    }

    #[test]
    fn successful_activation_does_not_restore_previous_context() {
        assert_eq!(attempt(true, false), (Ok(()), vec!["activate"]));
    }

    #[test]
    fn failed_activation_restores_the_previous_context_and_reports_failure() {
        assert_eq!(
            attempt(false, true),
            (
                Err("activate parked local surface"),
                vec!["activate", "restore"]
            )
        );
    }

    #[test]
    fn failed_restore_is_distinct_from_a_failed_activation_with_rollback() {
        assert_eq!(
            attempt(false, false),
            (
                Err("restore selected local surface after failed switch"),
                vec!["activate", "restore"]
            )
        );
    }
}
