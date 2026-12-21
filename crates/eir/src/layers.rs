//! Entity types for L0 (GEOM) and L1 (FEAT).
//!
//! L2–L5 are specified in `docs/ir.md` and land as their projectors are built.

use crate::ids::{EntityId, Ref, ShapeHash};
use crate::Determined;

// ---------------------------------------------------------------------------------------------
// L0 — GEOM
// ---------------------------------------------------------------------------------------------

/// Which STEP application protocol (or mesh format) a document came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SourceSchema {
    Ap203,
    /// `AUTOMOTIVE_DESIGN` — the most common flavour in the wild, and what Voron 2.4 uses.
    Ap214,
    Ap242,
    /// A STEP file whose schema header we did not recognise. Parsed generically anyway: the
    /// entity table is schema-agnostic, so an unknown AP is a labelling gap, not a failure.
    StepUnknown,
    MeshStl,
    Mesh3mf,
}

/// Length unit as declared in the source, before normalisation to millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LengthUnit {
    Millimetre,
    Centimetre,
    Metre,
    Inch,
    Foot,
    Unknown,
}

impl LengthUnit {
    /// Factor converting this unit to millimetres. Applied once, at L0.
    pub const fn to_mm(self) -> f64 {
        match self {
            LengthUnit::Millimetre => 1.0,
            LengthUnit::Centimetre => 10.0,
            LengthUnit::Metre => 1000.0,
            LengthUnit::Inch => 25.4,
            LengthUnit::Foot => 304.8,
            // Assume mm rather than fail: it is by far the most common, and the assumption is
            // recorded on the Document so downstream consumers can see it was a guess.
            LengthUnit::Unknown => 1.0,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Document {
    pub id: EntityId,
    /// Corpus source id (e.g. `voron-2`).
    pub source_id: String,
    /// blake3 of the original file bytes — the join key back to the source file.
    pub blob_hash: [u8; 32],
    pub schema: SourceSchema,
    pub units: LengthUnit,
    /// `originating_system` from the STEP header. Useful for exporter-specific quirk handling.
    pub producer: String,
    pub root: Option<Ref>,
    /// Some entities failed to parse and were skipped. The document is still usable.
    pub partial: bool,
}

/// How trustworthy the canonical frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FrameKind {
    /// Inertia eigenvalues are distinct; the frame is well-determined.
    Canonical,
    /// Repeated eigenvalues (sphere, cylinder, square prism). The frame is arbitrary, so
    /// hashing falls back to rotationally-invariant descriptors only.
    Symmetric,
    /// Open shell, non-manifold, or mass properties unavailable.
    Degenerate,
}

/// A name observed for a shape, with where it came from.
///
/// A `Part` accumulates **every** label ever seen for its `ShapeHash` across the whole corpus.
/// That accumulation is the free supervision signal — see `docs/adr/0007-name-stripped-eval.md`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RawLabel {
    pub text: String,
    pub source_id: String,
    /// How many instances in that source carried this label.
    pub count: u32,
}

/// A unique piece of geometry. One row per [`ShapeHash`], globally.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Part {
    pub id: EntityId,
    pub shape_hash: ShapeHash,
    pub frame: FrameKind,
    /// mm³
    pub volume: Determined<f64>,
    /// mm²
    pub area: f64,
    /// mm, canonical frame
    pub centroid: [f64; 3],
    /// Axis-aligned bounds in the canonical frame: `[min_x, min_y, min_z, max_x, max_y, max_z]`.
    pub bbox: [f64; 6],
    pub n_solids: u32,
    pub n_shells: u32,
    pub n_faces: u32,
    pub n_edges: u32,
    pub n_verts: u32,
    /// Counts indexed by [`SurfaceKind`].
    pub face_kind_hist: [u32; 8],
    pub labels: Vec<RawLabel>,
}

/// An occurrence of a [`Part`] in an assembly.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Instance {
    pub id: EntityId,
    pub part: Ref,
    pub parent: Option<Ref>,
    /// Row-major 3×4 affine: `[r00 r01 r02 tx r10 .. tz]`, translation in mm.
    pub transform: [f64; 12],
    /// As declared in the source. **`None` in benchmark mode** — stripped at the parser so no
    /// pass can read what it is being asked to recover.
    pub name: Option<String>,
    /// Label of the nearest enclosing assembly node, whether or not that node carries geometry.
    ///
    /// A subassembly with no geometry of its own produces no `Instance`, so the parent chain alone
    /// loses it — and with it the ability to tell a part's own name from one inherited from the
    /// group it belongs to. Stripped in benchmark mode alongside `name`.
    pub assembly_label: Option<String>,
    pub depth: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum SurfaceKind {
    Plane = 0,
    Cylinder = 1,
    Cone = 2,
    Sphere = 3,
    Torus = 4,
    BSpline = 5,
    Revolution = 6,
    Extrusion = 7,
}

