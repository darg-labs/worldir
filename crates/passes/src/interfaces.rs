//! L2 IFACE — coaxial relations and fastener stacks.
//!
//! The layer where the IR stops describing shapes and starts describing engineering. L0 says
//! "there is a Ø3.0 cylinder here"; L1 says "that is a hole 8 mm deep"; L2 says **"this M3×8
//! passes through this plate and this bracket and threads into that boss, clamping 5 mm"**.
//!
//! # World space
//!
//! L0 holes live in their part's local frame, and a part occurs many times at different
//! placements. Interfaces only exist between *instances*, so everything here is transformed into
//! assembly space first. Coaxiality is then the same Plücker test the holes pass uses — see
//! [`crate::holes`] — applied across instances rather than within one part.
//!
//! # Why identity drives stack assembly
//!
//! Distinguishing a bolt's shaft from a plate's hole geometrically is unreliable: both are
//! cylinders, and the holes pass legitimately reports a screw's own shank as a hole cluster.
//! Catalogue identity settles it exactly — a part identified as `iso4762:M3x8` **is** the bolt,
//! one identified as `iso4032:M5` is the nut. So this projector consumes L4 identities where they
//! exist, and reports what it could not resolve rather than guessing.

use eir::{BearingSeat, FastenerStack, Part};
use eir::{Coaxial, Determined, EntityId, Fit, Hole, Instance, Kind, Ref, StackEnd, ThreadHint};
use rustc_hash::FxHashMap;

/// Bucketing grids for world-space axes, mm and unitless.
///
/// Looser than the part-local grids in [`crate::holes`]: a world axis carries error accumulated
/// through every transform composed down the assembly tree, so a µm grid would split genuinely
/// coaxial holes that sit two levels apart.
const WORLD_DIR_GRID: f64 = 1e-5;
const WORLD_MOM_GRID: f64 = 1e-2;

/// How close two coaxial diameters must be to count as the same nominal size.
const SAME_SIZE_TOL: f64 = 0.05;

/// How close a housing bore must be to a bearing's outside diameter to count as its seat, mm.
///
/// Generous enough to admit both a press fit and a slip fit — the point is to find the seat and
/// then *report* the measured fit, not to prejudge which kind it is.
const SEAT_TOL: f64 = 0.5;

/// Axial slack when deciding whether a bore is at the bearing's location, mm.
const SEAT_AXIAL_SLACK: f64 = 2.0;

/// Slack either side of a bolt's axial reach when deciding stack membership, mm.
///
/// Absorbs head height and modelling variation without admitting a member a whole size step away.
const AXIAL_SLACK: f64 = 2.0;

#[derive(Debug, Default, Clone, Copy)]
pub struct IfaceStats {
    pub world_holes: usize,
    pub axis_groups: usize,
    pub coaxial: usize,
    pub stacks: usize,
    pub seats: usize,
    /// Axis groups containing a bolt but no terminator.
    pub unterminated: usize,
    /// Axis groups with two or more instances but no identified bolt.
    pub unresolved_groups: usize,
    /// Axis groups with no part the matcher called a BOLT. One of two very different failures that
    /// `unresolved_groups` used to hide, and they need opposite fixes: this one is identification,
    /// the other is geometry.
    pub no_bolt: usize,
    /// A bolt was found, but nothing on its axis was clamped, nutted or tapped.
    pub bolt_clamps_nothing: usize,
    /// Why nothing was clamped, counted so the fix is aimed at the real cause.
    pub excl_out_of_window: usize,
    pub excl_blind_untapped: usize,
    pub excl_other_fastener: usize,
    /// The bolt was alone on its axis: no other hole in the group at all.
    pub excl_alone: usize,
}

/// A hole placed in assembly space.
#[derive(Debug, Clone)]
struct WorldHole {
    instance: Ref,
    part: Ref,
    diameter: f64,
    /// Position and unit direction in world space.
    axis: [f64; 6],
    /// Axial span `[lo, hi]` as a projection onto the axis direction.
    span: (f64, f64),
    through: Determined<bool>,
    thread: ThreadHint,
}

/// Apply a row-major 3×4 affine to a point.
pub fn xform_point(m: &[f64; 12], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11],
    ]
}

