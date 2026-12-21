//! Deterministic geometry fingerprints — `docs/ir.md`.
//!
//! A fixed-length descriptor computed straight from L0/L1, with **no training and no inference**.
//! Rotation- and translation-invariant by construction, and identical on every run: the "random"
//! sampling other shape descriptors rely on is replaced here by exhaustive histograms over
//! quantities that are already invariant.
//!
//! # Why this exists, empirically
//!
//! The corpus catalogue recognises a part by a coarse signature — bounding extents, diameter sets,
//! a face-count gate. Measured on Voron 2.4, growing that catalogue from 110 entries to 251 made
//! precision **fall** from 85.7% to 76.3%, with wrong answers going 18 → 125. Coverage improved and
//! error grew faster, because a coarse descriptor finds a plausible-but-wrong nearest neighbour
//! more often as the candidate pool grows.
//!
//! So the descriptor has to carry more information before the catalogue can carry more parts. This
//! captures the *distribution* of a part's geometry rather than just its extremes.
//!
//! # What each block contributes, and why it is invariant
//!
//! | block | dims | invariant because |
//! |---|---:|---|
//! | face-kind histogram | 8 | counts of surface types |
//! | curvature histogram | 24 | `1/r` is intrinsic to the surface; **exact** for the 88.4% analytic case, no evaluation |
//! | radius distribution | 16 | intrinsic surface parameters, scaled by part size |
//! | D1 distance distribution | 32 | per-face perpendicular distance to the part centre — a scalar, so rigid motion cannot change it |
//! | loop-count histogram | 4 | topology |
//! | hole-pattern signature | 20 | hole diameters relative to part scale |
//! | global ratios | 12 | sorted bbox ratios and densities |
//!
//! Every block is L1-normalised independently so none dominates, then the whole vector is
//! L2-normalised and quantised to `i8`.

use eir::{Face, Hole, Part, SurfaceKind, SurfaceParams};

pub const KIND_DIMS: usize = 8;
pub const CURV_DIMS: usize = 24;
pub const RADIUS_DIMS: usize = 16;
pub const D1_DIMS: usize = 32;
pub const LOOP_DIMS: usize = 4;
pub const HOLE_DIMS: usize = 20;
pub const RATIO_DIMS: usize = 12;

/// Total descriptor length.
pub const DIMS: usize =
    KIND_DIMS + CURV_DIMS + RADIUS_DIMS + D1_DIMS + LOOP_DIMS + HOLE_DIMS + RATIO_DIMS;

/// A part's geometry descriptor, quantised to `i8`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fingerprint(#[serde(with = "serde_bytes_i8")] pub Vec<i8>);

mod serde_bytes_i8 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[i8], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().copied())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i8>, D::Error> {
        Vec::<i8>::deserialize(d)
    }
}

