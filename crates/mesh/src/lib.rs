//! STL ingest, and the feature recovery that makes it useful.
//!
//! # Why this is a different problem, not a second parser
//!
//! ADR-0003 is the finding the whole compiler rests on: a STEP file *declares* that a face is a
//! cylinder of radius r about axis a, so hole detection and standard-part matching are entity-graph
//! reads rather than kernel geometry. **A mesh declares nothing.** It is a bag of triangles, and
//! every advantage that ADR-0003 buys evaporates.
//!
//! So this does not parse a mesh into the IR. It **recovers** the analytic surfaces the IR is built
//! on — which is feature recognition, an approximation, and honest about being one.
//!
//! # How cylinders are found
//!
//! A tessellated cylinder has a signature that survives triangulation: every interior edge running
//! *along* the surface is parallel to the axis, and the two facets meeting there have normals that
//! are both perpendicular to that edge. Nothing else on a typical part looks like that — a plane's
//! interior edges have coplanar neighbours, and a sphere's edge normals are not perpendicular to
//! any single direction.
//!
//! So: find those edges, group them by direction, fit a circle to each group in the perpendicular
//! plane, and keep the fits that are actually circular. The radius and axis that come out are the
//! same two numbers a STEP `CYLINDRICAL_SURFACE` would have handed over for free.
//!
//! # What it cannot do, and says so
//!
//! * **Tolerance is tessellation-limited.** A cylinder faceted at 1° carries a radius error of about
//!   `r·(1−cos 0.5°)`; at 10° it is 40× worse. The recovered radius reports its own residual so a
//!   caller can refuse to match on a bad fit rather than matching on a confident wrong number.
//! * **No units.** STL has no unit declaration at all. Millimetres are assumed because every printer
//!   toolchain writes them, and that assumption is stated rather than buried.
//! * **No assembly, no instances, no labels.** One STL is one body. There is no product structure to
//!   walk, so nothing here can produce a BOM — an STL of a whole machine is a single part as far as
//!   the format is concerned.

use anyhow::{bail, Context, Result};

/// A triangle with its stored normal.
#[derive(Debug, Clone, Copy)]
pub struct Tri {
    pub v: [[f32; 3]; 3],
    pub n: [f32; 3],
}

/// A recovered analytic surface.
#[derive(Debug, Clone)]
pub enum Feature {
    Plane {
        normal: [f64; 3],
        offset: f64,
        area: f64,
        tris: usize,
    },
    /// A recovered cylinder. `radius` is the NOMINAL radius and is tessellation-independent.
    ///
    /// That surprised me and it is worth stating plainly, because the obvious worry is wrong.
    /// Rulings are the mesh's own vertices, and every exporter places vertices *on* the surface —
    /// so they lie on the true circle whether the cylinder has 16 facets or 960, and the fit
    /// recovers 4.000 from both. Radius error is not the tessellation risk here.
    ///
    /// What *is* tessellation-limited is the surface BETWEEN rulings, which is flat. That makes a
    /// faceted hole passable only to `radius·cos(facet/2)` — the inscribed circle — while a faceted
    /// shaft still measures `radius` at its widest. `facet_rad` carries that, so a clearance check
    /// can be right about which of the two it is holding.
    Cylinder {
        axis: [f64; 3],
        point: [f64; 3],
        radius: f64,
        residual: f64,
        /// Facet angle in radians, from the ruling spacing. The scale of what faceting costs.
        facet_rad: f64,
        /// Which side the material is on. The mesh's answer to STEP's `same_sense`.
        sense: Sense,
        /// Extent along the axis, mm — the hole's depth or the boss's height.
        length: f64,
        tris: usize,
    },
}

/// Which side of a cylindrical surface the solid material lies on.
///
/// Without this a recovered cylinder is a diameter with no meaning: Ø3 could be a clearance hole or
/// an M3 shank, and the matcher's whole shaft-versus-bore distinction collapses. STEP declares it
/// (`same_sense` on the face), and a mesh does not — but it does not have to, because the facet
/// normals already point out of the solid. Toward the axis means the solid is outside: a bore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sense {
    /// Normals point inward. Material surrounds the surface — a hole, bore, or pocket.
    Bore,
    /// Normals point outward. Material is inside — a shaft, boss, or pin.
    Shaft,
}

/// Why a candidate band was not accepted as a cylinder.
///
/// Recovery is mostly rejection — the mesh offers far more circular-looking evidence than it has
/// cylinders — so the rejections are where the behaviour actually lives. Without them a missing
/// hole is indistinguishable from a hole that was never seen, and the two need completely
/// different fixes.
#[derive(Debug, Clone)]
pub struct Reject {
    pub radius: f64,
    pub rulings: usize,
    pub reason: &'static str,
    pub detail: f64,
}

/// Everything recovered from one mesh.
pub struct Recovered {
    pub rejected: Vec<Reject>,
    pub tris: usize,
    /// Triangles claimed by no cylinder. The share of the mesh that planes had to explain.
    pub unclaimed: usize,
    pub bbox: [f64; 6],
    pub features: Vec<Feature>,
}

