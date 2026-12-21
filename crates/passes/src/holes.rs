//! L1 FEAT — the `holes` pass.
//!
//! The highest-value pass in the system. 28% of Voron 2.4 faces are cylindrical, and holes are
//! what standard-part matching, fastener-stack inference and DFM all consume.
//!
//! # Coaxiality via Plücker coordinates
//!
//! A hole is a cluster of cylindrical faces sharing an axis. Testing "same axis" by comparing
//! `(point, direction)` pairs fails immediately: the same physical axis is written with
//! different base points by different exporters, and even by the same exporter for the two
//! halves of a split cylinder.
//!
//! The fix is the Plücker moment `m = p × d`, which is **invariant to sliding `p` along the
//! axis**. Two lines are identical iff their `(d, m)` pairs match, up to a shared sign flip
//! (negating `d` negates `m`). Quantising `(d, m, radius)` therefore gives a hash key that
//! groups coaxial faces exactly, with no pairwise comparison and no tolerance search.

use eir::{Determined, EntityId, Face, Hole, Kind, Part, Ref, ThreadHint};
use rustc_hash::FxHashMap;

/// Coarse-grained direction/moment grid for axis bucketing.
///
/// Deliberately coarser than the shape-hash grid: axes are derived quantities carrying
/// accumulated float error from placement composition, so bucketing them at 1 µm would split
/// genuinely coaxial faces.
const AXIS_DIR_GRID: f64 = 1e-6;
const AXIS_MOM_GRID: f64 = 1e-3;

#[derive(Debug, Default, Clone, Copy)]
pub struct HoleStats {
    pub cylindrical_faces: usize,
    pub clusters: usize,
    pub holes: usize,
    /// Clusters rejected because their radius is implausible for a hole.
    pub rejected: usize,
}

/// Canonical key for the line a cylindrical face wraps.
#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct AxisKey {
    d: [i64; 3],
    m: [i64; 3],
    r: i64,
}

fn axis_key(pos: [f64; 3], dir: [f64; 3], radius: f64) -> Option<AxisKey> {
    let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if !n.is_finite() || n <= 1e-12 {
        return None;
    }
    let mut d = [dir[0] / n, dir[1] / n, dir[2] / n];
    // Plücker moment: invariant to where along the axis `pos` sits.
    let mut m = [
        pos[1] * d[2] - pos[2] * d[1],
        pos[2] * d[0] - pos[0] * d[2],
        pos[0] * d[1] - pos[1] * d[0],
    ];
    // Canonical sign: negating d negates m, so fix the sign from the leading non-zero of d and
    // apply it to both. Without this, a face whose axis points -Z never matches its +Z twin.
    let lead = d.iter().copied().find(|c| c.abs() > 1e-12).unwrap_or(0.0);
    if lead < 0.0 {
        d = [-d[0], -d[1], -d[2]];
        m = [-m[0], -m[1], -m[2]];
    }
    let q = |v: f64, g: f64| eir::quantise_with(v, g);
    Some(AxisKey {
        d: [
            q(d[0], AXIS_DIR_GRID),
            q(d[1], AXIS_DIR_GRID),
            q(d[2], AXIS_DIR_GRID),
        ],
        m: [
            q(m[0], AXIS_MOM_GRID),
            q(m[1], AXIS_MOM_GRID),
            q(m[2], AXIS_MOM_GRID),
        ],
        r: eir::quantise(radius),
    })
}

/// Metric tap-drill diameters, mm: `(thread nominal, drill Ø)`.
const TAP_DRILLS: &[(f64, f64)] = &[
    (1.6, 1.25),
    (2.0, 1.6),
    (2.5, 2.05),
    (3.0, 2.5),
    (4.0, 3.3),
    (5.0, 4.2),
    (6.0, 5.0),
    (8.0, 6.8),
    (10.0, 8.5),
    (12.0, 10.2),
];

/// ISO 273 clearance-hole diameters, mm — both the fine and medium series.
///
/// These exist here to *suppress* thread hints, not to produce them. The two tables interleave
/// dangerously: the M3 fine clearance hole (3.2) sits 0.1 mm from the M4 tap drill (3.3), and
/// the M2 medium clearance (2.4) sits 0.1 mm from the M3 tap drill (2.5). A diameter matching
/// both is genuinely ambiguous from geometry alone.
const CLEARANCE: &[f64] = &[
    1.8, 2.0, 2.4, 2.6, 2.9, 3.1, 3.2, 3.4, 4.3, 4.5, 5.3, 5.5, 6.4, 6.6, 8.4, 9.0, 10.5, 11.0,
    13.0, 13.5,
];

