//! Native WebContent geometry. Servo receives physical coordinates only after
//! the pointer passes the same rounded-rectangle test used for presentation.
use gpui::{Bounds, Pixels, Point};

#[path = "viewport_measurement.rs"]
mod measurement;

pub(super) use measurement::SurfaceMeasurement;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Viewport {
    pub(super) inset: f32,
    pub(super) radius: f32,
}

impl Viewport {
    pub(super) const COMPACT: Self = Self {
        inset: 4.,
        radius: 10.,
    };
    pub(super) const SOFT: Self = Self {
        inset: 8.,
        radius: 14.,
    };
    pub(super) const SPACIOUS: Self = Self {
        inset: 16.,
        radius: 20.,
    };
    pub(super) const FLUSH: Self = Self {
        inset: 0.,
        radius: 0.,
    };

    pub(super) fn from_preference(value: Option<&str>) -> Self {
        match value {
            Some("compact") => Self::COMPACT,
            Some("spacious") => Self::SPACIOUS,
            Some("flush") => Self::FLUSH,
            _ => Self::SOFT,
        }
    }

    pub(super) fn for_window(self, fullscreen: bool) -> Self {
        if fullscreen { Self::FLUSH } else { self }
    }

    pub(super) fn pointer(
        self,
        bounds: Bounds<Pixels>,
        pos: Point<Pixels>,
        scale: f32,
    ) -> Option<(f32, f32)> {
        if !bounds.contains(&pos) {
            return None;
        }
        let offset = pos - bounds.origin;
        let x = f32::from(offset.x);
        let y = f32::from(offset.y);
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        let radius = self.radius.min(width.min(height) / 2.);
        let dx = x - x.clamp(radius, width - radius);
        let dy = y - y.clamp(radius, height - radius);
        if dx * dx + dy * dy > radius * radius {
            return None;
        }
        Some((x * scale, y * scale))
    }
}
