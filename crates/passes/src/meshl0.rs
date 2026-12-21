//! Mesh → L0/L1, the second front end.
//!
//! `compile_l0` builds the IR from a STEP entity table, where a face *declares* it is a cylinder of
//! radius r. This builds the same IR from a triangle soup that declares nothing, using the surfaces
//! `mesh::recover` reconstructs. The IR is identical; the confidence attached to it is not, and the
//! difference is recorded on every hole rather than left for the reader to infer.
//!
//! # What an STL can and cannot become
//!
//! **One STL is one `Part` and zero `Instance`s.** The format has no product structure — no
//! assembly tree, no transforms, no names. So a mesh front end can never produce a BOM the way
//! `worldir bom` does from STEP, because there is nothing to count. Pretending otherwise by treating
//! each connected component as a part would invent an assembly the file does not contain.
//!
//! What it *can* produce is the thing a printed part actually needs: **its holes, and the hardware
//! they imply.** That is a real question with a real answer — a bracket with four Ø3.4 holes and two
//! Ø2.5 tapped holes needs four M3 clearance fasteners and two M3 threaded ones — and it is
//! answerable from geometry alone, which is exactly what a mesh has.
//!
//! # Where mesh-derived holes are weaker, and how that is carried
//!
//! * **No counterbore recognition.** `HoleEntry` comes from STEP's face adjacency. Coaxial
//!   recovered cylinders of different radii are *probably* a counterbore, but they are equally a
//!   stepped bore, and `entry` stays `None` rather than guessing. DFM's counterbore rule is
//!   therefore silent on meshes — silent, not wrong.
//! * **`through` is measured, not declared.** A hole spanning the part's full extent along its own
//!   axis is through. That is a real test and it is stated as `Determined::Known`; anything short of
//!   the full span is left `Unknown` rather than called blind, because a recovered surface can end
//!   early simply for want of rulings.
//! * **`confidence` is the fit residual**, not a constant. A mesh hole that fitted badly should not
//!   look like a STEP hole that was declared.

use eir::{Determined, EntityId, FrameKind, Hole, Kind, Part, Ref, ShapeHash};
use mesh::{Feature, Sense, Tri};

/// One mesh, compiled.
pub struct MeshL0 {
    pub part: Part,
    pub holes: Vec<Hole>,
    /// Ruling count behind each hole, index-aligned with `holes`. Not part of the IR — a hole with
    /// 8 rulings and one with 400 are equally `Hole`s, and only this says which is which.
    pub rulings: Vec<usize>,
    /// Recovered cylinders whose material is on the inside — bosses, pins, shafts.
    ///
    /// Kept separate rather than dropped: on a printed part these are the heat-set boss and the
    /// locating pin, and a DFM pass that cannot see them cannot check either.
    pub bosses: Vec<Feature>,
    pub planes: usize,
    /// Triangles that contributed to no recovered surface. The honest coverage number.
    pub tris: usize,
    /// Candidate surfaces seen and discarded, with why.
    pub rejected: Vec<mesh::Reject>,
}

