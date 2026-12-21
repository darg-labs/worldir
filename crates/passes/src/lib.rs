//! Deterministic EIR compiler passes.
//!
//! Every pass is a pure function of its input. No clocks, no RNG, no ambient filesystem, no
//! network, and all emission sorted by id — because two compiles of the same input must produce
//! identical hashes, and that is checked in CI.

pub mod geom;
pub mod hardware;
pub mod holes;
pub mod interfaces;
pub mod measure;
pub mod meshl0;
pub mod topo;

pub use geom::{compile_l0, L0};
pub use holes::{extract_holes, HoleStats};
pub use interfaces::{project as project_interfaces, IfaceInput, IfaceStats, PartRole, L2};
pub use measure::measure;

/// Version of the whole L0+L1 pipeline. Bumping invalidates the pass cache.
///
/// v2: bounds now include exact circular-edge extents, not vertices alone. Every shape hash
/// changes, because the bounding box is a hash input.
///
/// v3: the chirality bit abstains when its selecting descriptors are not unique. It was picking
/// faces by sorted position, and ties were broken by file entity order — so two exports of one
/// part selected different faces and hashed differently.
pub const PIPELINE_VERSION: u32 = 3;

/// Bounding vertices of every face, grouped by owning part, in millimetres.
///
/// Three call sites had grown their own copy of this walk. It is not incidental plumbing: holes
/// need it for depth and heads need it for height, so getting the unit scaling or the face
/// ordering subtly different in one copy would make two passes disagree about the same part.
/// Radii of circular bounding edges, per face, aligned with [`verts_by_part`].
///
/// Separate from the vertices because it answers a different question and costs another walk: the
/// vertices say where a face is, these say whether it closes on itself.
pub fn circles_by_part(
    table: &step::EntityTable,
    l0: &geom::L0,
) -> rustc_hash::FxHashMap<eir::EntityId, Vec<Vec<f64>>> {
    let scale = l0.document.as_ref().map(|d| d.units.to_mm()).unwrap_or(1.0);
    let mut out: rustc_hash::FxHashMap<eir::EntityId, Vec<Vec<f64>>> = Default::default();
    for (f, &src) in l0.faces.iter().zip(l0.face_src.iter()) {
        let mut v = Vec::new();
        topo::face_circle_radii(table, src, &mut v);
        for r in v.iter_mut() {
            // Scale magnitude, keep the closed/open sign.
            *r *= scale;
        }
        out.entry(f.part.id).or_default().push(v);
    }
    out
}

pub fn verts_by_part(
    table: &step::EntityTable,
    l0: &geom::L0,
) -> rustc_hash::FxHashMap<eir::EntityId, Vec<Vec<[f64; 3]>>> {
    let scale = l0.document.as_ref().map(|d| d.units.to_mm()).unwrap_or(1.0);
    let mut out: rustc_hash::FxHashMap<eir::EntityId, Vec<Vec<[f64; 3]>>> = Default::default();
    for (f, &src) in l0.faces.iter().zip(l0.face_src.iter()) {
        let mut v = Vec::new();
        topo::face_vertices(table, src, &mut v);
        for q in v.iter_mut() {
            for c in q.iter_mut() {
                *c *= scale;
            }
        }
        out.entry(f.part.id).or_default().push(v);
    }
    out
}