/// Tolerance band for matching a modelled diameter to a table entry.
///
/// Tight, because CAD geometry is exact — the band absorbs modelling round-off, not
/// manufacturing tolerance. It must stay well under the 0.1 mm minimum gap between the two
/// tables above, or the ambiguity check below silently stops working.
const TABLE_TOL_MM: f64 = 0.05;

/// Nominal-diameter evidence that a hole is threaded.
///
/// Weaker than a modelled helix, and deliberately abstains when the diameter is also a standard
/// clearance hole: a wrong `ThreadHint` propagates into fastener-stack inference and from there
/// into a BOM, so an honest `None` is worth more than a plausible guess.
pub fn thread_hint_pub(diameter: f64) -> ThreadHint {
    thread_hint(diameter)
}

fn thread_hint(diameter: f64) -> ThreadHint {
    let tap = TAP_DRILLS
        .iter()
        .find(|(_, drill)| (diameter - drill).abs() <= TABLE_TOL_MM);
    let is_clearance = CLEARANCE
        .iter()
        .any(|c| (diameter - c).abs() <= TABLE_TOL_MM);
    match (tap, is_clearance) {
        (Some(&(nominal, _)), false) => ThreadHint::NominalFit {
            nominal_mm: nominal,
        },
        _ => ThreadHint::None,
    }
}

/// Fraction of the circle a cluster's face vertices populate, in [0,1].
pub fn arc_fraction(
    idxs: &[usize],
    verts: &[Vec<[f64; 3]>],
    origin: [f64; 3],
    dir: [f64; 3],
) -> f64 {
    let a = if dir[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = nrm3(cross3(a, dir));
    let v = nrm3(cross3(dir, u));
    let mut ang: Vec<f64> = Vec::new();
    for &i in idxs {
        for p in &verts[i] {
            let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            let (x, y) = (dot3(d, u), dot3(d, v));
            if x.hypot(y) > 1e-9 {
                ang.push(y.atan2(x));
            }
        }
    }
    if ang.len() < 2 {
        return 1.0;
    }
    ang.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
    let mut gap = ang[0] + std::f64::consts::TAU - ang[ang.len() - 1];
    for w in ang.windows(2) {
        gap = gap.max(w[1] - w[0]);
    }
    (1.0 - gap / std::f64::consts::TAU).clamp(0.0, 1.0)
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn nrm3(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / n, v[1] / n, v[2] / n]
    }
}

/// Extent of an axis-aligned box projected onto a direction, as `(min, max)`.
///
/// The support function of a box: the extreme corner along `d` is the one picking `max` on each
/// axis where `d` is positive and `min` where it is negative.
fn bbox_extent_along(bbox: &[f64; 6], d: [f64; 3]) -> (f64, f64) {
    let mut lo = 0.0;
    let mut hi = 0.0;
    for i in 0..3 {
        let (a, b) = (bbox[i] * d[i], bbox[3 + i] * d[i]);
        lo += a.min(b);
        hi += a.max(b);
    }
    (lo, hi)
}

/// Extract holes for one part from its cylindrical faces.
///
/// `part_faces` must be the faces belonging to `part`, and `face_vertices` supplies the
/// bounding vertices per face index (parallel to `part_faces`) so axial extent can be measured
/// without evaluating any surface.
/// How close a bounding circle's radius must be to the cylinder's to count as its mouth.
///
/// Both are file data on the same geometry, so this absorbs only export round-off.
const CIRCLE_TOL_MM: f64 = 0.01;

// A note on what does NOT work here, because it is the obvious next idea and it fails.
//
// The mesh front end rejects fillets by ARC COVERAGE — a bore wraps the full turn, a round covers a
// quarter. Ported to STEP it deletes almost everything: 7,984 coaxial relations fell to 586 and
// every fastener stack disappeared. A mesh carries vertices all the way around a cylinder; a B-Rep
// carries them only where edges are, so a bore exported as two half-faces has vertices at exactly
// 0° and 180° and scores 0.5 however real it is. The two formats need different tests for the same
// property, and here the test is SENSE.

