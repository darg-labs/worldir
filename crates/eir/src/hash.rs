//! Quantisation and canonical hashing.
//!
//! Every float that reaches a hash goes through [`quantise`]. This is what absorbs
//! float-formatting differences between exporters — `1.5`, `1.5000000000000002` and `1.49999999`
//! all land on the same grid point — and it is the reason two compiles of the same input
//! produce identical hashes.

use crate::ids::ShapeHash;
use crate::{ANGLE_GRID_RAD, LENGTH_GRID_MM};

/// Snap a length (mm) to the quantisation grid, returning the grid index.
///
/// Returns an integer rather than a float deliberately: an `i64` grid index has no
/// representation ambiguity, so hashing it is stable across architectures and compilers in a way
/// that hashing a rounded `f64` is not.
#[inline]
pub fn quantise(value_mm: f64) -> i64 {
    quantise_with(value_mm, LENGTH_GRID_MM)
}

/// Snap an angle (radians) to the angle grid.
#[inline]
pub fn quantise_angle(value_rad: f64) -> i64 {
    quantise_with(value_rad, ANGLE_GRID_RAD)
}

#[inline]
pub fn quantise_with(value: f64, grid: f64) -> i64 {
    if !value.is_finite() {
        // Non-finite values are a geometry defect, not a number. Map them to a sentinel so a
        // corrupt shape hashes consistently instead of poisoning the hash with a NaN bit
        // pattern that differs between producers.
        return i64::MIN;
    }
    // `round` is half-away-from-zero, which is symmetric about the origin — important because
    // frame canonicalisation puts the centroid at the origin, so coordinates straddle zero.
    (value / grid).round() as i64
}

/// Accumulates the canonical form of a shape and produces its [`ShapeHash`].
///
/// Feed only quantised integers and byte strings. The hasher deliberately exposes no `f64`
/// entry point: an accidental raw-float write is exactly the bug that would silently break
/// determinism, so the type system forecloses it.
#[derive(Default)]
pub struct ShapeHasher {
    inner: blake3::Hasher,
}

impl ShapeHasher {
    pub fn new() -> Self {
        let mut inner = blake3::Hasher::new();
        // Domain-separate by spec version so an EIR major bump cannot collide with old hashes.
        inner.update(crate::EIR_VERSION.as_bytes());
        // The grids are part of the hash input: changing them is a versioned migration, not a
        // silent reinterpretation of every hash in the corpus.
        inner.update(&LENGTH_GRID_MM.to_le_bytes());
        inner.update(&ANGLE_GRID_RAD.to_le_bytes());
        ShapeHasher { inner }
    }

    #[inline]
    pub fn tag(&mut self, tag: &str) -> &mut Self {
        self.inner.update(&[0xfeu8]);
        self.inner.update(tag.as_bytes());
        self
    }

    #[inline]
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.inner.update(&[v]);
        self
    }

    #[inline]
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.inner.update(&v.to_le_bytes());
        self
    }

    #[inline]
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.inner.update(&v.to_le_bytes());
        self
    }

    /// Quantised length in mm.
    #[inline]
    pub fn length(&mut self, mm: f64) -> &mut Self {
        self.i64(quantise(mm))
    }

    /// Quantised angle in radians.
    #[inline]
    pub fn angle(&mut self, rad: f64) -> &mut Self {
        self.i64(quantise_angle(rad))
    }

    #[inline]
    pub fn point(&mut self, p: [f64; 3]) -> &mut Self {
        for c in p {
            self.length(c);
        }
        self
    }

    /// A direction, normalised and quantised.
    ///
    /// Sign is canonicalised: an axis and its negation are the same axis for identity purposes,
    /// so the representative with a positive leading non-zero component is used. Without this,
    /// two exporters that disagree on a cylinder's axis orientation would produce different
    /// hashes for identical geometry.
    #[inline]
    pub fn direction(&mut self, d: [f64; 3]) -> &mut Self {
        let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let mut u = if n > 0.0 {
            [d[0] / n, d[1] / n, d[2] / n]
        } else {
            [0.0; 3]
        };
        let lead = u.iter().copied().find(|c| c.abs() > 1e-12).unwrap_or(0.0);
        if lead < 0.0 {
            u = [-u[0], -u[1], -u[2]];
        }
        for c in u {
            self.i64(quantise_with(c, 1e-9));
        }
        self
    }

    pub fn finish(&self) -> ShapeHash {
        let full = self.inner.finalize();
        let mut out = [0u8; 16];
        out.copy_from_slice(&full.as_bytes()[..16]);
        ShapeHash(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantisation_absorbs_float_formatting_noise() {
        // The whole point: three spellings of "1.5 mm" from three exporters.
        assert_eq!(quantise(1.5), quantise(1.5000000000000002));
        assert_eq!(quantise(1.5), quantise(1.4999999999999998));
        // But genuinely different sizes stay different.
        assert_ne!(quantise(1.5), quantise(1.502));
    }

    #[test]
    fn quantisation_is_symmetric_about_zero() {
        // Frame canonicalisation puts the centroid at the origin, so coordinates straddle zero
        // and an asymmetric rounding rule would bias one side.
        assert_eq!(quantise(0.0015), -quantise(-0.0015));
    }

    #[test]
    fn non_finite_values_map_to_a_stable_sentinel() {
        assert_eq!(quantise(f64::NAN), i64::MIN);
        assert_eq!(quantise(f64::INFINITY), i64::MIN);
        assert_eq!(quantise(f64::NEG_INFINITY), i64::MIN);
    }

    #[test]
    fn hashing_is_deterministic() {
        let h = |()| {
            let mut s = ShapeHasher::new();
            s.tag("cylinder")
                .length(1.5)
                .point([0.0, 0.0, 10.0])
                .direction([0.0, 0.0, 1.0]);
            s.finish()
        };
        assert_eq!(h(()), h(()));
    }

    #[test]
    fn axis_sign_is_canonical() {
        // An exporter that emits the opposite axis direction must not change identity.
        let mut a = ShapeHasher::new();
        a.direction([0.0, 0.0, 1.0]);
        let mut b = ShapeHasher::new();
        b.direction([0.0, 0.0, -1.0]);
        assert_eq!(a.finish(), b.finish());
    }

    #[test]
    fn different_geometry_hashes_differently() {
        let mut a = ShapeHasher::new();
        a.tag("cylinder").length(1.5);
        let mut b = ShapeHasher::new();
        b.tag("cylinder").length(2.5);
        assert_ne!(a.finish(), b.finish());
    }

    #[test]
    fn shard_derives_from_the_leading_hash_bytes() {
        let sh = ShapeHash([0xab, 0xcd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(sh.shard(), 0xabcd);
    }
}