/// Apply only the rotation block — directions do not translate.
pub fn xform_dir(m: &[f64; 12], d: [f64; 3]) -> [f64; 3] {
    let v = [
        m[0] * d[0] + m[1] * d[1] + m[2] * d[2],
        m[4] * d[0] + m[5] * d[1] + m[6] * d[2],
        m[8] * d[0] + m[9] * d[1] + m[10] * d[2],
    ];
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n > 1e-12 {
        [v[0] / n, v[1] / n, v[2] / n]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Canonical key for a line in world space: quantised direction and Plücker moment.
#[derive(PartialEq, Eq, Hash, Clone, Copy, PartialOrd, Ord)]
struct WorldAxis {
    d: [i64; 3],
    m: [i64; 3],
}

/// Canonical key for a world line, **and the canonical direction that key implies**.
///
/// Returning the direction matters. The key canonicalises axis sign so a hole pointing −Z groups
/// with its +Z twin — but if each hole's axial coordinate is then projected onto *its own*
/// direction, the two get opposite-signed coordinates and any comparison between them is
/// meaningless. Every span in a group must be measured along one shared direction.
fn world_axis(pos: [f64; 3], dir: [f64; 3]) -> Option<(WorldAxis, [f64; 3])> {
    let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if !n.is_finite() || n <= 1e-12 {
        return None;
    }
    let mut d = [dir[0] / n, dir[1] / n, dir[2] / n];
    let mut m = [
        pos[1] * d[2] - pos[2] * d[1],
        pos[2] * d[0] - pos[0] * d[2],
        pos[0] * d[1] - pos[1] * d[0],
    ];
    let lead = d.iter().copied().find(|c| c.abs() > 1e-12).unwrap_or(0.0);
    if lead < 0.0 {
        d = [-d[0], -d[1], -d[2]];
        m = [-m[0], -m[1], -m[2]];
    }
    let q = |v: f64, g: f64| eir::quantise_with(v, g);
    Some((
        WorldAxis {
            d: [
                q(d[0], WORLD_DIR_GRID),
                q(d[1], WORLD_DIR_GRID),
                q(d[2], WORLD_DIR_GRID),
            ],
            m: [
                q(m[0], WORLD_MOM_GRID),
                q(m[1], WORLD_MOM_GRID),
                q(m[2], WORLD_MOM_GRID),
            ],
        },
        d,
    ))
}

/// What the projector knows about a part's catalogue identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartRole {
    Bolt,
    Nut,
    Washer,
    /// A rolling bearing. Neither clamps nor is clamped: a shaft passes through it and its outer
    /// race is pressed into a housing, which is what makes it a seat rather than a stack member.
    Bearing,
    /// Not a fastener, or not identified — a structural member.
    Member,
}

/// The compiled L2 layer.
#[derive(Debug, Default)]
pub struct L2 {
    pub coaxial: Vec<Coaxial>,
    pub stacks: Vec<FastenerStack>,
    pub seats: Vec<BearingSeat>,
    pub diagnostics: Vec<String>,
}

/// Inputs the projector needs beyond L0/L1.
pub struct IfaceInput<'a> {
    pub instances: &'a [Instance],
    pub parts: &'a FxHashMap<EntityId, Part>,
    /// Holes per part, in the part's local frame.
    pub holes: &'a FxHashMap<EntityId, Vec<Hole>>,
    /// Catalogue role per part, from L4 identity.
    pub roles: &'a FxHashMap<EntityId, PartRole>,
    /// Catalogue id per part, for reporting.
    pub ids: &'a FxHashMap<EntityId, String>,
    /// Bolt shank length per part, mm — catalogue length excluding the head.
    pub bolt_lengths: &'a FxHashMap<EntityId, f64>,
    /// Catalogue THREAD diameter per bolt part.
    ///
    /// A screw contributes several coaxial cylinders — the shank at Ø3.0 and the head at Ø5.5 —
    /// and picking whichever the axis group happened to list first made `bolt.diameter` the HEAD
    /// on a third of all groups. Every thread comparison downstream then failed against a number
    /// that was never a thread. The catalogue knows the real one; this carries it.
    pub bolt_threads: &'a FxHashMap<EntityId, f64>,
    /// `(bore, outside diameter, width)` per identified bearing part, mm.
    pub bearing_dims: &'a FxHashMap<EntityId, (f64, f64, f64)>,
}