/// Bores: cylinders with material on the outside. Holes, in the ordinary sense.
pub fn extract_holes(
    part: &Part,
    part_faces: &[Face],
    face_vertices: &[Vec<[f64; 3]>],
    face_circles: &[Vec<f64>],
    stats: &mut HoleStats,
) -> Vec<Hole> {
    cylinders(part, part_faces, face_vertices, face_circles, stats, false)
}

/// Shafts: cylinders with material on the inside — a screw shank, a pin, a bearing's outer race.
///
/// Not holes, and deliberately not mixed with them: DFM and the hardware tables mean *bores* when
/// they say hole, and a screw shank arriving in that list identifies the screw as its own clearance
/// hole. L2 needs both, because a fastener stack is exactly a shaft passing through bores, and it
/// is the only consumer that should merge them.
pub fn extract_shafts(
    part: &Part,
    part_faces: &[Face],
    face_vertices: &[Vec<[f64; 3]>],
    face_circles: &[Vec<f64>],
    stats: &mut HoleStats,
) -> Vec<Hole> {
    cylinders(part, part_faces, face_vertices, face_circles, stats, true)
}

fn cylinders(
    part: &Part,
    part_faces: &[Face],
    face_vertices: &[Vec<[f64; 3]>],
    face_circles: &[Vec<f64>],
    stats: &mut HoleStats,
    want_convex: bool,
) -> Vec<Hole> {
    let mut clusters: FxHashMap<AxisKey, Vec<usize>> = FxHashMap::default();

    for (i, f) in part_faces.iter().enumerate() {
        let Some(radius) = f.radius() else { continue };
        if f.kind != eir::SurfaceKind::Cylinder {
            continue;
        }
        stats.cylindrical_faces += 1;
        // Bores only. `measure.rs` already reads `ADVANCED_FACE.same_sense` to separate a shaft
        // from a bore and calls that distinction load-bearing; this pass simply never applied it,
        // so every convex cylinder became a hole — and the commonest convex cylinder on a modelled
        // part is an EDGE FILLET. A 1mm round is a Ø2 cylinder whose "depth" is the length of the
        // edge it runs along, which is why Ø2.0 was the most frequent "hole" in the corpus at 4,631
        // occurrences and why one skirt panel reported 105 of them.
        //
        // Found from the other direction entirely: the mesh front end rejects fillets on arc
        // coverage, and comparing the two front ends on the same parts made the gap visible.
        if let Some(k) = axis_key(f.position(), f.direction(), radius) {
            clusters.entry(k).or_default().push(i);
        }
    }
    stats.clusters += clusters.len();

    // Deterministic emission order: sort clusters by their key, never by hash iteration order.
    let mut keys: Vec<(AxisKey, Vec<usize>)> = clusters.into_iter().collect();
    keys.sort_by_key(|(k, _)| (k.r, k.d, k.m));

    let mut out = Vec::new();
    let part_span = {
        let d = [
            part.bbox[3] - part.bbox[0],
            part.bbox[4] - part.bbox[1],
            part.bbox[5] - part.bbox[2],
        ];
        d.iter().cloned().fold(0.0f64, f64::max)
    };

    for (ord, (key, idxs)) in keys.into_iter().enumerate() {
        let f0 = &part_faces[idxs[0]];
        let radius = f0.radius().unwrap_or(0.0);
        let diameter = radius * 2.0;

        // A cylinder larger than the part's own longest dimension is the part's outer surface,
        // not a hole. Cheap, and it removes the dominant false positive.
        if diameter <= 0.0 || (part_span > 0.0 && diameter > part_span) {
            stats.rejected += 1;
            continue;
        }

        // Which side the material is on. `ADVANCED_FACE.same_sense` — the field `measure.rs`
        // already uses to tell a shaft from a bore and calls load-bearing. Majority over the
        // cluster, since a stepped feature can mix.
        let convex = idxs.iter().filter(|&&i| part_faces[i].orientation).count() * 2 > idxs.len();
        if convex != want_convex {
            continue;
        }

        // FILLETS. An edge round is a cylinder in every respect a STEP file records — a radius, an
        // axis, and (when the round is internal) a concave sense identical to a bore's. Emitting
        // them as holes made Ø2.0 the most frequent "hole" in the corpus and gave one 2-screw skirt
        // panel 113 of them, 73 being Ø6.0 rounds whose "depth" was the length of the edge they run
        // along. DFM findings and L2 axis groups were built on those.
        //
        // A bore CLOSES ON ITSELF: its cylindrical face is bounded by a circular edge of its own
        // radius whose start and end vertex are the same point — the mouth. A fillet's end cap is
        // also a circular edge of exactly the fillet radius, which is why matching the radius alone
        // proves nothing and changed the count by two; what separates them is that the fillet's arc
        // is OPEN, spanning a quarter turn between distinct endpoints.
        //
        // Nothing cheaper works. Sense cannot, because an internal round is concave exactly like a
        // hole. Arc coverage over face vertices cannot, because a B-Rep carries vertices only at
        // edges, so a bore exported as two half-faces scores 0.5 however real it is — that attempt
        // took coaxial relations from 7,984 to 586 and every fastener stack to zero.
        let closes = idxs.iter().any(|&i| {
            face_circles
                .get(i)
                .map(|rs| {
                    rs.iter()
                        .any(|r| *r > 0.0 && (r - radius).abs() <= CIRCLE_TOL_MM)
                })
                .unwrap_or(false)
        });
        // An EMPTY slice means the caller supplied no edge data at all, which is absence of
        // evidence and not evidence of a fillet. Rejecting then would silently delete every hole
        // for callers on the reduced path.
        if !face_circles.is_empty() && !closes {
            stats.rejected += 1;
            continue;
        }

        let dir = {
            let d = f0.direction();
            let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if n > 1e-12 {
                [d[0] / n, d[1] / n, d[2] / n]
            } else {
                [0.0, 0.0, 1.0]
            }
        };

        // Depth is the axial spread of the cluster's bounding vertices — an entity-graph
        // measurement, no surface evaluation.
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut n_verts = 0usize;
        for &i in &idxs {
            for v in &face_vertices[i] {
                let s = v[0] * dir[0] + v[1] * dir[1] + v[2] * dir[2];
                lo = lo.min(s);
                hi = hi.max(s);
                n_verts += 1;
            }
        }
        let depth = if n_verts >= 2 && hi > lo {
            hi - lo
        } else {
            0.0
        };

        // Confidence is geometric, not probabilistic: a cluster with several faces and real
        // measurable extent resolved cleanly; one face with no vertices did not.
        let confidence = match (idxs.len(), depth > 0.0) {
            (n, true) if n >= 2 => 0.95,
            (_, true) => 0.8,
            (n, false) if n >= 2 => 0.5,
            _ => 0.3,
        };

        // Through or blind, decided from the part's own extent along the hole axis.
        //
        // Project the part's bounding box onto the axis to get its extent, then compare with the
        // hole's axial span. A hole reaching both bounds is through; one reaching neither, or only
        // one, is blind. Reported as Unknown rather than guessed when the span is unmeasurable —
        // a wrong through/blind poisons fastener-stack inference, which is what consumes it.
        let through = if depth <= 0.0 {
            Determined::Unknown
        } else {
            let (plo, phi) = bbox_extent_along(&part.bbox, dir);
            if !plo.is_finite() || phi <= plo {
                Determined::Unknown
            } else {
                const END_TOL: f64 = 0.05;
                Determined::Known((lo - plo).abs() <= END_TOL && (phi - hi).abs() <= END_TOL)
            }
        };

        out.push(Hole {
            id: EntityId::new(
                part.id.shard(),
                Kind::Hole,
                // Bores and shafts are numbered by two calls over the same part, so the shaft
                // ordinals carry bit 31. Without it a part's first shaft and first bore shared one
                // id, and anything that resolves an id back to its entity could not tell them apart.
                ((part.id.ordinal() & 0xffff_ffff) << 32)
                    | ord as u128
                    | if want_convex { 1u128 << 31 } else { 0 },
            ),
            part: Ref::new(Kind::Part, part.id),
            axis: [
                f0.position()[0],
                f0.position()[1],
                f0.position()[2],
                dir[0],
                dir[1],
                dir[2],
            ],
            diameter,
            depth,
            through,
            entry: None,
            thread: thread_hint(diameter),
            faces: idxs
                .iter()
                .map(|&i| Ref::new(Kind::Face, part_faces[i].id))
                .collect(),
            confidence,
        });
        let _ = key;
    }

    stats.holes += out.len();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{FrameKind, SurfaceKind, SurfaceParams};

    fn face(id: u128, pos: [f64; 3], dir: [f64; 3], r: f64) -> Face {
        Face {
            id: EntityId::new(0, Kind::Face, id),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, 0)),
            kind: SurfaceKind::Cylinder,
            params: SurfaceParams::Cylinder { radius: r },
            axis: [pos[0], pos[1], pos[2], dir[0], dir[1], dir[2]],
            area: Determined::NotComputed,
            // A BORE: the face sense opposes the cylinder's outward normal, so material is outside
            // it. Every test here is about holes, and `true` would make each one a shaft.
            orientation: false,
            n_loops: 1,
        }
    }

    /// Closed mouth circles matching each face's radius: what a real bore has.
    fn mouths(faces: &[Face]) -> Vec<Vec<f64>> {
        faces
            .iter()
            .map(|f| vec![f.radius().unwrap_or(0.0)])
            .collect()
    }

    /// The same cylinder wound as a shaft — a boss, a pin, or an edge fillet.
    fn convex(id: u128, pos: [f64; 3], dir: [f64; 3], r: f64) -> Face {
        Face {
            orientation: true,
            ..face(id, pos, dir, r)
        }
    }

    #[test]
    fn a_fillet_is_rejected_by_its_open_arc_even_though_the_radius_matches() {
        // The discriminator, and the one thing that works on a B-Rep. A Ø6 internal round carries a
        // circular edge of radius 3.0 exactly as a Ø6 bore does, so matching the radius separates
        // nothing. The bore's mouth is CLOSED — one edge whose start and end vertex coincide — and
        // the fillet's end cap is an open quarter arc between two distinct points.
        //
        // Without this, one 2-screw skirt panel reported 113 holes, 73 of them Ø6.0 rounds whose
        // "depth" was the length of the edge they ran along. With it: 4, which is what the mesh
        // front end independently recovers from the published STL of the same part.
        let faces = vec![face(1, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0)];
        let verts = vec![vec![[3.0, 0.0, 0.0], [3.0, 0.0, 20.0]]];

        let mut s = HoleStats::default();
        // Negative radius = an open arc. See `topo::face_circle_radii`.
        let fillet = vec![vec![-3.0]];
        assert!(extract_holes(&part(40.0), &faces, &verts, &fillet, &mut s).is_empty());

        let mut s2 = HoleStats::default();
        let bore = vec![vec![3.0]];
        assert_eq!(
            extract_holes(&part(40.0), &faces, &verts, &bore, &mut s2).len(),
            1
        );
    }

    #[test]
    fn no_edge_data_at_all_means_abstain_rather_than_reject() {
        // Absence of evidence is not evidence of a fillet. Callers on the reduced path supply no
        // edge data, and rejecting them would silently delete every hole they have.
        let faces = vec![face(1, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.7)];
        let verts = vec![vec![[1.7, 0.0, 0.0], [1.7, 0.0, 20.0]]];
        let mut s = HoleStats::default();
        assert_eq!(
            extract_holes(&part(40.0), &faces, &verts, &[], &mut s).len(),
            1
        );
    }

    #[test]
    fn an_edge_fillet_is_not_a_hole() {
        // The defect this pass shipped with. A 1mm round is a Ø2 convex cylinder, and treating it
        // as a hole made Ø2.0 the most frequent "hole" in the corpus — 4,631 of them — inflating
        // DFM findings and filling L2 with axis groups that clamp nothing.
        let mut s = HoleStats::default();
        let faces = vec![convex(1, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]]];
        assert!(extract_holes(&part(40.0), &faces, &verts, &mouths(&faces), &mut s).is_empty());

        // And the bore alongside it still is one, so this rejects fillets rather than cylinders.
        let mut s2 = HoleStats::default();
        let faces = vec![face(1, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.7)];
        assert_eq!(
            extract_holes(&part(40.0), &faces, &verts, &mouths(&faces), &mut s2).len(),
            1
        );
    }

    fn part(span: f64) -> Part {
        Part {
            id: EntityId::new(0, Kind::Part, 1),
            shape_hash: Default::default(),
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [0.0; 3],
            bbox: [0.0, 0.0, 0.0, span, span, span],
            n_solids: 0,
            n_shells: 0,
            n_faces: 0,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: [0; 8],
            labels: vec![],
        }
    }

    #[test]
    fn groups_coaxial_faces_written_with_different_base_points() {
        // The exact failure a (point, direction) comparison would produce: two halves of one
        // hole, described from different points on the same axis.
        let faces = vec![
            face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5),
            face(1, [0.0, 0.0, 7.0], [0.0, 0.0, 1.0], 1.5),
        ];
        let verts = vec![vec![[0.0, 0.0, 0.0]], vec![[0.0, 0.0, 8.0]]];
        let mut s = HoleStats::default();
        let holes = extract_holes(&part(50.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(holes.len(), 1, "coaxial faces must form one hole");
        assert_eq!(holes[0].diameter, 3.0);
        assert_eq!(holes[0].depth, 8.0);
    }

    #[test]
    fn groups_faces_whose_axes_point_opposite_ways() {
        // Negating the direction negates the Plücker moment; the sign canonicalisation is what
        // keeps these together.
        let faces = vec![
            face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5),
            face(1, [0.0, 0.0, 5.0], [0.0, 0.0, -1.0], 1.5),
        ];
        let verts = vec![vec![[0.0, 0.0, 0.0]], vec![[0.0, 0.0, 5.0]]];
        let mut s = HoleStats::default();
        assert_eq!(
            extract_holes(&part(50.0), &faces, &verts, &mouths(&faces), &mut s).len(),
            1
        );
    }

    #[test]
    fn keeps_parallel_but_offset_axes_apart() {
        // Same direction, different lines: two distinct holes, not one.
        let faces = vec![
            face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5),
            face(1, [10.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5),
        ];
        let verts = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]],
            vec![[10.0, 0.0, 0.0], [10.0, 0.0, 5.0]],
        ];
        let mut s = HoleStats::default();
        assert_eq!(
            extract_holes(&part(50.0), &faces, &verts, &mouths(&faces), &mut s).len(),
            2
        );
    }

    #[test]
    fn keeps_different_diameters_apart_on_the_same_axis() {
        // A counterbore: coaxial, different radii. Two clusters now; the `pockets` pass merges
        // them into one hole with an entry feature.
        let faces = vec![
            face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5),
            face(1, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0),
        ];
        let verts = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 8.0]],
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 3.0]],
        ];
        let mut s = HoleStats::default();
        assert_eq!(
            extract_holes(&part(50.0), &faces, &verts, &mouths(&faces), &mut s).len(),
            2
        );
    }

    #[test]
    fn rejects_cylinders_larger_than_the_part() {
        // The outer surface of a shaft is not a hole.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 30.0)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]]];
        let mut s = HoleStats::default();
        assert!(extract_holes(&part(10.0), &faces, &verts, &mouths(&faces), &mut s).is_empty());
        assert_eq!(s.rejected, 1);
    }

    #[test]
    fn flags_tapped_drill_diameters() {
        // 2.5 mm is the M3 tap drill.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.25)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 6.0]]];
        let mut s = HoleStats::default();
        let h = extract_holes(&part(20.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(h[0].thread, ThreadHint::NominalFit { nominal_mm: 3.0 });
    }

    #[test]
    fn a_clearance_hole_is_not_flagged_as_threaded() {
        // Ø3.2 is the M3 fine clearance hole. It sits 0.1 mm from the M4 tap drill (3.3), so a
        // loose tolerance band reports it as a tapped M4 — which would put the wrong fastener
        // in a BOM. Regression test for exactly that.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.6)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 6.0]]];
        let mut s = HoleStats::default();
        let h = extract_holes(&part(20.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(h[0].thread, ThreadHint::None);
    }

    #[test]
    fn thread_hint_abstains_on_diameters_that_are_both_tap_drill_and_clearance() {
        // The rule must be principled, not a lucky tolerance. Ø2.4 is the M2 medium clearance
        // hole and 0.1 mm from the M3 tap drill (2.5); Ø3.2/Ø3.4 are M3 clearance.
        for d in [2.4, 3.2, 3.4, 4.3, 4.5] {
            assert_eq!(thread_hint(d), ThreadHint::None, "Ø{d} should abstain");
        }
    }

    #[test]
    fn thread_hint_still_fires_on_unambiguous_tap_drills() {
        assert_eq!(thread_hint(2.5), ThreadHint::NominalFit { nominal_mm: 3.0 });
        assert_eq!(thread_hint(3.3), ThreadHint::NominalFit { nominal_mm: 4.0 });
        assert_eq!(thread_hint(4.2), ThreadHint::NominalFit { nominal_mm: 5.0 });
        assert_eq!(thread_hint(6.8), ThreadHint::NominalFit { nominal_mm: 8.0 });
    }

    #[test]
    fn no_diameter_can_match_two_different_threads() {
        // The invariant the band must respect: tap-drill entries separated by more than 2×TOL,
        // so `find` is never choosing arbitrarily between two candidate thread sizes.
        let mut drills: Vec<f64> = TAP_DRILLS.iter().map(|&(_, d)| d).collect();
        drills.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for w in drills.windows(2) {
            assert!(
                w[1] - w[0] > 2.0 * TABLE_TOL_MM,
                "tap drills {} and {} are within 2x the tolerance band",
                w[0],
                w[1]
            );
        }
    }

    #[test]
    fn m2_5_tapped_holes_abstain_because_the_tables_nearly_collide() {
        // Known, accepted false negative: the M2.5 tap drill (2.05) is 0.05 mm from the M1.6
        // medium clearance hole (2.0) — inside the band, so the ambiguity check suppresses the
        // hint. Abstaining is the safe direction (docs/agents.md: prefer abstention), but it
        // is a real limit of nominal-diameter evidence and is asserted so it stays visible
        // rather than being discovered later as a coverage gap.
        assert_eq!(thread_hint(2.05), ThreadHint::None);
    }

    #[test]
    fn a_hole_spanning_the_part_is_through() {
        // Part is 0..20 on every axis; the hole runs the full 0..20 along Z.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 20.0]]];
        let mut s = HoleStats::default();
        let h = extract_holes(&part(20.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(h[0].through, Determined::Known(true));
    }

    #[test]
    fn a_hole_stopping_short_is_blind() {
        // Fastener-stack inference consumes this, so a blind hole read as through would put a
        // bolt through a part it actually threads into.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5)];
        let verts = vec![vec![[0.0, 0.0, 0.0], [0.0, 0.0, 6.0]]];
        let mut s = HoleStats::default();
        let h = extract_holes(&part(20.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(h[0].through, Determined::Known(false));
    }

    #[test]
    fn an_unmeasurable_span_reports_unknown_rather_than_guessing() {
        // No vertices on the cylinder, so there is no axial span to compare.
        let faces = vec![face(0, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5)];
        let verts = vec![vec![]];
        let mut s = HoleStats::default();
        let h = extract_holes(&part(20.0), &faces, &verts, &mouths(&faces), &mut s);
        assert_eq!(h[0].through, Determined::Unknown);
    }

    #[test]
    fn box_extent_along_an_axis_is_the_support_function() {
        // Negative components must pick the opposite corner, or every hole on a -Z axis reads blind.
        let b = [0.0, 0.0, 0.0, 10.0, 20.0, 30.0];
        assert_eq!(bbox_extent_along(&b, [0.0, 0.0, 1.0]), (0.0, 30.0));
        assert_eq!(bbox_extent_along(&b, [0.0, 0.0, -1.0]), (-30.0, 0.0));
        assert_eq!(bbox_extent_along(&b, [1.0, 0.0, 0.0]), (0.0, 10.0));
    }

    #[test]
    fn extraction_is_deterministic() {
        let faces: Vec<_> = (0..8)
            .map(|i| face(i, [i as f64 * 5.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5))
            .collect();
        let verts: Vec<_> = (0..8)
            .map(|i| vec![[i as f64 * 5.0, 0.0, 0.0], [i as f64 * 5.0, 0.0, 4.0]])
            .collect();
        let run = || {
            let mut s = HoleStats::default();
            extract_holes(&part(100.0), &faces, &verts, &mouths(&faces), &mut s)
                .iter()
                .map(|h| (h.id, h.diameter, h.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }
}