impl SurfaceKind {
    /// Is this surface fully described by parameters carried in the file?
    ///
    /// 88.4% of Voron 2.4 faces answer yes. That measurement is the basis of ADR-0003 and the
    /// reason the hot path needs no CAD kernel.
    pub const fn is_analytic(self) -> bool {
        matches!(
            self,
            SurfaceKind::Plane
                | SurfaceKind::Cylinder
                | SurfaceKind::Cone
                | SurfaceKind::Sphere
                | SurfaceKind::Torus
        )
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            SurfaceKind::Plane => "plane",
            SurfaceKind::Cylinder => "cylinder",
            SurfaceKind::Cone => "cone",
            SurfaceKind::Sphere => "sphere",
            SurfaceKind::Torus => "torus",
            SurfaceKind::BSpline => "bspline",
            SurfaceKind::Revolution => "revolution",
            SurfaceKind::Extrusion => "extrusion",
        }
    }
}

/// Surface parameters, read straight from the source entity for the analytic cases.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SurfaceParams {
    Plane,
    /// mm
    Cylinder {
        radius: f64,
    },
    /// `radius` at the reference plane (mm); `half_angle` in radians.
    Cone {
        radius: f64,
        half_angle: f64,
    },
    Sphere {
        radius: f64,
    },
    Torus {
        major: f64,
        minor: f64,
    },
    /// Free-form. Exact bounds need the kernel sidecar; until then the face exists with
    /// unknown parameters rather than not existing.
    Freeform,
}

/// A bounded face.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Face {
    pub id: EntityId,
    pub part: Ref,
    pub kind: SurfaceKind,
    pub params: SurfaceParams,
    /// Position (mm) + direction, in the part's frame: `[px, py, pz, dx, dy, dz]`.
    pub axis: [f64; 6],
    /// mm². `NotComputed` for free-form faces until the sidecar runs.
    pub area: Determined<f64>,
    /// Face sense relative to the solid.
    pub orientation: bool,
    /// More than one loop implies a hole through this face.
    pub n_loops: u16,
}

impl Face {
    /// Radius for the cylindrical case — the primary hole/shaft/seat signal.
    pub fn radius(&self) -> Option<f64> {
        match self.params {
            SurfaceParams::Cylinder { radius } => Some(radius),
            SurfaceParams::Sphere { radius } => Some(radius),
            SurfaceParams::Cone { radius, .. } => Some(radius),
            _ => None,
        }
    }

    pub fn position(&self) -> [f64; 3] {
        [self.axis[0], self.axis[1], self.axis[2]]
    }

    pub fn direction(&self) -> [f64; 3] {
        [self.axis[3], self.axis[4], self.axis[5]]
    }
}

// ---------------------------------------------------------------------------------------------
// L1 — FEAT
// ---------------------------------------------------------------------------------------------

/// What sits at a hole's entry.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum HoleEntry {
    /// Coaxial cylindrical recess — for a cap screw head.
    Counterbore { diameter: f64, depth: f64 },
    /// Conical recess — for a flat head. Typically 82°, 90° or 100° included.
    Countersink { diameter: f64, angle: f64 },
}

/// Evidence that a hole is threaded.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ThreadHint {
    None,
    /// A helical or revolution face is present — explicit modelled thread.
    Helical,
    /// The diameter matches a tapped-drill table entry. Weaker evidence than [`Self::Helical`],
    /// and deliberately distinguished from it so the validator can weight them differently.
    NominalFit {
        nominal_mm: f64,
    },
}

/// A hole: a cluster of cylindrical faces sharing an axis.
///
/// The highest-value feature in the system. 28% of Voron faces are cylindrical, and holes are
/// what standard-part matching, fastener-stack inference and DFM all consume.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Hole {
    pub id: EntityId,
    pub part: Ref,
    /// `[px, py, pz, dx, dy, dz]`, part frame.
    pub axis: [f64; 6],
    /// mm
    pub diameter: f64,
    /// mm, along the axis
    pub depth: f64,
    pub through: Determined<bool>,
    pub entry: Option<HoleEntry>,
    pub thread: ThreadHint,
    /// The cylindrical faces composing it.
    pub faces: Vec<Ref>,
    /// How cleanly the cluster resolved. Geometric, not probabilistic.
    pub confidence: f32,
}

// ---------------------------------------------------------------------------------------------
// L2 — IFACE
// ---------------------------------------------------------------------------------------------

/// How a shaft sits in a hole, from the measured clearance.
///
/// Deliberately **not** a named ISO 286 grade (`H7/g6` and friends). A grade is a pair of
/// tolerance zones on a drawing; what geometry exposes is one measured clearance between two
/// modelled nominal diameters. Reporting `H7/g6` from that would be inventing precision the
/// evidence does not carry. The measured amount is recorded so a grade can be assigned later by
/// something that knows the tolerances.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Fit {
    /// Shaft larger than hole: press fit. `amount` is the interference, mm.
    Interference { amount: f64 },
    /// Clearance within a few hundredths — locating, not clamping.
    Transition { amount: f64 },
    /// Ordinary clearance hole. `amount` is the diametral clearance, mm.
    Clearance { amount: f64 },
}