impl Feature {
    /// The radius a pin actually passes through, for a cylinder used as a hole.
    ///
    /// Flat facets cut the corners off the circle, so a Ø3.0 hole at 16 facets passes Ø2.94 — which
    /// is why printed M3 clearance holes bind on parts that measure correct. A shaft has the
    /// opposite sign and keeps its full `radius`, so this is deliberately not applied inside
    /// `radius` itself: only the caller knows which side of the surface the material is on.
    pub fn passable_radius(&self) -> Option<f64> {
        match self {
            Feature::Cylinder {
                radius, facet_rad, ..
            } => Some(radius * (facet_rad / 2.0).cos()),
            _ => None,
        }
    }
}

impl Recovered {
    pub fn cylinders(&self) -> impl Iterator<Item = &Feature> {
        self.features
            .iter()
            .filter(|f| matches!(f, Feature::Cylinder { .. }))
    }
}

/// Parse a binary or ASCII STL.
///
/// The format is detected from the length, not the `solid` header: plenty of binary STLs begin with
/// the ASCII word `solid` in their 80-byte comment, and trusting that has broken every naive reader
/// ever written.
pub fn parse_stl(bytes: &[u8]) -> Result<Vec<Tri>> {
    if bytes.len() >= 84 {
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if bytes.len() == 84 + count * 50 {
            return Ok(parse_binary(bytes, count));
        }
    }
    if bytes.starts_with(b"solid") || bytes.starts_with(b"\nsolid") {
        return parse_ascii(std::str::from_utf8(bytes).context("ASCII STL was not UTF-8")?);
    }
    bail!(
        "not an STL: length {} matches neither a binary record count nor an ASCII header",
        bytes.len()
    )
}

fn parse_binary(b: &[u8], count: usize) -> Vec<Tri> {
    let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    (0..count)
        .map(|i| {
            let o = 84 + i * 50;
            Tri {
                n: [f(o), f(o + 4), f(o + 8)],
                v: [
                    [f(o + 12), f(o + 16), f(o + 20)],
                    [f(o + 24), f(o + 28), f(o + 32)],
                    [f(o + 36), f(o + 40), f(o + 44)],
                ],
            }
        })
        .collect()
}

fn parse_ascii(s: &str) -> Result<Vec<Tri>> {
    let mut out = Vec::new();
    let mut n = [0.0f32; 3];
    let mut v: Vec<[f32; 3]> = Vec::with_capacity(3);
    for line in s.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        match t.first().copied() {
            Some("facet") if t.len() >= 5 => {
                for k in 0..3 {
                    n[k] = t[2 + k].parse().unwrap_or(0.0);
                }
            }
            Some("vertex") if t.len() >= 4 => {
                let mut p = [0.0f32; 3];
                for k in 0..3 {
                    p[k] = t[1 + k].parse().unwrap_or(0.0);
                }
                v.push(p);
            }
            Some("endfacet") => {
                if v.len() == 3 {
                    out.push(Tri {
                        v: [v[0], v[1], v[2]],
                        n,
                    });
                }
                v.clear();
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Quantisation for grouping directions, in radians of angular tolerance.
///
/// A printed part's cylinder is typically faceted at 1–15°, so two rulings of the same cylinder can
/// differ by numerical noise but not by much. This is loose enough to survive that and tight enough
/// not to merge two genuinely different axes.
const DIR_TOL: f64 = 0.02;

/// Largest acceptable RMS circle-fit residual, as a fraction of radius.
///
/// A real cylinder tessellated at 15° sits around 0.9% off; anything past 5% is not a cylinder and
/// admitting it would put invented radii into the matcher.
const FIT_TOL: f64 = 0.05;

/// How parallel two rulings must be to belong to the same surface, as a dot product.
///
/// `cos(1.15°)`. Generous next to float noise and still far tighter than any real facet, so a
/// cylinder's rulings unite and a neighbouring surface's do not.
const DIR_COS: f64 = 0.9998;

/// How perpendicular a facet normal must be to an edge for that edge to be a ruling.
///
/// Swept over 0.02 / 0.06 / 0.12 against 26 parts with known holes: recall moved by 0.4 points and
/// precision by 1.1. The constants here are not what limits recovery, which is worth recording so
/// nobody spends another afternoon tuning them.
const PERP_TOL: f64 = 0.02;

/// Minimum rulings before a group is worth fitting. Three points define a circle, and fitting three
/// is how you find circles in noise.
const MIN_RULINGS: usize = 8;

/// Fraction of the circumference that must carry rulings.
///
/// A hole is surrounded by its own wall, so its rulings go all the way round and coverage is close
/// to 1. Set generously below that because a bore broken into by a slot or a cable channel — common
/// on printed parts — genuinely loses an arc, and rejecting those would trade false holes for
/// missing real ones.
const MIN_COVERAGE: f64 = 0.65;

/// Recover analytic features from a triangle soup.
pub fn recover(tris: &[Tri]) -> Recovered {
    let bbox = bbox_of(tris);
    // Cylinders FIRST, so planes see only what is left. Reversing this order reports every
    // cylinder twice — once correctly and once as a fan of its own facets.
    let (mut features, claimed, rejected) = cylinder_features(tris);
    merge_coaxial(&mut features);
    let unclaimed = claimed.iter().filter(|c| !**c).count();
    features.extend(plane_features(tris, &claimed));
    Recovered {
        rejected,
        tris: tris.len(),
        unclaimed,
        bbox,
        features,
    }
}

fn bbox_of(tris: &[Tri]) -> [f64; 6] {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for t in tris {
        for p in &t.v {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k] as f64);
                hi[k] = hi[k].max(p[k] as f64);
            }
        }
    }
    if tris.is_empty() {
        return [0.0; 6];
    }
    [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]]
}