impl Fingerprint {
    /// Cosine distance in `[0, 2]`. Zero means identical direction.
    pub fn distance(&self, other: &Fingerprint) -> f64 {
        if self.0.len() != other.0.len() {
            return 2.0;
        }
        let mut dot = 0.0;
        let mut na = 0.0;
        let mut nb = 0.0;
        for (a, b) in self.0.iter().zip(other.0.iter()) {
            let (x, y) = (*a as f64, *b as f64);
            dot += x * y;
            na += x * x;
            nb += y * y;
        }
        if na <= 0.0 || nb <= 0.0 {
            return 2.0;
        }
        1.0 - dot / (na.sqrt() * nb.sqrt())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Accumulate a value into a log-spaced histogram over `[lo, hi]`.
fn log_bin(hist: &mut [f64], v: f64, lo: f64, hi: f64) {
    if !v.is_finite() || v <= 0.0 || hist.is_empty() {
        return;
    }
    let v = v.clamp(lo, hi);
    let t = (v / lo).ln() / (hi / lo).ln();
    let i = ((t * hist.len() as f64) as usize).min(hist.len() - 1);
    hist[i] += 1.0;
}

/// Accumulate into a linear histogram over `[0, hi]`.
fn lin_bin(hist: &mut [f64], v: f64, hi: f64) {
    if !v.is_finite() || v < 0.0 || hist.is_empty() || hi <= 0.0 {
        return;
    }
    let t = (v / hi).clamp(0.0, 1.0);
    let i = ((t * hist.len() as f64) as usize).min(hist.len() - 1);
    hist[i] += 1.0;
}

/// Scale each block to unit sum, so a block with many entries cannot swamp one with few.
fn normalise_block(b: &mut [f64]) {
    let s: f64 = b.iter().sum();
    if s > 0.0 {
        for v in b.iter_mut() {
            *v /= s;
        }
    }
}

/// The rotation-invariant frame: centre, length scale, and sorted principal extents.
///
/// Falls back to the bounding box only when there are too few faces to define a frame — a
/// degenerate part with no faces has no orientation for a rotation to change, so the fallback
/// cannot reintroduce the bug it replaces.
fn invariant_frame(verts: &[Vec<[f64; 3]>], part: &Part) -> ([f64; 3], f64, [f64; 3]) {
    let n = verts.iter().map(|v| v.len()).sum::<usize>();
    if n < 2 {
        let d = [
            part.bbox[3] - part.bbox[0],
            part.bbox[4] - part.bbox[1],
            part.bbox[5] - part.bbox[2],
        ];
        let s = d.iter().cloned().fold(0.0f64, f64::max).max(1e-6);
        let mut sorted = d;
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        return ([0.0; 3], s, sorted);
    }

    let n = n as f64;
    let mut centre = [0.0f64; 3];
    for v in verts.iter().flatten() {
        for k in 0..3 {
            centre[k] += v[k];
        }
    }
    for c in centre.iter_mut() {
        *c /= n;
    }

    // Covariance of the vertices about that centre. Symmetric by construction, so only the upper
    // triangle is accumulated.
    let (mut cxx, mut cyy, mut czz) = (0.0f64, 0.0f64, 0.0f64);
    let (mut cxy, mut cxz, mut cyz) = (0.0f64, 0.0f64, 0.0f64);
    let mut max_r2 = 0.0f64;
    for p in verts.iter().flatten() {
        let v = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
        cxx += v[0] * v[0];
        cyy += v[1] * v[1];
        czz += v[2] * v[2];
        cxy += v[0] * v[1];
        cxz += v[0] * v[2];
        cyz += v[1] * v[2];
        max_r2 = max_r2.max(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    }
    let (cxx, cyy, czz) = (cxx / n, cyy / n, czz / n);
    let (cxy, cxz, cyz) = (cxy / n, cxz / n, cyz / n);

    // Bounding-sphere diameter. Invariant, and within a small factor of the AABB max extent it
    // replaces, so the absolute-magnitude terms in the ratio block stay in the same range.
    let scale = (2.0 * max_r2.sqrt()).max(1e-6);

    let mut ev = sym3_eigenvalues([cxx, cyy, czz, cxy, cxz, cyz]);
    ev.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    // Square roots, so these are lengths comparable to `scale` rather than squared lengths.
    let principal = [
        ev[0].max(0.0).sqrt(),
        ev[1].max(0.0).sqrt(),
        ev[2].max(0.0).sqrt(),
    ];
    (centre, scale, principal)
}

/// Eigenvalues of a symmetric 3×3 given as `[xx, yy, zz, xy, xz, yz]`.
///
/// Closed form (Smith 1961) rather than an iterative solver: deterministic, allocation-free, and
/// with no convergence tolerance to become a source of run-to-run variation. Determinism is a
/// contract here, not a preference.
fn sym3_eigenvalues(m: [f64; 6]) -> [f64; 3] {
    let [a00, a11, a22, a01, a02, a12] = m;
    let p1 = a01 * a01 + a02 * a02 + a12 * a12;
    if p1 <= 1e-30 {
        // Already diagonal.
        return [a00, a11, a22];
    }
    let q = (a00 + a11 + a22) / 3.0;
    let p2 = (a00 - q).powi(2) + (a11 - q).powi(2) + (a22 - q).powi(2) + 2.0 * p1;
    let p = (p2 / 6.0).sqrt().max(1e-30);
    let b = [
        (a00 - q) / p,
        (a11 - q) / p,
        (a22 - q) / p,
        a01 / p,
        a02 / p,
        a12 / p,
    ];
    let det = b[0] * (b[1] * b[2] - b[5] * b[5]) - b[3] * (b[3] * b[2] - b[5] * b[4])
        + b[4] * (b[3] * b[5] - b[1] * b[4]);
    let r = (det / 2.0).clamp(-1.0, 1.0);
    let phi = r.acos() / 3.0;
    let e1 = q + 2.0 * p * phi.cos();
    let e3 = q + 2.0 * p * (phi + 2.0 * std::f64::consts::PI / 3.0).cos();
    [e1, 3.0 * q - e1 - e3, e3]
}

/// Compute a part's fingerprint.
///
/// `faces` and `holes` must belong to `part`. The length scale is derived from the faces, so the
/// descriptor is **scale-aware** rather than scale-invariant: an M3 and an M8 screw are different
/// parts and should not collide.
///
/// # Why nothing here touches the bounding box
///
/// It used to. `scale`, the centre, and three of the ratios all came from `Part.bbox`, which is
/// **axis-aligned** — and an axis-aligned box is not a property of the shape, it is a property of
/// the shape *and its orientation*. Measured on a 40×10×2 plate, a 45° rotation about Z moved the
/// fingerprint 0.0345 in cosine distance, against a threshold of 0.05 that is supposed to separate
/// an M3 from an M8. The header claimed rotation invariance for months and only translation was
/// tested.
///
/// It survived because a rotation that *permutes* the extents leaves the AABB unchanged, and 90°
/// placements are what CAD assemblies are mostly made of. The error is invisible exactly where the
/// data is well-behaved, which is the worst place for an error to hide.
///
/// Everything is now derived from the faces, which rotate with the part:
///
/// Everything is now derived from the part's **vertices**, which rotate with it:
///
/// * **centre** — the mean vertex. Rotation is linear, so it commutes with the mean; the centre
///   rotates with the shape and every distance measured from it is invariant.
/// * **scale** — twice the greatest distance from that centre to a vertex. A bounding *sphere*,
///   which unlike a bounding box does not care which way the part is pointing.
/// * **principal extents** — square roots of the eigenvalues of the vertex covariance, sorted.
///   Rotation only re-expresses that matrix in another basis and leaves its eigenvalues alone. This
///   is the "normalised inertia-tensor eigenvalues" `docs/ir.md` specified from the
///   start and the implementation never had.
///
/// # Why vertices and not face origins
///
/// Face origins were tried first and are wrong for exactly the parts this system cares about. Every
/// face of a screw is placed on its axis, so the origins are **collinear**, their covariance is
/// rank one, and the radial extent — the thing that distinguishes an M3 from an M8 — vanishes. Two
/// existing tests caught it immediately. Vertices carry the real extent, and every call site
/// already computes them for hole depth via `passes::verts_by_part`.
pub fn compute(
    part: &Part,
    faces: &[Face],
    holes: &[Hole],
    verts: &[Vec<[f64; 3]>],
) -> Fingerprint {
    let (centre, scale, principal) = invariant_frame(verts, part);

    let mut kind = vec![0.0; KIND_DIMS];
    let mut curv = vec![0.0; CURV_DIMS];
    let mut radius = vec![0.0; RADIUS_DIMS];
    let mut d1 = vec![0.0; D1_DIMS];
    let mut loops = vec![0.0; LOOP_DIMS];
    let mut hole = vec![0.0; HOLE_DIMS];

    for f in faces {
        kind[f.kind as usize] += 1.0;
        loops[(f.n_loops as usize).min(LOOP_DIMS - 1)] += 1.0;

        // Curvature is intrinsic and, for an analytic surface, exact — read from the parameters
        // rather than evaluated. A plane is zero; a cylinder or sphere of radius r is 1/r.
        match f.params {
            SurfaceParams::Plane => curv[0] += 1.0,
            SurfaceParams::Cylinder { radius: r } | SurfaceParams::Sphere { radius: r }
                if r > 0.0 =>
            {
                log_bin(&mut curv[1..], scale / r, 0.01, 1000.0);
            }
            SurfaceParams::Cone { radius: r, .. } if r > 0.0 => {
                log_bin(&mut curv[1..], scale / r, 0.01, 1000.0)
            }
            SurfaceParams::Torus { minor, .. } if minor > 0.0 => {
                log_bin(&mut curv[1..], scale / minor, 0.01, 1000.0)
            }
            _ => {}
        }

        if let Some(r) = f.radius() {
            log_bin(&mut radius, r / scale, 1e-4, 2.0);
        }

        // D1: the perpendicular distance from the part centre to the face's surface. Well-defined
        // per surface kind, and a scalar — so no rigid motion can change it. The placement origin
        // itself is NOT usable: for a plane it may sit anywhere on the plane, and for a cylinder
        // anywhere along the axis.
        let v = [
            f.axis[0] - centre[0],
            f.axis[1] - centre[1],
            f.axis[2] - centre[2],
        ];
        let d = [f.axis[3], f.axis[4], f.axis[5]];
        let dn = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let along = if dn > 1e-12 {
            (v[0] * d[0] + v[1] * d[1] + v[2] * d[2]) / dn
        } else {
            0.0
        };
        let dist = match f.kind {
            SurfaceKind::Plane => along.abs(),
            SurfaceKind::Cylinder
            | SurfaceKind::Cone
            | SurfaceKind::Revolution
            | SurfaceKind::Extrusion => {
                let u = if dn > 1e-12 {
                    [d[0] / dn, d[1] / dn, d[2] / dn]
                } else {
                    [0.0, 0.0, 1.0]
                };
                let a = v[0] * u[0] + v[1] * u[1] + v[2] * u[2];
                let p = [v[0] - a * u[0], v[1] - a * u[1], v[2] - a * u[2]];
                (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
            }
            _ => (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(),
        };
        // Binned against the bounding-sphere RADIUS, not the diameter. D1 is a distance from the
        // centre, so it cannot exceed the radius — normalising by the diameter would confine every
        // part to the lower half of the block and throw away half the resolution.
        lin_bin(&mut d1, dist / (scale / 2.0), 1.0);
    }

    for h in holes {
        log_bin(&mut hole, h.diameter / scale, 1e-3, 2.0);
    }

    // Global ratios. `principal` is already sorted ascending and rotation-invariant, so no axis
    // permutation is possible for it to absorb.
    let sorted = principal;
    let nf = faces.len().max(1) as f64;
    let analytic = faces.iter().filter(|f| f.kind.is_analytic()).count() as f64 / nf;
    let boxv = (sorted[0] * sorted[1] * sorted[2]).max(1e-9);
    let ratios = vec![
        sorted[0] / scale,
        sorted[1] / scale,
        sorted[2] / scale,
        analytic,
        (faces.len() as f64).ln_1p() / 10.0,
        (holes.len() as f64).ln_1p() / 10.0,
        holes.len() as f64 / nf,
        boxv.cbrt() / scale,
        faces.iter().filter(|f| f.n_loops > 1).count() as f64 / nf,
        faces.iter().filter(|f| f.orientation).count() as f64 / nf,
        (scale.ln_1p()) / 10.0,
        f64::from(part.face_kind_hist[SurfaceKind::Cylinder as usize]) / nf,
    ];

    for b in [
        &mut kind,
        &mut curv,
        &mut radius,
        &mut d1,
        &mut loops,
        &mut hole,
    ] {
        normalise_block(b);
    }

    let mut all: Vec<f64> = Vec::with_capacity(DIMS);
    all.extend(kind);
    all.extend(curv);
    all.extend(radius);
    all.extend(d1);
    all.extend(loops);
    all.extend(hole);
    all.extend(ratios.iter().map(|v| v.clamp(0.0, 4.0)));
    debug_assert_eq!(all.len(), DIMS);

    // L2-normalise, then quantise. i8 keeps the index eight times smaller than f32 at a resolution
    // far finer than the geometric differences being separated.
    let norm = all.iter().map(|v| v * v).sum::<f64>().sqrt();
    let out: Vec<i8> = if norm > 0.0 {
        all.iter()
            .map(|v| ((v / norm) * 127.0).round().clamp(-127.0, 127.0) as i8)
            .collect()
    } else {
        vec![0i8; DIMS]
    };
    Fingerprint(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{Determined, EntityId, FrameKind, Kind, Ref, ShapeHash, ThreadHint};

    fn face(
        id: u128,
        kind: SurfaceKind,
        params: SurfaceParams,
        pos: [f64; 3],
        n_loops: u16,
    ) -> Face {
        Face {
            id: EntityId::new(0, Kind::Face, id),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, 0)),
            kind,
            params,
            axis: [pos[0], pos[1], pos[2], 0.0, 0.0, 1.0],
            area: Determined::NotComputed,
            orientation: true,
            n_loops,
        }
    }

    fn part(bbox: [f64; 6], n_faces: u32) -> Part {
        let mut hist = [0u32; 8];
        hist[SurfaceKind::Cylinder as usize] = 1;
        Part {
            id: EntityId::new(0, Kind::Part, 1),
            shape_hash: ShapeHash([0; 16]),
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [0.0; 3],
            bbox,
            n_solids: 0,
            n_shells: 0,
            n_faces,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: hist,
            labels: vec![],
        }
    }

    fn hole(d: f64) -> Hole {
        Hole {
            id: EntityId::new(0, Kind::Hole, 0),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, 1)),
            axis: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            diameter: d,
            depth: 5.0,
            through: Determined::Known(true),
            entry: None,
            thread: ThreadHint::None,
            faces: vec![],
            confidence: 0.9,
        }
    }

    /// Vertices for a screw-like part: head rim at r=2.75 and shank rim at r=1.5.
    /// Real geometry, so the frame has the radial extent that separates an M3 from an M8.
    fn ring(r: f64, z: f64) -> Vec<[f64; 3]> {
        (0..8)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 8.0;
                [r * a.cos(), r * a.sin(), z]
            })
            .collect()
    }

