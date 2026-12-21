//! Engineering Intermediate Representation — `eir-0.1`.
//!
//! Layered, typed, content-addressed. L0–L3 are deterministically derived from source geometry
//! and immutable; L4–L5 accept inference. See `docs/ir.md`.
//!
//! Every float that reaches a hash goes through [`quantise`] first. That is what absorbs
//! float-formatting differences between exporters and is the reason two compiles of the same
//! input produce identical hashes.

pub mod hash;
pub mod ids;
pub mod label;
pub mod layers;

pub use hash::{quantise, quantise_angle, quantise_with, ShapeHasher};
pub use ids::{EntityId, Kind, Layer, Ref, ShapeHash};
pub use layers::*;

/// EIR schema version written into every pack.
pub const EIR_VERSION: &str = "eir-0.1";

/// Length quantisation grid, millimetres. 1 µm.
///
/// Open question 2 in `docs/ir.md`: this value is a starting point, to be chosen from
/// measurement in Phase 2. Too coarse merges distinct sizes; too fine splits identical parts
/// across exporters. It is part of the hash input, so changing it is a versioned migration.
pub const LENGTH_GRID_MM: f64 = 1e-3;

/// Angle quantisation grid, radians.
pub const ANGLE_GRID_RAD: f64 = 1e-6;

/// A value that was not computed, versus one computed and undetermined.
///
/// The distinction is load-bearing for the validator: `NotComputed` means a pass has not run,
/// `Unknown` means it ran and could not decide. Collapsing them into `Option` loses the ability
/// to tell a missing pass from a genuine ambiguity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Determined<T> {
    Known(T),
    /// The pass ran and could not decide.
    Unknown,
    /// The pass has not run.
    NotComputed,
}

impl<T> Determined<T> {
    pub fn known(self) -> Option<T> {
        match self {
            Determined::Known(v) => Some(v),
            _ => None,
        }
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Determined::Known(_))
    }
}

// Deliberately hand-written rather than derived. `#[derive(Default)]` would add a `T: Default`
// bound, so `Determined<T>` would stop having a default for any `T` that has none — and the
// default here is `NotComputed`, which says nothing about `T` at all. clippy's `derivable_impls`
// suggestion is a behaviour change, not a simplification.
#[allow(clippy::derivable_impls)]
impl<T> Default for Determined<T> {
    fn default() -> Self {
        Determined::NotComputed
    }
}