/// Coplanar triangles sharing a normal are one planar face.
fn plane_features(tris: &[Tri], claimed: &[bool]) -> Vec<Feature> {
    use std::collections::HashMap;
    // Key on quantised (normal, plane offset): the same normal at a different offset is a different
    // face, and merging them would report one plane where a part has two.
    // (quantised normal x, y, z, quantised offset) → (area, triangles, normal, offset).
    type PlaneKey = (i64, i64, i64, i64);
    type PlaneGroup = (f64, usize, [f64; 3], f64);
    let mut groups: HashMap<PlaneKey, PlaneGroup> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        if claimed[i] {
            continue;
        }
        let n = unit(normal_of(t));
        let d = n[0] * t.v[0][0] as f64 + n[1] * t.v[0][1] as f64 + n[2] * t.v[0][2] as f64;
        let q = |v: f64| (v / DIR_TOL).round() as i64;
        let key = (q(n[0]), q(n[1]), q(n[2]), (d / 0.05).round() as i64);
        let e = groups.entry(key).or_insert((0.0, 0, n, d));
        e.0 += area_of(t);
        e.1 += 1;
    }
    groups
        .into_values()
        .filter(|(_, n_tris, _, _)| *n_tris >= 2)
        .map(|(area, tris, normal, offset)| Feature::Plane {
            normal,
            offset,
            area,
            tris,
        })
        .collect()
}