    fn screwish_verts() -> Vec<Vec<[f64; 3]>> {
        vec![
            [ring(1.5, 0.0), ring(1.5, 9.0)].concat(),
            [ring(2.75, 9.0), ring(2.75, 11.0)].concat(),
            ring(2.75, 11.0),
        ]
    }

    fn screwish() -> (Part, Vec<Face>, Vec<Hole>) {
        let faces = vec![
            face(
                0,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 1.5 },
                [0.0, 0.0, 0.0],
                1,
            ),
            face(
                1,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 2.75 },
                [0.0, 0.0, 9.0],
                1,
            ),
            face(
                2,
                SurfaceKind::Plane,
                SurfaceParams::Plane,
                [0.0, 0.0, 11.0],
                2,
            ),
        ];
        (part([0.0, 0.0, 0.0, 5.5, 5.5, 11.0], 3), faces, vec![])
    }

    /// Rotate a part's faces about an arbitrary axis, and recompute the AABB the way the compiler
    /// would. This is what a different placement of the same shape looks like.
    fn rotate(
        part: &Part,
        faces: &[Face],
        verts: &[Vec<[f64; 3]>],
        deg: f64,
        axis: [f64; 3],
    ) -> (Part, Vec<Face>, Vec<Vec<[f64; 3]>>) {
        let (s, c) = deg.to_radians().sin_cos();
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let u = [axis[0] / n, axis[1] / n, axis[2] / n];
        // Rodrigues.
        let rot = |v: [f64; 3]| -> [f64; 3] {
            let dot = u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            let cr = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            [
                v[0] * c + cr[0] * s + u[0] * dot * (1.0 - c),
                v[1] * c + cr[1] * s + u[1] * dot * (1.0 - c),
                v[2] * c + cr[2] * s + u[2] * dot * (1.0 - c),
            ]
        };
        let mut out = Vec::with_capacity(faces.len());
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for f in faces {
            let p = rot([f.axis[0], f.axis[1], f.axis[2]]);
            let d = rot([f.axis[3], f.axis[4], f.axis[5]]);
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
            let mut g = f.clone();
            g.axis = [p[0], p[1], p[2], d[0], d[1], d[2]];
            out.push(g);
        }
        let rv: Vec<Vec<[f64; 3]>> = verts
            .iter()
            .map(|g| g.iter().map(|&v| rot(v)).collect())
            .collect();
        // The AABB comes from the VERTICES, as the compiler computes it.
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for v in rv.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        let mut q = part.clone();
        q.bbox = [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]];
        (q, out, rv)
    }

    #[test]
    fn is_invariant_under_rotation() {
        // The header has claimed rotation invariance since the crate was written, and only
        // TRANSLATION was ever tested. It was false: scale, the centre and three ratios all came
        // from the AXIS-ALIGNED bounding box, which is a property of the shape *and its
        // orientation*. A 45deg rotation of a 40x10x2 plate moved the fingerprint 0.0345 in cosine
        // distance -- against the 0.05 that is supposed to separate an M3 from an M8.
        //
        // 45deg specifically: a rotation that merely PERMUTES the extents leaves an AABB unchanged,
        // so the 90deg placements that fill real CAD assemblies hid this completely.
        let (p, f, h) = screwish();
        let base = compute(&p, &f, &h, &screwish_verts());
        for (deg, axis) in [
            (45.0, [0.0, 0.0, 1.0]),
            (90.0, [0.0, 0.0, 1.0]),
            (30.0, [1.0, 1.0, 1.0]),
            (137.0, [0.3, -0.7, 0.6]),
        ] {
            let (rp, rf, rv) = rotate(&p, &f, &screwish_verts(), deg, axis);
            let d = base.distance(&compute(&rp, &rf, &h, &rv));
            assert!(
                d < 1e-6,
                "rotation {deg}deg about {axis:?} moved the fingerprint by {d}"
            );
        }
    }

    #[test]
    fn a_rotation_moves_a_part_far_less_than_a_size_change_does() {
        // The property that actually matters downstream: re-orienting a part must never approach
        // the distance to a genuinely different part. Previously a 45deg turn covered 69% of it.
        let (p3, f3, h) = screwish();
        let f8: Vec<Face> = vec![
            face(
                0,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 4.0 },
                [0.0, 0.0, 0.0],
                1,
            ),
            face(
                1,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 6.5 },
                [0.0, 0.0, 24.0],
                1,
            ),
            face(
                2,
                SurfaceKind::Plane,
                SurfaceParams::Plane,
                [0.0, 0.0, 29.0],
                2,
            ),
        ];
        let p8 = part([0.0, 0.0, 0.0, 13.0, 13.0, 29.0], 3);
        let size_change = compute(&p3, &f3, &h, &screwish_verts()).distance(&compute(
            &p8,
            &f8,
            &h,
            &screwish_verts(),
        ));
        let (rp, rf, rv) = rotate(&p3, &f3, &screwish_verts(), 45.0, [0.0, 0.0, 1.0]);
        let reorientation =
            compute(&p3, &f3, &h, &screwish_verts()).distance(&compute(&rp, &rf, &h, &rv));
        assert!(
            reorientation < size_change / 100.0,
            "re-orienting moved {reorientation}, an M3->M8 size change moves {size_change}"
        );
    }

    #[test]
    fn eigenvalues_match_a_known_diagonal_case() {
        // A diagonal matrix short-circuits; a rotated copy of it must give the same spectrum.
        let mut d = sym3_eigenvalues([3.0, 1.0, 2.0, 0.0, 0.0, 0.0]);
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(d, [1.0, 2.0, 3.0]);
        // Same matrix expressed in a rotated basis: xx=yy=2, xy=1 has eigenvalues 1 and 3.
        let mut r = sym3_eigenvalues([2.0, 2.0, 2.0, 1.0, 0.0, 0.0]);
        r.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for (got, want) in r.iter().zip([1.0, 2.0, 3.0]) {
            assert!((got - want).abs() < 1e-9, "got {r:?}");
        }
    }

    #[test]
    fn has_the_declared_length() {
        let (p, f, h) = screwish();
        assert_eq!(compute(&p, &f, &h, &screwish_verts()).len(), DIMS);
        assert_eq!(DIMS, 116);
    }

    #[test]
    fn is_deterministic() {
        // No sampling, no RNG — the same part must fingerprint identically forever.
        let (p, f, h) = screwish();
        assert_eq!(
            compute(&p, &f, &h, &screwish_verts()),
            compute(&p, &f, &h, &screwish_verts())
        );
    }

    #[test]
    fn identical_parts_have_zero_distance() {
        let (p, f, h) = screwish();
        assert!(
            compute(&p, &f, &h, &screwish_verts()).distance(&compute(
                &p,
                &f,
                &h,
                &screwish_verts()
            )) < 1e-12
        );
    }

    #[test]
    fn is_invariant_to_translation() {
        // The whole descriptor rests on this: rigid motion must not change it.
        let (p, f, h) = screwish();
        let a = compute(&p, &f, &h, &screwish_verts());

        let shifted_faces: Vec<Face> = f
            .iter()
            .map(|x| {
                let mut y = x.clone();
                y.axis[0] += 100.0;
                y.axis[1] -= 37.5;
                y.axis[2] += 12.25;
                y
            })
            .collect();
        let mut sp = p.clone();
        sp.bbox = [100.0, -37.5, 12.25, 105.5, -32.0, 23.25];
        let shifted_verts: Vec<Vec<[f64; 3]>> = screwish_verts()
            .iter()
            .map(|g| {
                g.iter()
                    .map(|v| [v[0] + 100.0, v[1] - 37.5, v[2] + 12.25])
                    .collect()
            })
            .collect();
        assert!(a.distance(&compute(&sp, &shifted_faces, &h, &shifted_verts)) < 1e-9);
    }

    #[test]
    fn separates_parts_that_share_a_bounding_box() {
        // Precisely the case the coarse corpus signature could not separate, and why growing that
        // catalogue cost nine points of precision.
        let (p, f, h) = screwish();
        let plate: Vec<Face> = (0..3)
            .map(|i| {
                face(
                    i,
                    SurfaceKind::Plane,
                    SurfaceParams::Plane,
                    [0.0, 0.0, i as f64 * 5.0],
                    1,
                )
            })
            .collect();
        let d = compute(&p, &f, &h, &screwish_verts()).distance(&compute(
            &p,
            &plate,
            &h,
            &screwish_verts(),
        ));
        assert!(
            d > 0.2,
            "same bbox, different geometry must separate; got {d}"
        );
    }

    #[test]
    fn separates_different_sizes() {
        // Scale-aware by design: an M3 and an M8 are different parts and must not collide.
        let (p3, f3, h) = screwish();
        let f8: Vec<Face> = vec![
            face(
                0,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 4.0 },
                [0.0, 0.0, 0.0],
                1,
            ),
            face(
                1,
                SurfaceKind::Cylinder,
                SurfaceParams::Cylinder { radius: 6.5 },
                [0.0, 0.0, 16.0],
                1,
            ),
            face(
                2,
                SurfaceKind::Plane,
                SurfaceParams::Plane,
                [0.0, 0.0, 20.0],
                2,
            ),
        ];
        let p8 = part([0.0, 0.0, 0.0, 13.0, 13.0, 20.0], 3);
        assert!(
            compute(&p3, &f3, &h, &screwish_verts()).distance(&compute(
                &p8,
                &f8,
                &h,
                &screwish_verts()
            )) > 0.05
        );
    }

    #[test]
    fn hole_pattern_contributes() {
        let (p, f, _) = screwish();
        let none = compute(&p, &f, &[], &screwish_verts());
        let drilled = compute(
            &p,
            &f,
            &[hole(3.0), hole(3.0), hole(5.0)],
            &screwish_verts(),
        );
        assert!(
            none.distance(&drilled) > 1e-6,
            "holes must change the descriptor"
        );
    }

    #[test]
    fn curvature_is_exact_for_analytic_surfaces() {
        // A cylinder's curvature is 1/r, read from the parameter — no evaluation, no sampling.
        let (p, _, h) = screwish();
        let thin = vec![face(
            0,
            SurfaceKind::Cylinder,
            SurfaceParams::Cylinder { radius: 0.5 },
            [0.0; 3],
            1,
        )];
        let fat = vec![face(
            0,
            SurfaceKind::Cylinder,
            SurfaceParams::Cylinder { radius: 5.0 },
            [0.0; 3],
            1,
        )];
        assert!(
            compute(&p, &thin, &h, &screwish_verts()).distance(&compute(
                &p,
                &fat,
                &h,
                &screwish_verts()
            )) > 1e-6
        );
    }

    #[test]
    fn an_empty_part_does_not_panic_and_stays_comparable() {
        // Degenerate input must still produce a well-formed descriptor. It is not the zero vector —
        // the global-ratio block saturates rather than vanishing — so it remains comparable, which
        // is what a caller needs.
        let p = part([0.0; 6], 0);
        let fp = compute(&p, &[], &[], &[]);
        assert_eq!(fp.len(), DIMS);
        assert!(fp.distance(&fp) < 1e-12, "a descriptor must equal itself");
        assert!(
            fp.0.iter().any(|v| *v != 0),
            "and must not collapse to the zero vector"
        );
    }

    #[test]
    fn a_mismatched_length_compares_as_maximally_distant() {
        let (p, f, h) = screwish();
        let a = compute(&p, &f, &h, &screwish_verts());
        assert_eq!(a.distance(&Fingerprint(vec![1i8, 2, 3])), 2.0);
    }

    #[test]
    fn distance_is_symmetric_and_bounded() {
        let (p, f, h) = screwish();
        let a = compute(&p, &f, &h, &screwish_verts());
        let plate = vec![face(
            0,
            SurfaceKind::Plane,
            SurfaceParams::Plane,
            [0.0; 3],
            1,
        )];
        let b = compute(&p, &plate, &h, &screwish_verts());
        let d = a.distance(&b);
        assert!((d - b.distance(&a)).abs() < 1e-12);
        assert!((0.0..=2.0).contains(&d));
    }

    #[test]
    fn round_trips_through_json() {
        let (p, f, h) = screwish();
        let fp = compute(&p, &f, &h, &screwish_verts());
        let s = serde_json::to_string(&fp).unwrap();
        assert_eq!(serde_json::from_str::<Fingerprint>(&s).unwrap(), fp);
    }
}
