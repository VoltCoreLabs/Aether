//! Convert the actual WebContent layout to the physical viewport request.
//! This is an absolute wire-axis bound, not a per-session byte budget.
const WIRE_SIDE: u32 = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SurfaceMeasurement {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale_bits: u32,
}

impl SurfaceMeasurement {
    pub(crate) fn from_logical(width: f32, height: f32, scale: f32) -> Option<Self> {
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        let physical = |logical: f32| {
            let pixels = (logical * scale).round();
            (1. ..=WIRE_SIDE as f32)
                .contains(&pixels)
                .then_some(pixels as u32)
        };
        Some(Self {
            width: physical(width)?,
            height: physical(height)?,
            scale_bits: scale.to_bits(),
        })
    }

    pub(crate) fn key(self) -> (u32, u32, u32) {
        (self.width, self.height, self.scale_bits)
    }
}

#[cfg(test)]
mod tests {
    use super::SurfaceMeasurement;

    #[test]
    fn actual_logical_bounds_round_once_at_native_scale() {
        let measured = SurfaceMeasurement::from_logical(687., 561., 1.25).unwrap();
        assert_eq!(measured.key(), (859, 701, 1.25_f32.to_bits()));
    }

    #[test]
    fn equal_physical_extent_does_not_hide_a_dpi_change() {
        let a = SurfaceMeasurement::from_logical(100., 80., 1.).unwrap();
        let b = SurfaceMeasurement::from_logical(80., 64., 1.25).unwrap();
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_ne!(a.key(), b.key());
    }

    #[test]
    fn zero_nonfinite_or_excessive_geometry_cannot_be_sent() {
        for (width, height, scale) in [
            (0., 40., 1.),
            (-1., 40., 1.),
            (40., f32::NAN, 1.),
            (f32::INFINITY, 40., 1.),
            (40., 40., f32::INFINITY),
            (40., 40., f32::NAN),
            (40., 40., 0.),
            (40., 40., -1.),
            (0.25, 40., 1.),
            (4097., 40., 1.),
            (40., 2048.5, 2.),
        ] {
            assert!(SurfaceMeasurement::from_logical(width, height, scale).is_none());
        }
        let limit = SurfaceMeasurement::from_logical(2048., 1., 2.).unwrap();
        assert_eq!((limit.width, limit.height), (4096, 2));
    }
}