/// Find cylinders from the edges that run along them.
/// Cylinders, and the triangles they account for.
///
/// The second return value is what stops a cylinder being reported a second time as a fan of tiny
/// planes: a tessellated cylinder's facets come in COPLANAR PAIRS — two triangles per quad — so
/// they sail through any plane grouping that only asks for two coplanar triangles. On one real
/// bracket that turned 20 bores into 1,781 "planes". A triangle belongs to one surface.
fn cylinder_features(tris: &[Tri]) -> (Vec<Feature>, Vec<bool>, Vec<Reject>) {
    use std::collections::HashMap;

    // Edge → the triangles that use it, keyed on quantised endpoints so shared vertices match
    // despite float noise.
    let key = |p: &[f32; 3]| {
        (
            (p[0] as f64 / 1e-4).round() as i64,
            (p[1] as f64 / 1e-4).round() as i64,
            (p[2] as f64 / 1e-4).round() as i64,
        )
    };
    type VertexKey = (i64, i64, i64);
    let mut edges: HashMap<(VertexKey, VertexKey), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (key(&t.v[e]), key(&t.v[(e + 1) % 3]));
            let k = if a <= b { (a, b) } else { (b, a) };
            edges.entry(k).or_default().push(i);
        }
    }

    // A RULING: an interior edge whose two facets both have normals perpendicular to it, and which
    // are not coplanar. That is what the side of a cylinder looks like after tessellation, and a
    // plane's interior edges fail the second test while a sphere's fail the first.
    /// One edge running along a cylindrical surface.
    struct Ruling {
        dir: [f64; 3],
        /// Edge midpoint. Where the surface is, in the plane perpendicular to the axis.
        mid: [f64; 3],
        /// Mean outward facet normal. Which side the material is on.
        nrm: [f64; 3],
        /// The edge's own endpoints. Their axial span is the only thing that carries length —
        /// midpoints of a plain tube all sit at the same height and give a span of exactly zero.
        ends: [[f64; 3]; 2],
        /// The two facets meeting here, so a fitted cylinder can claim them.
        tris: [usize; 2],
    }
    let mut rulings: Vec<Ruling> = Vec::new();
    for ((a, b), ts) in &edges {
        if ts.len() != 2 {
            continue;
        }
        let dir = unit([
            (b.0 - a.0) as f64 * 1e-4,
            (b.1 - a.1) as f64 * 1e-4,
            (b.2 - a.2) as f64 * 1e-4,
        ]);
        let (n0, n1) = (unit(normal_of(&tris[ts[0]])), unit(normal_of(&tris[ts[1]])));
        if dot(n0, n1) > 0.9999 {
            continue; // coplanar: a flat region, not a curved one
        }
        if dot(n0, dir).abs() > PERP_TOL || dot(n1, dir).abs() > PERP_TOL {
            continue; // normals must be perpendicular to the axis direction
        }
        let pa = [a.0 as f64 * 1e-4, a.1 as f64 * 1e-4, a.2 as f64 * 1e-4];
        let pb = [b.0 as f64 * 1e-4, b.1 as f64 * 1e-4, b.2 as f64 * 1e-4];
        let mid = [
            (pa[0] + pb[0]) * 0.5,
            (pa[1] + pb[1]) * 0.5,
            (pa[2] + pb[2]) * 0.5,
        ];
        // The mean of the two facet normals points out of the solid, away from the axis for a
        // shaft and toward it for a bore. This is the only place the winding order matters, and
        // STL's is universally counter-clockwise-outward.
        rulings.push(Ruling {
            dir: canonical(dir),
            mid,
            nrm: unit([n0[0] + n1[0], n0[1] + n1[1], n0[2] + n1[2]]),
            ends: [pa, pb],
            tris: [ts[0], ts[1]],
        });
    }

    // Group rulings by ADJACENCY, not position. Two rulings belong to the same cylindrical band
    // exactly when they share a triangle — which is a topological fact about the mesh rather than a
    // guess from coordinates. The grid-bucketing this replaces merged every feature within 40mm of
    // another into one cluster and fitted circles through unrelated points, producing bores whose
    // centres landed outside the part's own bounding box.
    let mut uf: Vec<usize> = (0..rulings.len()).collect();
    fn find(uf: &mut [usize], mut x: usize) -> usize {
        while uf[x] != x {
            uf[x] = uf[uf[x]];
            x = uf[x];
        }
        x
    }
    let mut by_tri: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, r) in rulings.iter().enumerate() {
        for t in r.tris {
            by_tri.entry(t).or_default().push(i);
        }
    }
    // Same direction as well as adjacent: a bore and a fillet meeting at a lip are adjacent without
    // being one surface, and merging them fits a circle through both.
    let join = |uf: &mut Vec<usize>, i: usize, j: usize| {
        // Compared directly, NOT through a quantised bucket. Bucketing a continuous direction
        // splits two rulings that differ by float noise whenever they straddle a cell boundary, and
        // since a cylinder's rulings are all nominally parallel, a single boundary running through
        // them shatters the band into fragments too small to fit. That silently discarded most
        // holes: one 5-hole part rejected 2,879 candidate bands for having too few rulings.
        if dot(rulings[i].dir, rulings[j].dir).abs() < DIR_COS {
            return;
        }
        let (a, b) = (find(uf, i), find(uf, j));
        if a != b {
            uf[a] = b;
        }
    };
    for sharing in by_tri.values() {
        for w in sharing.windows(2) {
            join(&mut uf, w[0], w[1]);
        }
    }
    // Rulings one triangle apart, which is the normal case and not the exception: in a standard
    // quad-split tessellation two neighbouring rulings of the SAME cylinder land in different
    // triangles of the same quad, joined only by the quad's diagonal. Sharing a triangle alone
    // therefore connects nothing, and every cylinder fell apart into single rulings.
    for ts in edges.values() {
        if ts.len() != 2 {
            continue;
        }
        let (Some(ra), Some(rb)) = (by_tri.get(&ts[0]), by_tri.get(&ts[1])) else {
            continue;
        };
        for &i in ra {
            for &j in rb {
                join(&mut uf, i, j);
            }
        }
    }
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..rulings.len() {
        let r = find(&mut uf, i);
        comps.entry(r).or_default().push(i);
    }

    let mut out = Vec::new();
    let mut rejected = Vec::new();
    let mut claimed = vec![false; tris.len()];
    for comp in comps.into_values() {
        if comp.len() < MIN_RULINGS {
            // Radius unknown and not guessable: with fewer than a handful of rulings there is no
            // centre to measure from. Reported as 0.0, which the caller must read as "unknown".
            rejected.push(Reject {
                radius: 0.0,
                rulings: comp.len(),
                reason: "too few rulings in the connected band",
                detail: comp.len() as f64,
            });
            continue;
        }
        let axis = rulings[comp[0]].dir;
        let (u, v) = basis(axis);
        let flat: Vec<(f64, f64)> = comp
            .iter()
            .map(|&i| (dot(rulings[i].mid, u), dot(rulings[i].mid, v)))
            .collect();
        // Split the component into RADIAL BANDS before fitting.
        //
        // A counterbore is one connected band of surface at two radii — the Ø6 head recess sitting
        // directly on the Ø4 insert bore, coaxial and triangle-adjacent, so adjacency alone cannot
        // separate them and neither can direction. Fitting one circle through both radii gives a
        // residual that fails, and BOTH holes vanish: on a 26-part comparison this alone accounted
        // for Ø4.0 missing from 22 parts and Ø6.0 from 13.
        for (group, mean_r) in radial_bands(&comp, &flat) {
            if group.len() < MIN_RULINGS {
                rejected.push(Reject {
                    // The band's mean radius about the component centroid. Not a fitted radius — there
                    // was no fit — but enough to say WHICH feature went missing, which is the only
                    // thing that makes a rejection actionable.
                    radius: mean_r,
                    rulings: group.len(),
                    reason: "too few rulings in the radial band",
                    detail: group.len() as f64,
                });
                continue;
            }
            let cluster: Vec<(f64, f64)> = group
                .iter()
                .map(|&i| (dot(rulings[i].mid, u), dot(rulings[i].mid, v)))
                .collect();
            let Some((cx, cy, r, residual)) = fit_circle(&cluster) else {
                continue;
            };
            if r <= 0.2 {
                rejected.push(Reject {
                    radius: r,
                    rulings: group.len(),
                    reason: "radius too small",
                    detail: r,
                });
                continue;
            }
            if residual / r > FIT_TOL {
                rejected.push(Reject {
                    radius: r,
                    rulings: group.len(),
                    reason: "not circular enough",
                    detail: residual / r,
                });
                continue;
            }
            // Arc coverage. A circle fit through points spanning a narrow arc is beautifully
            // conditioned and completely meaningless — it was fitting Ø61 bores to 8 points on a
            // fillet. Requiring most of the circumference to be populated is what makes the radius mean
            // anything, and it is why a real hole (rulings all the way round) survives and noise does not.
            let cov = arc_coverage(&cluster, cx, cy);
            if cov < MIN_COVERAGE {
                rejected.push(Reject {
                    radius: r,
                    rulings: group.len(),
                    reason: "arc coverage too low (a fillet, not a bore)",
                    detail: cov,
                });
                continue;
            }
            let point = [
                u[0] * cx + v[0] * cy,
                u[1] * cx + v[1] * cy,
                u[2] * cx + v[2] * cy,
            ];
            let facet_rad = facet_angle(&cluster, cx, cy);
            // Vote rather than trust one facet: a ruling on the lip where a bore meets a chamfer can
            // have a normal pointing almost anywhere.
            let outward = group
                .iter()
                .zip(cluster.iter())
                .filter(|(&i, c)| {
                    let n = rulings[i].nrm;
                    dot(
                        n,
                        [
                            u[0] * (c.0 - cx) + v[0] * (c.1 - cy),
                            u[1] * (c.0 - cx) + v[1] * (c.1 - cy),
                            u[2] * (c.0 - cx) + v[2] * (c.1 - cy),
                        ],
                    ) > 0.0
                })
                .count();
            let sense = if outward * 2 > group.len() {
                Sense::Shaft
            } else {
                Sense::Bore
            };
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for &i in &group {
                for e in rulings[i].ends {
                    let s = dot(e, axis);
                    lo = lo.min(s);
                    hi = hi.max(s);
                }
            }
            for &i in &group {
                for ti in rulings[i].tris {
                    claimed[ti] = true;
                }
            }
            out.push(Feature::Cylinder {
                axis,
                point,
                radius: r,
                residual,
                facet_rad,
                sense,
                length: hi - lo,
                tris: group.len(),
            });
        }
    }
    (out, claimed, rejected)
}