impl Fit {
    /// Classify from hole and shaft diameters, mm.
    pub fn classify(hole_d: f64, shaft_d: f64) -> Fit {
        let c = hole_d - shaft_d;
        if c < -1e-6 {
            Fit::Interference { amount: -c }
        } else if c <= 0.03 {
            Fit::Transition { amount: c }
        } else {
            Fit::Clearance { amount: c }
        }
    }

    pub fn amount(self) -> f64 {
        match self {
            Fit::Interference { amount }
            | Fit::Transition { amount }
            | Fit::Clearance { amount } => amount,
        }
    }
}

/// Two instances sharing an axis — a hole and a shaft, or two holes bolted together.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Coaxial {
    pub id: EntityId,
    pub a: Ref,
    pub b: Ref,
    /// World-space `[px, py, pz, dx, dy, dz]`.
    pub axis: [f64; 6],
    pub d_a: f64,
    pub d_b: f64,
    pub fit: Fit,
}

/// Face-to-face contact between two instances.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Contact {
    pub id: EntityId,
    pub a: Ref,
    pub b: Ref,
    pub kind: ContactKind,
    /// Separation along the shared normal, mm. Zero for true contact.
    pub gap: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ContactKind {
    Planar,
    Cylindrical,
}

/// What terminates a fastener stack.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum StackEnd {
    /// A nut on the same axis.
    Nut(Ref),
    /// The last member's hole is tapped for the bolt's thread.
    TappedHole { part: Ref, nominal_mm: f64 },
    /// Neither found — the stack is open, which is worth reporting rather than hiding.
    Unterminated,
}

/// A rolling bearing and the bore it is pressed into.
///
/// The counterpart to [`FastenerStack`] for rotating assemblies. A stack answers "what clamps
/// what"; a seat answers "what turns in what, and how tightly is it held".
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BearingSeat {
    pub id: EntityId,
    pub bearing: Ref,
    /// Catalogue designation, e.g. `iso15:625`.
    pub bearing_id: String,
    /// The instance whose bore receives the outer race.
    pub housing: Ref,
    /// Bearing outside diameter, mm.
    pub d_outer: f64,
    /// Measured housing bore, mm.
    pub d_housing: f64,
    /// How the outer race sits in the housing. A press fit shows here as interference.
    pub fit_outer: Fit,
    /// World-space axis.
    pub axis: [f64; 6],
}

/// A bolt, what it passes through, and what holds it.
///
/// The unit of mechanical assembly: this is what turns "there are 170 M3×8 screws" into "this
/// screw clamps these two plates with 5 mm of grip".
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FastenerStack {
    pub id: EntityId,
    /// The screw instance.
    pub bolt: Ref,
    /// Catalogue identity of the bolt, where known.
    pub bolt_id: Option<String>,
    /// Washers on the axis, in no particular order.
    pub washers: Vec<Ref>,
    /// Instances the bolt passes through, ordered along the axis from the head.
    pub clamped: Vec<Ref>,
    pub end: StackEnd,
    /// World-space axis.
    pub axis: [f64; 6],
    /// Total thickness clamped, mm.
    pub grip_length: f64,
    /// Bolt length minus grip. Negative means the bolt is too short for what it passes through —
    /// a real defect worth surfacing.
    pub engagement: Determined<f64>,
}

/// A structured problem found during compilation. Never a panic, never a dropped part.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Diagnostic {
    pub id: EntityId,
    pub pass: String,
    pub severity: Severity,
    pub code: String,
    pub detail: String,
    pub subject: Option<Ref>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Severity {
    Info,
    Warn,
    Error,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytic_surfaces_are_the_five_that_carry_parameters() {
        for k in [
            SurfaceKind::Plane,
            SurfaceKind::Cylinder,
            SurfaceKind::Cone,
            SurfaceKind::Sphere,
            SurfaceKind::Torus,
        ] {
            assert!(k.is_analytic(), "{k:?} should be analytic");
        }
        for k in [
            SurfaceKind::BSpline,
            SurfaceKind::Revolution,
            SurfaceKind::Extrusion,
        ] {
            assert!(!k.is_analytic(), "{k:?} should not be analytic");
        }
    }

    #[test]
    fn unit_conversion_factors_are_exact() {
        assert_eq!(LengthUnit::Millimetre.to_mm(), 1.0);
        assert_eq!(LengthUnit::Metre.to_mm(), 1000.0);
        assert_eq!(LengthUnit::Inch.to_mm(), 25.4);
    }

    #[test]
    fn face_radius_reads_the_cylinder_parameter() {
        let f = Face {
            id: EntityId(0),
            part: Ref::new(crate::Kind::Part, EntityId(0)),
            kind: SurfaceKind::Cylinder,
            params: SurfaceParams::Cylinder { radius: 1.5 },
            axis: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            area: Determined::NotComputed,
            orientation: true,
            n_loops: 1,
        };
        assert_eq!(f.radius(), Some(1.5));
        assert_eq!(f.direction(), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn determined_distinguishes_not_computed_from_unknown() {
        let a: Determined<f64> = Determined::NotComputed;
        let b: Determined<f64> = Determined::Unknown;
        assert_ne!(a, b);
        assert!(!a.is_known() && !b.is_known());
        assert_eq!(Determined::Known(1.0).known(), Some(1.0));
    }
}