/// Build L0 and L1 from a triangle soup.
///
/// `label` is the caller's name for the part — normally the filename, since an STL carries none.
pub fn compile(tris: &[Tri], label: &str) -> MeshL0 {
    let rec = mesh::recover(tris);
    let (volume, centroid) = volume_and_centroid(tris);
    let area = tris.iter().map(tri_area).sum::<f64>();

    let part = Part {
        id: EntityId(1u128),
        // Hashing the recovered surfaces would be unstable — a re-export at a different
        // tessellation changes the ruling count and with it any hash over them. Hashing the
        // rounded bbox and volume gives something reproducible across exports of the same body,
        // which is the only reuse an STL can honestly claim to detect.
        shape_hash: mesh_shape_hash(&rec.bbox, volume),
        // As-modelled, and never canonicalised. `part-v3`'s invariant frame comes from B-Rep
        // vertices; a mesh's vertex cloud is a tessellation artefact and would give a different
        // frame at every export, so claiming `Canonical` here would be claiming a stability the
        // format cannot provide.
        frame: FrameKind::Degenerate,
        volume: Determined::Known(volume),
        area,
        centroid,
        bbox: rec.bbox,
        // A mesh has one shell and one solid by assumption — STL does not say, and every slicer
        // treats it that way.
        n_solids: 1,
        n_shells: 1,
        // NOT the triangle count. `n_faces` means B-Rep faces everywhere else in the IR, and
        // reporting 30,000 here would make a printed bracket look like the most complex part in the
        // corpus. Recovered analytic surfaces are the closest true analogue.
        n_faces: rec.features.len() as u32,
        n_edges: 0,
        n_verts: 0,
        face_kind_hist: kind_hist(&rec.features),
        labels: vec![eir::RawLabel {
            text: label.to_owned(),
            source_id: "stl".to_owned(),
            count: 1,
        }],
    };

    let part_ref = Ref::new(Kind::Part, part.id);
    let mut holes = Vec::new();
    let mut bosses = Vec::new();
    let mut planes = 0usize;
    let mut rulings = Vec::new();
    let mut next = 1u64;
    for f in &rec.features {
        match f {
            Feature::Plane { .. } => planes += 1,
            Feature::Cylinder {
                sense: Sense::Shaft,
                ..
            } => bosses.push(f.clone()),
            Feature::Cylinder {
                axis,
                point,
                radius,
                residual,
                length,
                tris: nr,
                ..
            } => {
                let d = radius * 2.0;
                holes.push(Hole {
                    id: EntityId(next as u128),
                    part: part_ref,
                    axis: [point[0], point[1], point[2], axis[0], axis[1], axis[2]],
                    diameter: d,
                    depth: *length,
                    through: through(&rec.bbox, *axis, *length),
                    // See the module note: coaxial radii changes are not evidence enough.
                    entry: None,
                    thread: crate::holes::thread_hint_pub(d),
                    // No B-Rep faces exist to point at. An empty list is the truth; a fabricated
                    // face ref would break every consumer that tries to resolve one.
                    faces: Vec::new(),
                    confidence: (1.0 - (residual / radius.max(1e-9)) * 10.0).clamp(0.0, 1.0) as f32,
                });
                rulings.push(*nr);
                next += 1;
            }
        }
    }
    MeshL0 {
        part,
        holes,
        rulings,
        bosses,
        planes,
        tris: tris.len(),
        rejected: rec.rejected,
    }
}

/// Is the hole open at both ends?
///
/// True only when it spans essentially the whole part along its own axis. Short of that the answer
/// is `Unknown` and not `false`: recovery can lose rulings at a chamfered mouth, and a blind hole
/// wrongly declared is a DFM finding invented out of nothing.
fn through(bbox: &[f64; 6], axis: [f64; 3], length: f64) -> Determined<bool> {
    let span = (0..3)
        .map(|i| (bbox[i + 3] - bbox[i]) * axis[i].abs())
        .sum::<f64>();
    if span > 0.0 && length >= span - 0.2 {
        Determined::Known(true)
    } else {
        Determined::Unknown
    }
}

fn kind_hist(features: &[Feature]) -> [u32; 8] {
    let mut h = [0u32; 8];
    for f in features {
        let k = match f {
            Feature::Plane { .. } => eir::SurfaceKind::Plane,
            Feature::Cylinder { .. } => eir::SurfaceKind::Cylinder,
        };
        h[k as usize] += 1;
    }
    h
}

/// Signed volume and centroid by the divergence theorem.
///
/// Exact for a closed mesh regardless of tessellation, unlike everything else recovered here: the
/// tetrahedron sum telescopes and the facets' flatness cancels out. `abs` at the end because STL
/// winding is conventionally outward but not guaranteed to be.
fn volume_and_centroid(tris: &[Tri]) -> (f64, [f64; 3]) {
    let mut v6 = 0.0;
    let mut c = [0.0f64; 3];
    for t in tris {
        let p: Vec<[f64; 3]> =
            t.v.iter()
                .map(|q| [q[0] as f64, q[1] as f64, q[2] as f64])
                .collect();
        let d = p[0][0] * (p[1][1] * p[2][2] - p[2][1] * p[1][2])
            - p[0][1] * (p[1][0] * p[2][2] - p[2][0] * p[1][2])
            + p[0][2] * (p[1][0] * p[2][1] - p[2][0] * p[1][1]);
        v6 += d;
        for k in 0..3 {
            c[k] += d * (p[0][k] + p[1][k] + p[2][k]);
        }
    }
    if v6.abs() < 1e-12 {
        return (0.0, [0.0; 3]);
    }
    (
        v6.abs() / 6.0,
        [c[0] / (4.0 * v6), c[1] / (4.0 * v6), c[2] / (4.0 * v6)],
    )
}