/// Fuse cylinders that are the same surface reached twice.
///
/// One bore can arrive as two connected components — a counterbore's wall interrupted by the step,
/// or a hole crossed by a channel — and each fits its own circle at nearly the same radius and
/// centre. Left separate they read as two concentric holes, and DFM then reports the wall between
/// them as NEGATIVE, which is how this was noticed.
fn merge_coaxial(features: &mut Vec<Feature>) {
    let mut out: Vec<Feature> = Vec::new();
    for f in features.drain(..) {
        let Feature::Cylinder {
            axis,
            point,
            radius,
            length,
            sense,
            tris,
            ..
        } = f
        else {
            out.push(f);
            continue;
        };
        let same = out.iter_mut().find(|g| match g {
            Feature::Cylinder {
                axis: a2,
                point: p2,
                radius: r2,
                sense: s2,
                ..
            } => {
                *s2 == sense
                    && dot(*a2, axis).abs() >= DIR_COS
                    && (r2 - radius).abs() <= 0.1
                    // Perpendicular offset between the two axes, not raw distance: the same bore
                    // found twice can have its `point` computed at different heights.
                    // Scaled by radius, not absolute. Two SEPARATE holes cannot have centres a
                    // quarter of a radius apart — they would overlap almost entirely — so anything
                    // closer than that is one surface found twice. A fixed 0.1mm missed a pair
                    // 0.39mm apart on a Ø6 recess and DFM then reported a -5.6mm wall between them.
                    && perp_dist(*p2, *a2, point) <= 0.25 * radius
            }
            _ => false,
        });
        match same {
            Some(Feature::Cylinder {
                length: l2,
                tris: t2,
                radius: r2,
                ..
            }) => {
                // The union spans both, and a bore split by a channel is deeper than either half.
                *l2 = l2.max(length);
                *r2 = (*r2 * *t2 as f64 + radius * tris as f64) / (*t2 + tris) as f64;
                *t2 += tris;
            }
            _ => out.push(f),
        }
    }
    *features = out;
}