/// Project L0 + L1 + L4 identities into L2 interfaces.
pub fn project(input: &IfaceInput<'_>, stats: &mut IfaceStats) -> L2 {
    let mut out = L2::default();

    // ---- place every hole in assembly space -------------------------------------------------
    let mut by_axis: FxHashMap<WorldAxis, Vec<WorldHole>> = FxHashMap::default();
    for inst in input.instances {
        let Some(holes) = input.holes.get(&inst.part.id) else {
            continue;
        };
        for h in holes {
            let pos = xform_point(&inst.transform, [h.axis[0], h.axis[1], h.axis[2]]);
            let dir = xform_dir(&inst.transform, [h.axis[3], h.axis[4], h.axis[5]]);
            let Some((key, canon)) = world_axis(pos, dir) else {
                continue;
            };

            // Axial span measured along the CANONICAL direction, so every hole in a group shares
            // one coordinate system. Depth is a length and survives a rigid transform unchanged;
            // the sign of the extent follows whether the hole's own direction agrees with the
            // canonical one.
            let s0 = pos[0] * canon[0] + pos[1] * canon[1] + pos[2] * canon[2];
            let agrees = dir[0] * canon[0] + dir[1] * canon[1] + dir[2] * canon[2] >= 0.0;
            let s1 = if agrees { s0 + h.depth } else { s0 - h.depth };
            let span = (s0.min(s1), s0.max(s1));

            by_axis.entry(key).or_default().push(WorldHole {
                instance: Ref::new(Kind::Instance, inst.id),
                part: inst.part,
                diameter: h.diameter,
                axis: [pos[0], pos[1], pos[2], dir[0], dir[1], dir[2]],
                span,
                through: h.through,
                thread: h.thread,
            });
            stats.world_holes += 1;
        }
    }
    stats.axis_groups = by_axis.len();

    // Deterministic order: sort groups by key, never by hash iteration order.
    let mut groups: Vec<(WorldAxis, Vec<WorldHole>)> = by_axis.into_iter().collect();
    groups.sort_by_key(|(k, _)| *k);

    let mut coax_ord: u128 = 0;
    let mut stack_ord: u128 = 0;
    let mut seat_ord: u128 = 0;

    for (_, mut group) in groups {
        // Distinct instances only — a single part contributing several coaxial faces is one hole,
        // already merged at L1.
        group.sort_by(|a, b| {
            a.span
                .0
                .partial_cmp(&b.span.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.instance.id.cmp(&b.instance.id))
        });
        let n_instances = {
            let mut v: Vec<EntityId> = group.iter().map(|h| h.instance.id).collect();
            v.sort_unstable();
            v.dedup();
            v.len()
        };
        if n_instances < 2 {
            continue;
        }

        // ---- coaxial pairs -------------------------------------------------------------------
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                let (a, b) = (&group[i], &group[j]);
                if a.instance == b.instance {
                    continue;
                }
                out.coaxial.push(Coaxial {
                    id: EntityId::new(0, Kind::Coaxial, coax_ord),
                    a: a.instance,
                    b: b.instance,
                    axis: a.axis,
                    d_a: a.diameter,
                    d_b: b.diameter,
                    // Larger bore over smaller: the smaller is what passes through.
                    fit: Fit::classify(a.diameter.max(b.diameter), a.diameter.min(b.diameter)),
                });
                coax_ord += 1;
                stats.coaxial += 1;
            }
        }

        // ---- bearing seats -------------------------------------------------------------------
        // A bearing's outer race is received by a bore of nominally the same diameter. On this
        // axis, that bore shows up as another instance's hole matching the catalogue outside
        // diameter. The measured difference IS the fit — and it is where the interference fits
        // this machine obviously has were going missing, because nothing was looking for them.
        // One seat per (bearing, housing) pair. A bearing contributes several cylinders to its
        // axis group (outer race and bore at least), and iterating over each of them recorded the
        // same seat once per cylinder.
        let mut seen_seats: Vec<(Ref, Ref)> = Vec::new();
        for b in group
            .iter()
            .filter(|h| input.roles.get(&h.part.id) == Some(&PartRole::Bearing))
        {
            let Some(&(_, d_outer, _)) = input.bearing_dims.get(&b.part.id) else {
                continue;
            };
            for h in &group {
                if h.instance == b.instance {
                    continue;
                }
                if (h.diameter - d_outer).abs() > SEAT_TOL {
                    continue;
                }
                // The housing must be WHERE THE BEARING IS, not merely somewhere on its axis.
                // Same class of constraint as the fastener window: a shared axis is an infinite
                // line, and without this every same-diameter bore along it counts as a seat.
                if h.span.1 < b.span.0 - SEAT_AXIAL_SLACK || h.span.0 > b.span.1 + SEAT_AXIAL_SLACK
                {
                    continue;
                }
                if seen_seats.contains(&(b.instance, h.instance)) {
                    continue;
                }
                seen_seats.push((b.instance, h.instance));
                out.seats.push(BearingSeat {
                    id: EntityId::new(0, Kind::BearingSeat, seat_ord),
                    bearing: b.instance,
                    bearing_id: input.ids.get(&b.part.id).cloned().unwrap_or_default(),
                    housing: h.instance,
                    d_outer,
                    d_housing: h.diameter,
                    fit_outer: Fit::classify(h.diameter, d_outer),
                    axis: b.axis,
                });
                seat_ord += 1;
                stats.seats += 1;
            }
        }

        // ---- fastener stack ------------------------------------------------------------------
        let role = |p: Ref| input.roles.get(&p.id).copied().unwrap_or(PartRole::Member);
        // The bolt's SHANK, not its head. Prefer the diameter the catalogue calls the thread;
        // failing that take the smallest cylinder the bolt contributes, since a head is always
        // wider than the thread it sits on.
        let bolt_hole = |want: Option<f64>| -> Option<&WorldHole> {
            let mut best: Option<&WorldHole> = None;
            for h in group.iter().filter(|h| role(h.part) == PartRole::Bolt) {
                let better = match (want, best) {
                    (Some(w), Some(b)) => (h.diameter - w).abs() < (b.diameter - w).abs(),
                    (None, Some(b)) => h.diameter < b.diameter,
                    (_, None) => true,
                };
                if better {
                    best = Some(h);
                }
            }
            best
        };
        let want_thread = group
            .iter()
            .filter(|h| role(h.part) == PartRole::Bolt)
            .find_map(|h| input.bolt_threads.get(&h.part.id).copied());
        let Some(bolt) = bolt_hole(want_thread) else {
            stats.unresolved_groups += 1;
            stats.no_bolt += 1;
            continue;
        };

        // AXIAL WINDOW. A shared axis is an infinite *line*: a 500 mm extrusion has holes at both
        // ends, and every bolt anywhere on that line lands in the same group. Membership of a
        // stack additionally requires lying within the bolt's own reach — which is exactly the
        // physical constraint, and without it grip lengths came out in the tens of metres.
        // Where a catalogue length exists it is EXACT and wins outright. Taking
        // `max(catalogue, measured)` let one bad vertex on the bolt inflate its own reach to
        // 370 mm and drag unrelated members into the stack. Fall back to the measured span only
        // when the bolt is unidentified.
        let reach = match input.bolt_lengths.get(&bolt.part.id) {
            Some(l) => *l,
            None => (bolt.span.1 - bolt.span.0).max(0.0),
        };
        // The bolt starts at its head and extends `reach` along the axis. Anchoring the far end on
        // `span.max + reach` double-counts the bolt's own extent and doubles the window.
        let start = bolt.span.0.min(bolt.span.1);
        let (w_lo, w_hi) = (start - AXIAL_SLACK, start + reach + AXIAL_SLACK);
        let in_window = |h: &WorldHole| h.span.0 <= w_hi && h.span.1 >= w_lo;

        // Everything else within reach on the axis, classified by identity.
        let mut washers = Vec::new();
        let mut clamped = Vec::new();
        let mut nut: Option<Ref> = None;
        let mut tapped: Option<(Ref, f64)> = None;
        // The holes actually admitted to the stack. Grip is measured from these, not by rescanning
        // the group by instance: one instance can contribute several coaxial holes (a counterbore
        // is two), and the ones outside the axial window must not stretch the span. Rescanning by
        // instance produced a 499,991 mm grip on a 500 mm machine.
        let mut member_holes: Vec<&WorldHole> = Vec::new();

        // How many distinct diameters each instance contributes on this axis.
        //
        // Two is a COUNTERBORE — a Ø6 head recess over a Ø3.5 hole — and the pair together passes
        // right through the part even though neither cluster spans it alone, which is why
        // `Hole::through` reads false for both. One is a plain hole, and a blind one really is
        // blind. This is the cheapest fact that separates the two, and it is local to the group.
        let mut diameters: FxHashMap<Ref, Vec<f64>> = FxHashMap::default();
        for h in &group {
            let e = diameters.entry(h.instance).or_default();
            if !e.iter().any(|d| (d - h.diameter).abs() < 0.05) {
                e.push(h.diameter);
            }
        }
        let stepped = |r: &Ref| diameters.get(r).map(|v| v.len() > 1).unwrap_or(false);

        let mut others = 0usize;
        let (mut out_win, mut blind, mut other_fast) = (0usize, 0usize, 0usize);
        for h in &group {
            if h.instance == bolt.instance {
                continue;
            }
            others += 1;
            if !in_window(h) {
                out_win += 1;
                continue;
            }
            match role(h.part) {
                PartRole::Nut => nut = nut.or(Some(h.instance)),
                PartRole::Washer => {
                    washers.push(h.instance);
                    member_holes.push(h);
                }
                // A second bolt on one axis is not part of this stack; a bearing is a seat, not
                // something a bolt clamps.
                PartRole::Bolt | PartRole::Bearing => other_fast += 1,
                PartRole::Member => {
                    // A member whose hole is tapped for this bolt terminates the stack; one with a
                    // clearance hole it passes *through* is clamped by it. A blind, untapped hole
                    // is neither — the bolt cannot pass through it and does not thread into it.
                    match h.thread {
                        ThreadHint::NominalFit { nominal_mm }
                            if (nominal_mm - bolt.diameter).abs() <= SAME_SIZE_TOL + 0.15 =>
                        {
                            tapped = tapped.or(Some((h.instance, nominal_mm)));
                        }
                        // A HEAT-SET INSERT terminates the stack just as a tapped hole does.
                        //
                        // This was the single largest hole in L2: 661 of the members excluded on a
                        // Trident were blind and untapped, which is exactly what an insert bore
                        // looks like. It is blind by construction, and its diameter is nowhere in a
                        // tap-drill table — a Ø4.6 bore takes an M3 insert and no thread. The rule
                        // it replaces was written for machined parts, where blind-and-untapped
                        // really is nothing; in a printed machine it is the commonest joint there
                        // is, and treating it as nothing left every one of those bolts clamping air.
                        //
                        // The diameters come from `hardware::HEATSET`, measured off the corpus.
                        _ if crate::hardware::calls(
                            h.diameter,
                            crate::hardware::Process::Printed,
                        )
                        .iter()
                        .any(|c| {
                            c.fit == crate::hardware::Fit::HeatSet
                                && (c.nominal_mm - bolt.diameter).abs() <= SAME_SIZE_TOL + 0.15
                        }) =>
                        {
                            tapped = tapped.or(Some((h.instance, bolt.diameter)));
                        }
                        // A COUNTERBORED clearance hole is clamped, whatever `through` says.
                        //
                        // `through` compares one cluster's span to the part's whole extent, so the
                        // Ø3.5 section under a Ø6.0 head recess never spans it and reads as blind
                        // while the screw plainly passes. `stepped` is what distinguishes that from
                        // a hole that really is closed at the far end — which the bolt cannot pass
                        // and must not be recorded as clamping.
                        _ if stepped(&h.instance)
                            && crate::hardware::calls(
                                h.diameter,
                                crate::hardware::Process::Printed,
                            )
                            .iter()
                            .any(|c| {
                                c.fit == crate::hardware::Fit::Clearance
                                    && (c.nominal_mm - bolt.diameter).abs() <= SAME_SIZE_TOL + 0.15
                            }) =>
                        {
                            clamped.push(h.instance);
                            member_holes.push(h);
                        }
                        _ if h.through == Determined::Known(false) => blind += 1,
                        _ => {
                            clamped.push(h.instance);
                            member_holes.push(h);
                        }
                    }
                }
            }
        }

        if clamped.is_empty() && nut.is_none() && tapped.is_none() {
            stats.unresolved_groups += 1;
            stats.bolt_clamps_nothing += 1;
            if others == 0 {
                stats.excl_alone += 1;
            }
            stats.excl_out_of_window += out_win;
            stats.excl_blind_untapped += blind;
            stats.excl_other_fastener += other_fast;
            continue;
        }

        let end = match (nut, tapped) {
            (Some(n), _) => StackEnd::Nut(n),
            (None, Some((p, nominal_mm))) => StackEnd::TappedHole {
                part: p,
                nominal_mm,
            },
            (None, None) => {
                stats.unterminated += 1;
                StackEnd::Unterminated
            }
        };

        // Grip is the axial span of exactly what the bolt clamps, **clipped to the window**.
        //
        // Membership is decided by overlap, so a member may extend well past the bolt — a 370 mm
        // extrusion crossed by an M5x16 is still only clamped over 16 mm of its length. Taking the
        // member's full span instead of its overlap reported that extrusion's whole length as grip.
        let grip = match (
            member_holes
                .iter()
                .map(|h| h.span.0.max(w_lo))
                .reduce(f64::min),
            member_holes
                .iter()
                .map(|h| h.span.1.min(w_hi))
                .reduce(f64::max),
        ) {
            (Some(lo), Some(hi)) if hi > lo => hi - lo,
            _ => 0.0,
        };
        debug_assert!(
            grip <= reach + 2.0 * AXIAL_SLACK + 1e-6,
            "grip {grip} exceeds the axial window, so a hole outside it leaked in"
        );

        // Thread engagement: bolt shank beyond what it clamps. Negative means the bolt is too
        // short for the stack, which is a real defect and reported rather than clamped to zero.
        let engagement = match input.bolt_lengths.get(&bolt.part.id) {
            Some(len) if grip > 0.0 => Determined::Known(len - grip),
            _ => Determined::NotComputed,
        };

        out.stacks.push(FastenerStack {
            id: EntityId::new(0, Kind::FastenerStack, stack_ord),
            bolt: bolt.instance,
            bolt_id: input.ids.get(&bolt.part.id).cloned(),
            washers,
            clamped,
            end,
            axis: bolt.axis,
            grip_length: grip,
            engagement,
        });
        stack_ord += 1;
        stats.stacks += 1;
    }

    out.coaxial.sort_by_key(|c| c.id);
    out.stacks.sort_by_key(|s| s.id);
    out.seats.sort_by_key(|s| s.id);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{FrameKind, ShapeHash};

    const IDENT: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    fn shifted(z: f64) -> [f64; 12] {
        let mut m = IDENT;
        m[11] = z;
        m
    }

    fn part(id: u128) -> Part {
        Part {
            id: EntityId::new(0, Kind::Part, id),
            shape_hash: ShapeHash([id as u8; 16]),
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [0.0; 3],
            bbox: [0.0, 0.0, 0.0, 20.0, 20.0, 3.0],
            n_solids: 0,
            n_shells: 0,
            n_faces: 6,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: [0; 8],
            labels: vec![],
        }
    }

    fn hole(part_id: u128, z: f64, depth: f64, d: f64, through: bool, thread: ThreadHint) -> Hole {
        Hole {
            id: EntityId::new(0, Kind::Hole, part_id),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, part_id)),
            axis: [0.0, 0.0, z, 0.0, 0.0, 1.0],
            diameter: d,
            depth,
            through: Determined::Known(through),
            entry: None,
            thread,
            faces: vec![],
            confidence: 0.9,
        }
    }

    fn instance(id: u128, part_id: u128, xf: [f64; 12]) -> Instance {
        Instance {
            id: EntityId::new(0, Kind::Instance, id),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, part_id)),
            parent: None,
            transform: xf,
            name: None,
            assembly_label: None,
            depth: 1,
        }
    }

    /// Bolt (part 1) through two plates (parts 2, 3) into a tapped boss (part 4).
    struct Fx {
        instances: Vec<Instance>,
        parts: FxHashMap<EntityId, Part>,
        holes: FxHashMap<EntityId, Vec<Hole>>,
        roles: FxHashMap<EntityId, PartRole>,
        ids: FxHashMap<EntityId, String>,
        lengths: FxHashMap<EntityId, f64>,
        threads: FxHashMap<EntityId, f64>,
        bearing_dims: FxHashMap<EntityId, (f64, f64, f64)>,
    }

    impl Fx {
        fn new() -> Self {
            let pid = |n: u128| EntityId::new(0, Kind::Part, n);
            let mut parts = FxHashMap::default();
            let mut holes = FxHashMap::default();
            for n in 1..=4u128 {
                parts.insert(pid(n), part(n));
            }
            // Bolt shank: the holes pass legitimately reports a screw's own shank as a cylinder.
            holes.insert(pid(1), vec![hole(1, 0.0, 8.0, 3.0, true, ThreadHint::None)]);
            // Two clamped plates, 3mm each, clearance holes.
            holes.insert(pid(2), vec![hole(2, 0.0, 3.0, 3.4, true, ThreadHint::None)]);
            holes.insert(pid(3), vec![hole(3, 0.0, 3.0, 3.4, true, ThreadHint::None)]);
            // Tapped boss.
            holes.insert(
                pid(4),
                vec![hole(
                    4,
                    0.0,
                    6.0,
                    2.5,
                    false,
                    ThreadHint::NominalFit { nominal_mm: 3.0 },
                )],
            );

            let mut roles = FxHashMap::default();
            roles.insert(pid(1), PartRole::Bolt);
            let mut ids = FxHashMap::default();
            ids.insert(pid(1), "iso4762:M3x8".to_string());
            let mut lengths = FxHashMap::default();
            lengths.insert(pid(1), 8.0);

            Fx {
                instances: vec![
                    instance(1, 1, IDENT),
                    instance(2, 2, shifted(0.0)),
                    instance(3, 3, shifted(3.0)),
                    instance(4, 4, shifted(6.0)),
                ],
                parts,
                holes,
                roles,
                ids,
                lengths,
                threads: FxHashMap::default(),
                bearing_dims: FxHashMap::default(),
            }
        }

        /// Give a bolt part its catalogue THREAD diameter, so the stack builder picks the shank
        /// rather than whichever cylinder the axis group happened to list first.
        #[allow(dead_code)]
        fn thread(mut self, part: u128, d: f64) -> Self {
            self.threads.insert(EntityId::new(0, Kind::Part, part), d);
            self
        }

        fn run(&self) -> (L2, IfaceStats) {
            let mut stats = IfaceStats::default();
            let l2 = project(
                &IfaceInput {
                    instances: &self.instances,
                    parts: &self.parts,
                    holes: &self.holes,
                    roles: &self.roles,
                    ids: &self.ids,
                    bolt_lengths: &self.lengths,
                    bolt_threads: &self.threads,
                    bearing_dims: &self.bearing_dims,
                },
                &mut stats,
            );
            (l2, stats)
        }
    }

    #[test]
    fn recovers_a_fastener_stack_through_two_plates_into_a_tapped_boss() {
        let (l2, stats) = Fx::new().run();
        assert_eq!(stats.stacks, 1, "one bolt on one axis is one stack");
        let s = &l2.stacks[0];
        assert_eq!(s.bolt_id.as_deref(), Some("iso4762:M3x8"));
        assert_eq!(s.clamped.len(), 2, "two plates clamped");
        assert!(matches!(s.end, StackEnd::TappedHole { nominal_mm, .. } if nominal_mm == 3.0));
    }

    #[test]
    fn grip_length_is_the_span_of_what_is_clamped() {
        // Two 3mm plates stacked: 6mm of grip.
        let (l2, _) = Fx::new().run();
        assert!(
            (l2.stacks[0].grip_length - 6.0).abs() < 1e-9,
            "got {}",
            l2.stacks[0].grip_length
        );
    }

    #[test]
    fn engagement_is_bolt_length_minus_grip() {
        // An M3x8 clamping 6mm leaves 2mm engaging the tapped hole.
        let (l2, _) = Fx::new().run();
        assert_eq!(l2.stacks[0].engagement, Determined::Known(2.0));
    }

    #[test]
    fn a_bolt_too_short_for_its_stack_reports_negative_engagement() {
        // A real defect, surfaced rather than clamped to zero — this is what DFA review wants.
        let mut fx = Fx::new();
        fx.lengths.insert(EntityId::new(0, Kind::Part, 1), 4.0);
        let (l2, _) = fx.run();
        match l2.stacks[0].engagement {
            Determined::Known(e) => assert!(e < 0.0, "expected negative engagement, got {e}"),
            other => panic!("expected a computed engagement, got {other:?}"),
        }
    }

    #[test]
    fn a_nut_terminates_the_stack_in_preference_to_a_tapped_hole() {
        let mut fx = Fx::new();
        fx.roles
            .insert(EntityId::new(0, Kind::Part, 4), PartRole::Nut);
        let (l2, _) = fx.run();
        assert!(matches!(l2.stacks[0].end, StackEnd::Nut(_)));
    }

    #[test]
    fn a_washer_is_not_counted_as_a_clamped_member() {
        let mut fx = Fx::new();
        fx.roles
            .insert(EntityId::new(0, Kind::Part, 3), PartRole::Washer);
        let (l2, _) = fx.run();
        let s = &l2.stacks[0];
        assert_eq!(s.washers.len(), 1);
        assert_eq!(
            s.clamped.len(),
            1,
            "the washer must not be a clamped member"
        );
    }

    #[test]
    fn an_unterminated_stack_is_reported_not_hidden() {
        let mut fx = Fx::new();
        // Remove the tapped boss entirely.
        fx.instances
            .retain(|i| i.part.id != EntityId::new(0, Kind::Part, 4));
        let (l2, stats) = fx.run();
        assert_eq!(l2.stacks[0].end, StackEnd::Unterminated);
        assert_eq!(stats.unterminated, 1);
    }

    #[test]
    fn parallel_but_offset_axes_do_not_form_one_stack() {
        // Two bolts 20mm apart must not merge. Same failure mode the L1 holes pass guards against,
        // now across instances.
        let mut fx = Fx::new();
        let mut off = IDENT;
        off[3] = 20.0;
        fx.instances.push(instance(5, 2, off));
        let (l2, _) = fx.run();
        assert_eq!(
            l2.stacks.len(),
            1,
            "the offset plate is on a different axis"
        );
        assert_eq!(l2.stacks[0].clamped.len(), 2);
    }

    #[test]
    fn a_group_with_no_identified_bolt_is_counted_not_guessed() {
        // Without an identity there is no reliable way to tell a shank from a bore, so the group is
        // reported unresolved rather than assembled from a guess.
        let mut fx = Fx::new();
        fx.roles.clear();
        let (l2, stats) = fx.run();
        assert!(l2.stacks.is_empty());
        assert_eq!(stats.unresolved_groups, 1);
    }

    #[test]
    fn coaxial_pairs_carry_a_measured_fit() {
        let (l2, _) = Fx::new().run();
        // Ø3.0 shank in a Ø3.4 clearance hole: 0.4mm diametral clearance.
        let c = l2
            .coaxial
            .iter()
            .find(|c| (c.d_a - 3.0).abs() < 1e-9 && (c.d_b - 3.4).abs() < 1e-9);
        let c = c.or_else(|| {
            l2.coaxial
                .iter()
                .find(|c| (c.d_a - 3.4).abs() < 1e-9 && (c.d_b - 3.0).abs() < 1e-9)
        });
        let c = c.expect("a shank/clearance pair");
        assert!(matches!(c.fit, Fit::Clearance { amount } if (amount - 0.4).abs() < 1e-9));
    }

    #[test]
    fn fit_classification_covers_the_three_regimes() {
        assert!(
            matches!(Fit::classify(3.0, 3.05), Fit::Interference { .. }),
            "shaft larger than bore"
        );
        assert!(matches!(Fit::classify(3.0, 2.99), Fit::Transition { .. }));
        assert!(matches!(Fit::classify(3.4, 3.0), Fit::Clearance { .. }));
    }

    #[test]
    fn transforms_place_geometry_in_assembly_space() {
        let m = shifted(5.0);
        assert_eq!(xform_point(&m, [0.0, 0.0, 1.0]), [0.0, 0.0, 6.0]);
        // A direction must not pick up the translation.
        assert_eq!(xform_dir(&m, [0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn grip_cannot_exceed_the_bolt_axial_window() {
        // Regression for a 499,991 mm grip on a 500 mm machine. One instance can contribute
        // several coaxial holes — a counterbore is two — and rescanning the group by instance let
        // the one outside the axial window stretch the span.
        let mut fx = Fx::new();
        let pid2 = EntityId::new(0, Kind::Part, 2);
        // Give the clamped plate a second, far-away coaxial hole.
        fx.holes
            .get_mut(&pid2)
            .unwrap()
            .push(hole(2, 500_000.0, 3.0, 3.4, true, ThreadHint::None));
        let (l2, _) = fx.run();
        assert_eq!(l2.stacks.len(), 1);
        let g = l2.stacks[0].grip_length;
        assert!(g < 20.0, "grip {g} must stay inside the bolt's reach");
    }

    #[test]
    fn a_long_member_contributes_only_its_overlap_to_grip() {
        // A 370mm extrusion crossed by a short bolt is clamped over the bolt's reach, not over the
        // extrusion's length. Membership is decided by overlap, so the contribution must be clipped.
        let mut fx = Fx::new();
        let pid2 = EntityId::new(0, Kind::Part, 2);
        fx.holes
            .insert(pid2, vec![hole(2, 0.0, 370.0, 3.4, true, ThreadHint::None)]);
        let (l2, _) = fx.run();
        let g = l2.stacks[0].grip_length;
        assert!(
            g <= 8.0 + 2.0 * AXIAL_SLACK,
            "grip {g} must be clipped to the bolt's reach"
        );
    }

    #[test]
    fn a_bad_vertex_on_the_bolt_cannot_inflate_its_reach() {
        // Regression: `max(catalogue_length, measured_span)` let one garbage vertex on the bolt
        // stretch its reach to 370mm and pull unrelated members into the stack. A catalogue length
        // is exact and must win.
        let mut fx = Fx::new();
        let pid1 = EntityId::new(0, Kind::Part, 1);
        fx.holes
            .insert(pid1, vec![hole(1, 0.0, 370.0, 3.0, true, ThreadHint::None)]);
        let (l2, _) = fx.run();
        assert_eq!(l2.stacks.len(), 1);
        assert!(
            l2.stacks[0].grip_length <= 8.0 + 2.0 * AXIAL_SLACK,
            "got {}",
            l2.stacks[0].grip_length
        );
    }

    #[test]
    fn a_blind_untapped_hole_is_not_clamped() {
        // The bolt can neither pass through it nor thread into it.
        let mut fx = Fx::new();
        let pid3 = EntityId::new(0, Kind::Part, 3);
        fx.holes
            .insert(pid3, vec![hole(3, 0.0, 3.0, 3.4, false, ThreadHint::None)]);
        let (l2, _) = fx.run();
        assert_eq!(
            l2.stacks[0].clamped.len(),
            1,
            "only the through-holed plate is clamped"
        );
    }

    #[test]
    fn a_bearing_pressed_into_a_housing_is_a_seat_with_a_measured_fit() {
        // The counterpart to a fastener stack, and the reason zero interference fits across 41,435
        // coaxial relations was suspicious: nothing was looking for them.
        let mut fx = Fx::new();
        let bearing = EntityId::new(0, Kind::Part, 3);
        fx.roles.insert(bearing, PartRole::Bearing);
        fx.ids.insert(bearing, "iso15:625".to_string());
        // 625: bore 5, outside 16, width 5.
        fx.bearing_dims.insert(bearing, (5.0, 16.0, 5.0));
        // The housing bore is 15.98 — two hundredths under the race, i.e. a press fit.
        fx.holes.insert(
            EntityId::new(0, Kind::Part, 2),
            vec![hole(2, 0.0, 5.0, 15.98, true, ThreadHint::None)],
        );
        fx.holes.insert(
            bearing,
            vec![hole(3, 0.0, 5.0, 16.0, true, ThreadHint::None)],
        );

        let (l2, stats) = fx.run();
        assert_eq!(stats.seats, 1, "one bearing in one housing");
        let s = &l2.seats[0];
        assert_eq!(s.bearing_id, "iso15:625");
        assert!(
            matches!(s.fit_outer, eir::Fit::Interference { amount } if (amount - 0.02).abs() < 1e-9)
        );
    }

    #[test]
    fn a_bearing_with_a_bore_is_one_seat_not_one_per_cylinder() {
        // The bearing brings its outer race AND its bore to the axis group. Both used to anchor a
        // seat search, so every bearing seat was reported twice.
        let mut fx = Fx::new();
        let bearing = EntityId::new(0, Kind::Part, 3);
        fx.roles.insert(bearing, PartRole::Bearing);
        fx.bearing_dims.insert(bearing, (5.0, 16.0, 5.0));
        fx.holes.insert(
            EntityId::new(0, Kind::Part, 2),
            vec![hole(2, 0.0, 5.0, 15.98, true, ThreadHint::None)],
        );
        fx.holes.insert(
            bearing,
            vec![
                hole(3, 0.0, 5.0, 16.0, true, ThreadHint::None),
                hole(3, 0.0, 5.0, 5.0, true, ThreadHint::None),
            ],
        );
        let (l2, stats) = fx.run();
        assert_eq!(l2.seats.len(), 1);
        assert_eq!(stats.seats, 1);
    }

    #[test]
    fn a_bore_nowhere_near_the_race_is_not_a_seat() {
        let mut fx = Fx::new();
        let bearing = EntityId::new(0, Kind::Part, 3);
        fx.roles.insert(bearing, PartRole::Bearing);
        fx.bearing_dims.insert(bearing, (5.0, 16.0, 5.0));
        fx.holes.insert(
            bearing,
            vec![hole(3, 0.0, 5.0, 16.0, true, ThreadHint::None)],
        );
        // The other plate's Ø3.4 clearance hole is not a bearing seat.
        let (l2, _) = fx.run();
        assert!(l2.seats.is_empty());
    }

    #[test]
    fn a_bearing_is_not_treated_as_a_clamped_member() {
        let mut fx = Fx::new();
        let bearing = EntityId::new(0, Kind::Part, 3);
        fx.roles.insert(bearing, PartRole::Bearing);
        fx.bearing_dims.insert(bearing, (5.0, 16.0, 5.0));
        let (l2, _) = fx.run();
        assert!(!l2.stacks[0].clamped.contains(&Ref::new(
            Kind::Instance,
            EntityId::new(0, Kind::Instance, 3)
        )));
    }

    #[test]
    fn projection_is_deterministic() {
        let fx = Fx::new();
        let a = fx.run().0;
        let b = fx.run().0;
        let key = |l: &L2| {
            (
                l.stacks
                    .iter()
                    .map(|s| (s.id, s.grip_length, s.clamped.len()))
                    .collect::<Vec<_>>(),
                l.coaxial
                    .iter()
                    .map(|c| (c.id, c.d_a, c.d_b))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(key(&a), key(&b));
    }
}