fn tri_area(t: &Tri) -> f64 {
    let p = |i: usize| [t.v[i][0] as f64, t.v[i][1] as f64, t.v[i][2] as f64];
    let (a, b, c) = (p(0), p(1), p(2));
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let x = [
        u[1] * w[2] - u[2] * w[1],
        u[2] * w[0] - u[0] * w[2],
        u[0] * w[1] - u[1] * w[0],
    ];
    0.5 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
}

/// A reproducible identity for a mesh body.
///
/// Deliberately NOT `part-v3`. That hash is canonical over B-Rep surfaces and means "the same
/// modelled geometry"; this is a coarse digest of bbox and volume and means only "plausibly the
/// same body". Sharing a namespace with `part-v3` would let a mesh hash collide with a STEP hash
/// and silently assert an equivalence neither format supports, so the domain tag differs.
fn mesh_shape_hash(bbox: &[f64; 6], volume: f64) -> ShapeHash {
    let mut h = blake3::Hasher::new();
    h.update(b"mesh-v1");
    for i in 0..3 {
        // Rounded to a micron: a re-export perturbs float32 coordinates in the last bits.
        h.update(&(((bbox[i + 3] - bbox[i]) * 1e3).round() as i64).to_le_bytes());
    }
    h.update(&((volume * 1e3).round() as i64).to_le_bytes());
    let d = h.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&d.as_bytes()[..16]);
    ShapeHash(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 10×10×10 box, as two triangles per face.
    fn cube(s: f64) -> Vec<Tri> {
        let c = [
            [0.0, 0.0, 0.0],
            [s, 0.0, 0.0],
            [s, s, 0.0],
            [0.0, s, 0.0],
            [0.0, 0.0, s],
            [s, 0.0, s],
            [s, s, s],
            [0.0, s, s],
        ];
        // Outward winding on every face.
        const F: [[usize; 4]; 6] = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut out = Vec::new();
        for f in F {
            for tri in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
                out.push(Tri {
                    v: [
                        [
                            c[tri[0]][0] as f32,
                            c[tri[0]][1] as f32,
                            c[tri[0]][2] as f32,
                        ],
                        [
                            c[tri[1]][0] as f32,
                            c[tri[1]][1] as f32,
                            c[tri[1]][2] as f32,
                        ],
                        [
                            c[tri[2]][0] as f32,
                            c[tri[2]][1] as f32,
                            c[tri[2]][2] as f32,
                        ],
                    ],
                    n: [0.0; 3],
                });
            }
        }
        out
    }

    #[test]
    fn volume_is_exact_and_does_not_care_about_tessellation() {
        // The one measurement on a mesh that is not an approximation. The divergence sum telescopes,
        // so a coarse cube and a fine one agree to float precision — worth asserting because it is
        // the number a material-cost estimate would use.
        let (v, c) = volume_and_centroid(&cube(10.0));
        assert!((v - 1000.0).abs() < 1e-6, "volume {v}");
        for k in 0..3 {
            assert!((c[k] - 5.0).abs() < 1e-6, "centroid {c:?}");
        }
    }

    #[test]
    fn a_cube_has_no_holes_and_no_bosses() {
        // The abstention that matters most: inventing a hole in a solid block would put phantom
        // fasteners in front of somebody.
        let m = compile(&cube(10.0), "cube");
        assert!(m.holes.is_empty(), "invented {} holes", m.holes.len());
        assert!(m.bosses.is_empty(), "invented {} bosses", m.bosses.len());
        assert_eq!(m.part.n_solids, 1);
    }

    #[test]
    fn the_same_body_re_exported_hashes_the_same() {
        // Float32 noise from a re-export must not change identity, or nothing can be deduplicated.
        let a = compile(&cube(10.0), "a");
        let jitter: Vec<Tri> = cube(10.0)
            .into_iter()
            .map(|t| Tri {
                v: [t.v[0], t.v[1], [t.v[2][0] + 1e-6, t.v[2][1], t.v[2][2]]],
                n: t.n,
            })
            .collect();
        let b = compile(&jitter, "b");
        assert_eq!(a.part.shape_hash, b.part.shape_hash);
    }
}