/// Distance from `q` to the line through `p` with direction `d`.
fn perp_dist(p: [f64; 3], d: [f64; 3], q: [f64; 3]) -> f64 {
    let v = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    let s = dot(v, d);
    let w = [v[0] - s * d[0], v[1] - s * d[1], v[2] - s * d[2]];
    (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt()
}

/// Split one connected band into groups of equal radius about their common centre.
///
/// Coaxial features share a centre, so the centroid of the whole band is a good estimate of it even
/// when the band spans two radii — which is what makes this work without knowing the radii first.
fn radial_bands(comp: &[usize], flat: &[(f64, f64)]) -> Vec<(Vec<usize>, f64)> {
    let n = flat.len() as f64;
    let cx = flat.iter().map(|p| p.0).sum::<f64>() / n;
    let cy = flat.iter().map(|p| p.1).sum::<f64>() / n;
    let mut by_r: Vec<(f64, usize)> = flat
        .iter()
        .zip(comp)
        .map(|(p, &i)| (((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt(), i))
        .collect();
    by_r.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut out: Vec<(Vec<usize>, f64)> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut sum = 0.0f64;
    let mut last = f64::NAN;
    for (r, i) in by_r {
        // A step larger than the facet chord means a different surface, not the same circle seen
        // unevenly. Scaled by radius so it holds for a Ø2 bore and a Ø40 one alike, with an
        // absolute floor so tessellation noise on a large circle does not shatter it.
        let step = (last * 0.08).max(0.15);
        if !last.is_nan() && r - last > step {
            let n = cur.len() as f64;
            out.push((std::mem::take(&mut cur), sum / n.max(1.0)));
            sum = 0.0;
        }
        cur.push(i);
        sum += r;
        last = r;
    }
    if !cur.is_empty() {
        let n = cur.len() as f64;
        out.push((cur, sum / n));
    }
    out
}

/// Fraction of the circle the fitted points actually populate, in [0,1].
///
/// `1 - largest_gap/2π`. Evenly spaced points on a full circle give nearly 1; points bunched into a
/// narrow arc leave one enormous gap and give nearly 0. This is the single check that separates a
/// hole from a coincidence, because residual cannot: a short arc fits a large circle almost exactly.
fn arc_coverage(pts: &[(f64, f64)], cx: f64, cy: f64) -> f64 {
    let mut a: Vec<f64> = pts.iter().map(|p| (p.1 - cy).atan2(p.0 - cx)).collect();
    a.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    if a.len() < 2 {
        return 0.0;
    }
    let mut max_gap = a[0] + std::f64::consts::TAU - a[a.len() - 1];
    for w in a.windows(2) {
        max_gap = max_gap.max(w[1] - w[0]);
    }
    (1.0 - max_gap / std::f64::consts::TAU).clamp(0.0, 1.0)
}

/// Facet angle, from the median angular gap between rulings about the fitted centre.
///
/// The median rather than `TAU / n`: a cylinder is often partly occluded or merged with a
/// neighbouring surface, so the ruling count is not the facet count, and one missing ruling would
/// otherwise halve the estimate.
fn facet_angle(pts: &[(f64, f64)], cx: f64, cy: f64) -> f64 {
    let mut a: Vec<f64> = pts.iter().map(|p| (p.1 - cy).atan2(p.0 - cx)).collect();
    a.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let mut gaps: Vec<f64> = a
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|g| *g > 1e-9)
        .collect();
    if gaps.is_empty() {
        return 0.0;
    }
    gaps.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    gaps[gaps.len() / 2]
}

/// Algebraic (Kåsa) circle fit. Closed form, no iteration, no convergence tolerance to tune.
fn fit_circle(pts: &[(f64, f64)]) -> Option<(f64, f64, f64, f64)> {
    let n = pts.len() as f64;
    if pts.len() < 3 {
        return None;
    }
    let (mx, my) = (
        pts.iter().map(|p| p.0).sum::<f64>() / n,
        pts.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let (mut suu, mut svv, mut suv, mut suuu, mut svvv, mut suvv, mut svuu) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let (u, v) = (p.0 - mx, p.1 - my);
        suu += u * u;
        svv += v * v;
        suv += u * v;
        suuu += u * u * u;
        svvv += v * v * v;
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = 2.0 * (suu * svv - suv * suv);
    if det.abs() < 1e-12 {
        return None;
    }
    let uc = (svv * (suuu + suvv) - suv * (svvv + svuu)) / det;
    let vc = (suu * (svvv + svuu) - suv * (suuu + suvv)) / det;
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let (cx, cy) = (uc + mx, vc + my);
    let residual = (pts
        .iter()
        .map(|p| {
            let d = ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt() - r;
            d * d
        })
        .sum::<f64>()
        / n)
        .sqrt();
    Some((cx, cy, r, residual))
}

fn normal_of(t: &Tri) -> [f64; 3] {
    // Recomputed rather than trusting the stored normal: exporters write zeroes, wrong signs and
    // stale values, and the winding order is the thing actually load-bearing here.
    let a = [
        (t.v[1][0] - t.v[0][0]) as f64,
        (t.v[1][1] - t.v[0][1]) as f64,
        (t.v[1][2] - t.v[0][2]) as f64,
    ];
    let b = [
        (t.v[2][0] - t.v[0][0]) as f64,
        (t.v[2][1] - t.v[0][1]) as f64,
        (t.v[2][2] - t.v[0][2]) as f64,
    ];
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn area_of(t: &Tri) -> f64 {
    let n = normal_of(t);
    0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let m = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if m < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / m, v[1] / m, v[2] / m]
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A direction and its negation describe the same axis; pick one so they group together.
fn canonical(d: [f64; 3]) -> [f64; 3] {
    for k in 0..3 {
        if d[k] > 1e-9 {
            return d;
        }
        if d[k] < -1e-9 {
            return [-d[0], -d[1], -d[2]];
        }
    }
    d
}

/// Any orthonormal pair spanning the plane perpendicular to `axis`.
fn basis(axis: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let t = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit([
        t[1] * axis[2] - t[2] * axis[1],
        t[2] * axis[0] - t[0] * axis[2],
        t[0] * axis[1] - t[1] * axis[0],
    ]);
    let v = unit([
        axis[1] * u[2] - axis[2] * u[1],
        axis[2] * u[0] - axis[0] * u[2],
        axis[0] * u[1] - axis[1] * u[0],
    ]);
    (u, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cylinder of `r` about Z from z=0 to z=h, tessellated into `seg` segments.
    fn tube(r: f64, h: f64, seg: usize) -> Vec<Tri> {
        let mut out = Vec::new();
        for i in 0..seg {
            let (a0, a1) = (
                std::f64::consts::TAU * i as f64 / seg as f64,
                std::f64::consts::TAU * (i + 1) as f64 / seg as f64,
            );
            let p = |a: f64, z: f64| [(r * a.cos()) as f32, (r * a.sin()) as f32, z as f32];
            for v in [
                [p(a0, 0.0), p(a1, 0.0), p(a1, h)],
                [p(a0, 0.0), p(a1, h), p(a0, h)],
            ] {
                out.push(Tri { v, n: [0.0; 3] });
            }
        }
        out
    }

    #[test]
    fn a_tessellated_cylinder_gives_back_its_radius() {
        // The whole premise: recover the number a STEP file would have declared.
        let r = super::recover(&tube(4.0, 20.0, 48));
        let cyl = r
            .cylinders()
            .next()
            .expect("a cylinder should be recovered");
        let Feature::Cylinder {
            radius,
            axis,
            residual,
            ..
        } = cyl
        else {
            unreachable!()
        };
        assert!((radius - 4.0).abs() < 0.05, "recovered r={radius}");
        assert!(axis[2].abs() > 0.99, "axis should be Z, got {axis:?}");
        assert!(*residual < 0.05, "residual {residual}");
    }

    #[test]
    fn the_recovered_radius_does_not_depend_on_the_tessellation() {
        // The property that makes mesh matching viable at all, and it is not the one I expected.
        // Rulings ARE mesh vertices and exporters put vertices on the surface, so a 16-facet
        // cylinder and a 96-facet cylinder both return 4.000 — no bias to correct. Had this been
        // false, every recovered hole would need a correction the mesh cannot supply.
        for seg in [16usize, 24, 48, 96] {
            let rec = super::recover(&tube(4.0, 20.0, seg));
            let Feature::Cylinder {
                radius, facet_rad, ..
            } = rec.cylinders().next().expect("a cylinder")
            else {
                unreachable!()
            };
            assert!(
                (radius - 4.0).abs() < 0.02,
                "seg={seg}: recovered r={radius}, facet {:.1}deg",
                facet_rad.to_degrees()
            );
        }
    }

    /// The same surface wound the other way: normals face the axis, so the solid is outside it.
    fn bore(r: f64, h: f64, seg: usize) -> Vec<Tri> {
        tube(r, h, seg)
            .into_iter()
            .map(|t| Tri {
                v: [t.v[0], t.v[2], t.v[1]],
                n: t.n,
            })
            .collect()
    }

    #[test]
    fn a_bore_and_a_shaft_of_the_same_diameter_are_told_apart() {
        // The distinction the matcher cannot work without. Both are Ø8 cylinders and nothing about
        // the fitted circle separates them — only which way the material lies, which the winding
        // carries and which STEP would have declared outright.
        let sense_of = |tris: &[Tri]| match super::recover(tris).cylinders().next().unwrap() {
            Feature::Cylinder { sense, radius, .. } => {
                assert!((radius - 4.0).abs() < 0.02, "radius {radius}");
                *sense
            }
            _ => unreachable!(),
        };
        assert_eq!(sense_of(&tube(4.0, 20.0, 48)), Sense::Shaft);
        assert_eq!(sense_of(&bore(4.0, 20.0, 48)), Sense::Bore);
    }

    #[test]
    fn a_cylinder_reports_its_length_along_the_axis() {
        // Depth is what DFM's thread-engagement rule consumes; a wrong one silently passes a part.
        let Feature::Cylinder { length, .. } = super::recover(&bore(1.5, 12.0, 32))
            .cylinders()
            .next()
            .unwrap()
            .clone()
        else {
            unreachable!()
        };
        assert!((length - 12.0).abs() < 0.1, "length {length}");
    }

    #[test]
    fn the_recovered_facet_angle_matches_the_tessellation() {
        // It is the stated uncertainty, so it has to be real rather than decorative.
        let rec = super::recover(&tube(4.0, 20.0, 24));
        let Feature::Cylinder { facet_rad, .. } = rec.cylinders().next().unwrap() else {
            unreachable!()
        };
        let want = std::f64::consts::TAU / 24.0;
        assert!(
            (facet_rad - want).abs() < 0.02,
            "got {facet_rad}, want {want}"
        );
    }

    #[test]
    fn a_faceted_hole_passes_less_than_it_measures() {
        // The tessellation cost, put where a clearance check can act on it rather than in a docstring.
        let coarse = super::recover(&tube(1.5, 10.0, 12));
        let fine = super::recover(&tube(1.5, 10.0, 96));
        let pass = |r: &Recovered| r.cylinders().next().unwrap().passable_radius().unwrap();
        assert!(
            pass(&coarse) < 1.47,
            "12 facets should bind: {}",
            pass(&coarse)
        );
        assert!(pass(&fine) > 1.499, "96 facets should not: {}", pass(&fine));
    }

    #[test]
    fn a_box_yields_planes_and_no_cylinders() {
        // The failure that would matter most: inventing holes in a part that has none.
        let mut tris = Vec::new();
        let c = [
            [0.0f32, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        for k in 0..2 {
            let z = k as f32 * 5.0;
            let q: Vec<[f32; 3]> = c.iter().map(|p| [p[0], p[1], z]).collect();
            tris.push(Tri {
                v: [q[0], q[1], q[2]],
                n: [0.0; 3],
            });
            tris.push(Tri {
                v: [q[0], q[2], q[3]],
                n: [0.0; 3],
            });
        }
        let r = super::recover(&tris);
        assert_eq!(
            r.cylinders().count(),
            0,
            "a flat box must not produce cylinders"
        );
        assert!(r
            .features
            .iter()
            .any(|f| matches!(f, Feature::Plane { .. })));
    }

    #[test]
    fn two_coaxial_holes_fit_separately() {
        // Eight identical bolt holes on one axis must not fit one enormous circle through all of
        // them, which is what an unclustered fit does.
        let mut tris = tube(3.0, 10.0, 48);
        for t in tube(3.0, 10.0, 48) {
            let mut s = t;
            for v in s.v.iter_mut() {
                v[0] += 200.0;
            }
            tris.push(s);
        }
        let r = super::recover(&tris);
        assert_eq!(r.cylinders().count(), 2, "expected two separate fits");
    }

    #[test]
    fn a_binary_stl_round_trips() {
        let tris = tube(2.0, 5.0, 12);
        let mut b = vec![0u8; 80];
        b.extend((tris.len() as u32).to_le_bytes());
        for t in &tris {
            for c in t.n {
                b.extend(c.to_le_bytes());
            }
            for v in t.v {
                for c in v {
                    b.extend(c.to_le_bytes());
                }
            }
            b.extend([0u8, 0]);
        }
        assert_eq!(parse_stl(&b).unwrap().len(), tris.len());
    }

    #[test]
    fn a_binary_stl_beginning_with_solid_is_not_read_as_ascii() {
        // Plenty of binary STLs put the word `solid` in their 80-byte comment. Trusting the header
        // instead of the length has broken every naive reader ever written.
        let tris = tube(2.0, 5.0, 6);
        let mut b = b"solid exported-by-something".to_vec();
        b.resize(80, 0);
        b.extend((tris.len() as u32).to_le_bytes());
        for t in &tris {
            for c in t.n {
                b.extend(c.to_le_bytes());
            }
            for v in t.v {
                for c in v {
                    b.extend(c.to_le_bytes());
                }
            }
            b.extend([0u8, 0]);
        }
        assert_eq!(parse_stl(&b).unwrap().len(), tris.len());
    }

    #[test]
    fn an_ascii_stl_parses() {
        let s = "solid t\n facet normal 0 0 1\n  outer loop\n   vertex 0 0 0\n   vertex 1 0 0\n \
                 vertex 0 1 0\n  endloop\n endfacet\nendsolid t\n";
        let t = parse_stl(s.as_bytes()).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].v[1], [1.0, 0.0, 0.0]);
    }
}
