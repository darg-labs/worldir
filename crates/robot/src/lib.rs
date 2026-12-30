//! What it would take to assemble this, mechanically.
//!
//! The first pass that reads the IR and answers a question about the *factory* rather than the
//! product. Everything upstream describes a machine; this describes the machine that builds it.
//!
//! # Why this is derivable at all
//!
//! It is derivable because L2 exists. A fastener stack is not a shape — it is `bolt, clamped
//! members, world-space axis, grip length`, which is an **operation**: drive this screw, along this
//! vector, to this depth. Once assembly is a list of operations with directions and tolerances,
//! most of a cell specification follows arithmetically:
//!
//! | requirement | comes from |
//! |-------------------|----------------------------------------------------------------|
//! | reach | the assembly's own bounding box, over L0 instance transforms   |
//! | payload | the heaviest part's volume × an assumed density |
//! | repeatability | the tightest `Fit::Clearance` in L2 — peg-in-hole is the limit |
//! | **degrees of freedom** | how many distinct directions the stack axes point in |
//! | drivers | the catalogue family of each identified bolt |
//!
//! The fourth is the one worth the trouble. If every screw in a machine drives along one axis, a
//! 4-DOF SCARA can build it and a 6-axis arm is money wasted; if the axes span three directions,
//! either the arm has six joints or the fixture has to re-orient the work. That is a real
//! procurement decision and it falls straight out of geometry the compiler already has.
//!
//! # What this deliberately does not claim
//!
//! * **No collision checking, no reachability, no grasp planning.** Those need swept volumes and a
//!   kernel. This says what a cell must be *capable* of, not that a given robot can execute it.
//! * **No sequence of its own.** A valid order is not derivable from parts alone: the
//!   same parts admit many orders. An order can be supplied from a manual; without one, operations are grouped by
//!   axis, which is a sensible batching and explicitly not a precedence claim.
//! * **Density is assumed, not read.** AP214 carries no material. Identified catalogue parts are
//!   taken as steel and everything else as printed plastic, which is right for the corpus and
//!   stated on the output rather than buried.

#[cfg(test)]
use eir::Ref;
use eir::{Determined, EntityId, Fit, Instance, Part};
use std::collections::BTreeMap;

/// Steel, g/cm³. Applied to parts the catalogue identified — they are bought fasteners.
pub const RHO_STEEL: f64 = 7.85;
/// PLA/ABS, g/cm³. Applied to everything else, which in this corpus is a printed part.
pub const RHO_PLASTIC: f64 = 1.24;

/// Safety factor between the clearance available and the repeatability demanded.
///
/// A peg with diametral clearance `c` tolerates a radial position error of `c/2` before it jams on
/// the rim. Demanding `c/4` leaves half the budget for everything this analysis cannot see —
/// fixture tolerance, part warp, gripper slip — and those are together larger than the arm's own
/// repeatability in every real cell.
pub const CLEARANCE_SAFETY: f64 = 4.0;

/// How parallel two axes must be to count as one direction, as |cos|. ~5.7°.
const AXIS_COS: f64 = 0.995;

/// A tool the cell needs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct Driver {
    /// `hex 2.5 mm`, `spanner 5.5 mm`.
    pub tool: String,
    pub operations: usize,
}

/// One direction screws are driven along, and how many go that way.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Approach {
    pub direction: [f64; 3],
    pub operations: usize,
    /// The L2 fastener stacks driven along this direction: the evidence for the count.
    pub stacks: Vec<EntityId>,
}

/// What a cell must be able to do.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Cell {
    pub source: String,
    /// mm, the assembly's own extent.
    pub envelope_mm: [f64; 3],
    /// mm, half the envelope diagonal — an arm at the centre must reach the far corner.
    pub reach_mm: f64,
    /// g, the heaviest single part handled. `None` when no part carried a computed volume.
    ///
    /// STEP does not record volume and computing it needs a kernel, so on an AP214 assembly this is
    /// almost always `None`. Falling back to bounding boxes was tried and abandoned: one Trident
    /// node's box gives 1,015 m³ and the "payload" came out at 1.26 million kg, which excluded
    /// every robot ever built for a reason that had nothing to do with the machine. A mesh, by
    /// contrast, gives volume exactly — so the mesh front end can state a payload where this cannot.
    pub payload_g: Option<f64>,
    pub heaviest: Option<String>,
    /// The L0 part that set the payload.
    pub heaviest_part: Option<EntityId>,
    /// mm. `None` when no clearance fit was resolved, which is an abstention and not "no limit".
    pub repeatability_mm: Option<f64>,
    /// What set that limit, so the number can be argued with.
    pub tightest_fit: Option<String>,
    /// The L2 coaxial relation that set the repeatability requirement.
    pub tightest_fit_id: Option<EntityId>,
    /// mm, the MEDIAN insertion clearance. Says whether one outlier governs the requirement or
    /// whether the whole machine is built that tightly — a completely different conversation.
    pub median_clearance_mm: Option<f64>,
    /// Insertions counted for the two numbers above.
    pub insertions: usize,
    pub dof: u8,
    pub approaches: Vec<Approach>,
    pub drivers: Vec<Driver>,
    pub screw_ops: usize,
    pub place_ops: usize,
    /// Screws whose family the catalogue never identified, so no driver could be named.
    pub unknown_driver_ops: usize,
    pub notes: Vec<String>,
}

/// The inputs, gathered from a compiled assembly.
pub struct Input<'a> {
    pub source: String,
    pub instances: &'a [Instance],
    pub parts: &'a BTreeMap<EntityId, Part>,
    pub stacks: &'a [eir::FastenerStack],
    pub coaxial: &'a [eir::Coaxial],
    /// Part id → catalogue identity, where the matcher resolved one.
    pub ids: &'a BTreeMap<EntityId, String>,
    /// Instance ref → the part it instantiates. Lets a coaxial fit be traced back to whether
    /// either side is a bought fastener, which is what makes it a robot operation.
    pub inst_part: &'a BTreeMap<eir::Ref, EntityId>,
}

pub fn plan(inp: &Input<'_>) -> Cell {
    let mut notes = Vec::new();

    // ---- envelope and reach, from where the instances actually are ----------------------------
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in inp.instances {
        for k in 0..3 {
            let t = i.transform[k * 4 + 3];
            lo[k] = lo[k].min(t);
            hi[k] = hi[k].max(t);
        }
    }
    let envelope = if inp.instances.is_empty() {
        [0.0; 3]
    } else {
        [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
    };
    // Instance ORIGINS, not swept part volume: a part's own extent is in its local frame and adding
    // it would need the rotation applied to the bbox. The envelope is therefore a lower bound, and
    // saying so is better than inflating it by a guess.
    let reach = 0.5 * (envelope.iter().map(|v| v * v).sum::<f64>()).sqrt();
    if !inp.instances.is_empty() {
        notes.push(
            "Envelope spans instance ORIGINS. Parts extend beyond their origins, so this is a \
             lower bound on the volume a cell must cover."
                .to_owned(),
        );
    }

    // ---- payload, from the heaviest part -------------------------------------------------------
    let mut payload_g: Option<f64> = None;
    let mut heaviest: Option<String> = None;
    let mut heaviest_part: Option<EntityId> = None;
    for p in inp.parts.values() {
        let Determined::Known(v_mm3) = p.volume else {
            continue;
        };
        if v_mm3 <= 0.0 {
            continue;
        }
        let rho = if inp.ids.contains_key(&p.id) {
            RHO_STEEL
        } else {
            RHO_PLASTIC
        };
        let g = v_mm3 / 1000.0 * rho;
        if payload_g.is_none_or(|m| g > m) {
            payload_g = Some(g);
            heaviest_part = Some(p.id);
            heaviest = Some(
                inp.ids
                    .get(&p.id)
                    .cloned()
                    .or_else(|| p.labels.first().map(|l| l.text.clone()))
                    .unwrap_or_else(|| "unnamed part".to_owned()),
            );
        }
    }
    if payload_g.is_none() {
        notes.push(
            "No payload stated: no part carried a computed volume. STEP does not record one and this pass will not substitute a bounding box, which overstated a Trident node by six orders of magnitude."
                .to_owned(),
        );
    }

    // ---- repeatability, from the tightest clearance the assembly actually contains -------------
    let mut tightest: Option<(f64, String, EntityId)> = None;
    let mut clearances: Vec<f64> = Vec::new();
    let fastener_at = |r: &eir::Ref, d: f64| -> Option<String> {
        let id = inp.inst_part.get(r).and_then(|p| inp.ids.get(p))?;
        let nominal = nominal_mm(id)?;
        // The fit must be AT the fastener's own diameter. An identified part is not enough: an
        // M4 hex bolt also carries incidental Ø1.90 geometry, and that pair set the requirement to
        // ±0.011mm and excluded every robot class made. What an arm has to achieve is starting the
        // M4 into its clearance hole, so the M4 is the diameter that matters.
        ((d - nominal).abs() <= 0.5).then(|| id.clone())
    };
    for c in inp.coaxial {
        if fastener_at(&c.a, c.d_a).is_none() && fastener_at(&c.b, c.d_b).is_none() {
            continue;
        }
        // Interference and transition fits are PRESSED, not placed by an arm's positional
        // accuracy, so they say nothing about repeatability and are deliberately skipped.
        if let Fit::Clearance { amount } = c.fit {
            if amount > 1e-9 {
                clearances.push(amount);
            }
            if amount > 1e-9 && tightest.as_ref().is_none_or(|(a, _, _)| amount < *a) {
                let name = |r: &eir::Ref| {
                    inp.inst_part
                        .get(r)
                        .and_then(|id| inp.ids.get(id).cloned())
                        .unwrap_or_else(|| "unidentified".to_owned())
                };
                let _ = &name;
                tightest = Some((
                    amount,
                    format!(
                        "{} Ø{:.2} in {} Ø{:.2}, {amount:.3}mm",
                        name(&c.b),
                        c.d_b,
                        name(&c.a),
                        c.d_a
                    ),
                    c.id,
                ));
            }
        }
    }
    clearances.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = (!clearances.is_empty()).then(|| clearances[clearances.len() / 2]);
    let repeatability = tightest.as_ref().map(|(a, _, _)| a / CLEARANCE_SAFETY);
    if let (Some(t), Some(m)) = (tightest.as_ref().map(|(a, _, _)| *a), median) {
        if m > t * 3.0 {
            notes.push(format!(
                "One outlier governs: the tightest insertion is {t:.3}mm but the median is {m:.3}mm, which would ask only ±{:.3}mm. Chamfering or opening that single hole changes what the cell has to be.",
                m / CLEARANCE_SAFETY
            ));
        }
    }
    if repeatability.is_none() {
        notes.push(
            "No clearance fit resolved, so no repeatability requirement is stated. That is an \
             abstention, not a finding that any accuracy will do."
                .to_owned(),
        );
    }

    // ---- approach directions, and from them the degrees of freedom -----------------------------
    let mut approaches: Vec<Approach> = Vec::new();
    for s in inp.stacks {
        let d = unit([s.axis[3], s.axis[4], s.axis[5]]);
        // Sign-folded: driving +Z and −Z is one direction to a machine that can be fed from either
        // side, and the fixture flip that separates them is a fixturing decision, not a DOF.
        let d = canonical(d);
        match approaches
            .iter_mut()
            .find(|a| dot(a.direction, d).abs() >= AXIS_COS)
        {
            Some(a) => {
                a.operations += 1;
                a.stacks.push(s.id);
            }
            None => approaches.push(Approach {
                direction: d,
                operations: 1,
                stacks: vec![s.id],
            }),
        }
    }
    approaches.sort_by_key(|a| std::cmp::Reverse(a.operations));

    let dof = match approaches.len() {
        0 | 1 => 4,
        _ => 6,
    };
    if approaches.len() == 1 {
        notes.push(
            "Every screw drives along ONE axis, so four degrees of freedom suffice — a SCARA can \
             build this and a six-axis arm is capability nobody is using."
                .to_owned(),
        );
    } else if approaches.len() > 1 {
        notes.push(format!(
            "Screws drive along {} distinct axes, so either the arm has six degrees of freedom or \
             the fixture re-orients the work between {} groups.",
            approaches.len(),
            approaches.len()
        ));
    }

    // ---- drivers, from the catalogue family of each bolt ----------------------------------------
    let mut by_tool: BTreeMap<String, usize> = BTreeMap::new();
    let mut unknown = 0usize;
    for s in inp.stacks {
        match s.bolt_id.as_deref().and_then(driver_for) {
            Some(t) => *by_tool.entry(t).or_default() += 1,
            None => unknown += 1,
        }
    }
    let drivers: Vec<Driver> = by_tool
        .into_iter()
        .map(|(tool, operations)| Driver { tool, operations })
        .collect();
    if unknown > 0 {
        notes.push(format!(
            "{unknown} screw operation(s) have no identified catalogue family, so no driver could \
             be named. They are counted, never guessed."
        ));
    }

    // ---- operation counts ----------------------------------------------------------------------
    let fastener_parts: usize = inp
        .parts
        .values()
        .filter(|p| inp.ids.contains_key(&p.id))
        .count();
    let place_ops = inp.instances.len().saturating_sub(inp.stacks.len());

    Cell {
        source: inp.source.clone(),
        envelope_mm: envelope,
        reach_mm: reach,
        payload_g,
        heaviest,
        heaviest_part,
        repeatability_mm: repeatability,
        tightest_fit_id: tightest.as_ref().map(|(_, _, id)| *id),
        tightest_fit: tightest.map(|(_, s, _)| s),
        median_clearance_mm: median,
        insertions: clearances.len(),
        dof,
        approaches,
        drivers,
        screw_ops: inp.stacks.len(),
        place_ops,
        unknown_driver_ops: unknown,
        notes: {
            let mut n = notes;
            n.push(format!(
                "Density assumed: {RHO_STEEL} g/cm³ for the {fastener_parts} catalogue-identified \
                 parts, {RHO_PLASTIC} g/cm³ for the rest. AP214 carries no material."
            ));
            n
        },
    }
}

/// The tool that drives a given catalogue part.
///
/// Returns `None` for anything not recognised rather than defaulting to a hex key: naming the wrong
/// driver is how a cell gets specified with a tool changer it cannot use.
pub fn driver_for(catalog_id: &str) -> Option<String> {
    let (family, size) = catalog_id.split_once(':')?;
    let m: f64 = size
        .trim_start_matches('M')
        .split('x')
        .next()?
        .parse()
        .ok()?;
    // Hex socket across-flats per ISO 4762 / 7380 / 10642, and nut across-flats per ISO 4032.
    let hex = |m: f64| match m {
        x if (x - 2.0).abs() < 0.1 => Some(1.5),
        x if (x - 2.5).abs() < 0.1 => Some(2.0),
        x if (x - 3.0).abs() < 0.1 => Some(2.5),
        x if (x - 4.0).abs() < 0.1 => Some(3.0),
        x if (x - 5.0).abs() < 0.1 => Some(4.0),
        x if (x - 6.0).abs() < 0.1 => Some(5.0),
        x if (x - 8.0).abs() < 0.1 => Some(6.0),
        x if (x - 10.0).abs() < 0.1 => Some(8.0),
        _ => None,
    };
    let spanner = |m: f64| match m {
        x if (x - 3.0).abs() < 0.1 => Some(5.5),
        x if (x - 4.0).abs() < 0.1 => Some(7.0),
        x if (x - 5.0).abs() < 0.1 => Some(8.0),
        x if (x - 6.0).abs() < 0.1 => Some(10.0),
        x if (x - 8.0).abs() < 0.1 => Some(13.0),
        _ => None,
    };
    match family {
        // Socket-driven: cap, button, countersunk, low-head.
        "iso4762" | "iso7380" | "iso10642" | "din6912" => hex(m).map(|k| format!("hex {k} mm")),
        // Hex head, driven on the flats.
        "iso4017" => spanner(m).map(|k| format!("spanner {k} mm")),
        // Nuts: held, not driven, but the cell still needs the tool.
        "iso4032" | "iso4035" | "iso7040" => spanner(m).map(|k| format!("spanner {k} mm (nut)")),
        // Washers are placed, not driven.
        "iso7089" | "iso7093" | "din653" => None,
        _ => None,
    }
}

/// Thread size from a catalogue id: `iso4762:M3x8` -> 3.0.
pub fn nominal_mm(catalog_id: &str) -> Option<f64> {
    let (_, size) = catalog_id.split_once(':')?;
    size.trim_start_matches('M').split('x').next()?.parse().ok()
}

/// A class of robot, with the published envelope of that class rather than one vendor's model.
pub struct Class {
    pub name: &'static str,
    pub dof: u8,
    pub max_reach_mm: f64,
    pub max_payload_g: f64,
    pub repeatability_mm: f64,
    pub note: &'static str,
}

/// Representative classes. Ranges are the published span of widely-sold arms in each class, not a
/// specific product — a cell is specified against a class first and a model afterwards.
pub const CLASSES: &[Class] = &[
    Class {
        name: "SCARA, 4-axis",
        dof: 4,
        max_reach_mm: 1000.0,
        max_payload_g: 20000.0,
        repeatability_mm: 0.02,
        note: "Fastest and most accurate for vertical insertion, but drives one axis only.",
    },
    Class {
        name: "6-axis industrial",
        dof: 6,
        max_reach_mm: 1800.0,
        max_payload_g: 20000.0,
        repeatability_mm: 0.05,
        note: "Arbitrary approach directions; needs guarding.",
    },
    Class {
        name: "collaborative 6-axis",
        dof: 6,
        max_reach_mm: 1300.0,
        max_payload_g: 16000.0,
        repeatability_mm: 0.1,
        note: "No cell guarding, slower, and the loosest repeatability of the three.",
    },
];

/// True when repeatability alone rules every class out.
///
/// Worth its own question because the answer is not "buy a better arm" — no serial arm reaches
/// ±0.015mm, and the cells that assemble tight fits every day do it with a compliant wrist or a
/// lead-in chamfer that turns positional error into a guided slide. A plan that stops at "no robot
/// qualifies" has given up one step early.
pub fn only_repeatability_blocks(cell: &Cell) -> bool {
    let m = matches(cell);
    !m.iter().any(|(_, ok, _)| *ok)
        && m.iter()
            .all(|(_, ok, why)| *ok || why.contains("repeatability"))
        && m.iter().any(|(_, _, why)| {
            why.split(", ")
                .all(|w| w.is_empty() || w.contains("repeatability"))
        })
}

/// Reasons a robot falls short of the known cell requirements. An empty string
/// means all known requirements are met, with the same abstentions as the cell.
pub fn why_not(
    cell: &Cell,
    dof: u8,
    max_reach_mm: f64,
    max_payload_g: f64,
    repeatability_mm: f64,
) -> String {
    let mut why = Vec::new();
    if dof < cell.dof {
        why.push(format!("{dof} axes, needs {}", cell.dof));
    }
    if max_reach_mm < cell.reach_mm {
        why.push(format!("reach {max_reach_mm:.0} < {:.0}mm", cell.reach_mm));
    }
    if let Some(p) = cell.payload_g {
        if max_payload_g < p {
            why.push(format!("payload {max_payload_g:.0} < {p:.0}g"));
        }
    }
    if let Some(r) = cell.repeatability_mm {
        // 0.4 mm / 4 can be just short of 0.1 after a subtraction.
        if repeatability_mm > r + 1e-6 {
            why.push(format!("repeatability ±{repeatability_mm:.3} > ±{r:.3}mm"));
        }
    }
    why.join(", ")
}

/// Which classes meet the requirement, and why the others do not.
pub fn matches(cell: &Cell) -> Vec<(&'static str, bool, String)> {
    CLASSES
        .iter()
        .map(|c| {
            let why = why_not(
                cell,
                c.dof,
                c.max_reach_mm,
                c.max_payload_g,
                c.repeatability_mm,
            );
            (c.name, why.is_empty(), why)
        })
        .collect()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / n, v[1] / n, v[2] / n]
    }
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
/// Fold a direction and its negation together, deterministically.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(dir: [f64; 3], bolt: &str) -> eir::FastenerStack {
        eir::FastenerStack {
            id: EntityId(1),
            bolt: Ref::new(eir::Kind::Instance, EntityId(1)),
            bolt_id: Some(bolt.to_owned()),
            washers: vec![],
            clamped: vec![],
            end: eir::StackEnd::Unterminated,
            axis: [0.0, 0.0, 0.0, dir[0], dir[1], dir[2]],
            grip_length: 5.0,
            engagement: Determined::Known(3.0),
        }
    }
    /// Every instance maps to part 1, and part 1 is identified — so coaxial fits count.
    fn input<'a>(stacks: &'a [eir::FastenerStack], coax: &'a [eir::Coaxial]) -> Input<'a> {
        static NO_INST: &[Instance] = &[];
        let ids: BTreeMap<EntityId, String> = [(EntityId(1), "iso4762:M5x20".to_owned())]
            .into_iter()
            .collect();
        let mut ip = BTreeMap::new();
        for n in 1..=4u128 {
            ip.insert(Ref::new(eir::Kind::Instance, EntityId(n)), EntityId(1));
        }
        Input {
            source: "t".into(),
            instances: NO_INST,
            parts: Box::leak(Box::new(BTreeMap::new())),
            stacks,
            coaxial: coax,
            ids: Box::leak(Box::new(ids)),
            inst_part: Box::leak(Box::new(ip)),
        }
    }

    #[test]
    fn a_fit_between_two_unidentified_parts_sets_no_requirement() {
        // The defect this guards. A wire through a grommet is a tight coaxial pair that no arm
        // inserts; letting it speak demanded ±0.011mm and ruled out every robot ever built.
        let coax = vec![eir::Coaxial {
            id: EntityId(9),
            a: Ref::new(eir::Kind::Instance, EntityId(77)),
            b: Ref::new(eir::Kind::Instance, EntityId(78)),
            axis: [0.0; 6],
            d_a: 1.94,
            d_b: 1.90,
            fit: Fit::Clearance { amount: 0.04 },
        }];
        let c = plan(&input(&[], &coax));
        assert_eq!(
            c.repeatability_mm, None,
            "unidentified on both sides: {:?}",
            c.tightest_fit
        );
    }

    #[test]
    fn screws_along_one_axis_need_only_four_degrees_of_freedom() {
        // The finding this pass exists to produce. Opposed directions fold together: driving +Z and
        // −Z is one axis to a machine, and separating them is a fixture flip rather than a joint.
        let s = [
            stack([0.0, 0.0, 1.0], "iso4762:M3x8"),
            stack([0.0, 0.0, -1.0], "iso4762:M3x8"),
            stack([0.0, 0.0, 1.0], "iso4762:M3x8"),
        ];
        let c = plan(&input(&s, &[]));
        assert_eq!(c.approaches.len(), 1, "{:?}", c.approaches);
        assert_eq!(c.dof, 4);
        assert!(matches(&c)
            .iter()
            .any(|(n, ok, _)| *n == "SCARA, 4-axis" && *ok));
    }

    #[test]
    fn screws_along_three_axes_rule_a_scara_out() {
        let s = [
            stack([0.0, 0.0, 1.0], "iso4762:M3x8"),
            stack([1.0, 0.0, 0.0], "iso4762:M3x8"),
            stack([0.0, 1.0, 0.0], "iso4762:M5x20"),
        ];
        let c = plan(&input(&s, &[]));
        assert_eq!(c.approaches.len(), 3);
        assert_eq!(c.dof, 6);
        let m = matches(&c);
        let scara = m.iter().find(|(n, _, _)| *n == "SCARA, 4-axis").unwrap();
        assert!(!scara.1, "SCARA should be excluded");
        assert!(scara.2.contains("axes"), "and say why: {}", scara.2);
    }

    #[test]
    fn the_tightest_clearance_sets_the_repeatability_and_names_itself() {
        // A number nobody can argue with is a number nobody can check. The fit that set the
        // requirement travels with it.
        let coax = vec![
            eir::Coaxial {
                id: EntityId(1),
                a: Ref::new(eir::Kind::Instance, EntityId(1)),
                b: Ref::new(eir::Kind::Instance, EntityId(2)),
                axis: [0.0; 6],
                // An M5 screw in its clearance hole: the fit is AT the fastener's own diameter,
                // which is what makes it an insertion the arm has to achieve.
                d_a: 5.2,
                d_b: 5.0,
                fit: Fit::Clearance { amount: 0.2 },
            },
            eir::Coaxial {
                id: EntityId(2),
                a: Ref::new(eir::Kind::Instance, EntityId(3)),
                b: Ref::new(eir::Kind::Instance, EntityId(4)),
                axis: [0.0; 6],
                d_a: 6.0,
                d_b: 5.0,
                fit: Fit::Clearance { amount: 1.0 },
            },
        ];
        let c = plan(&input(&[], &coax));
        assert_eq!(c.repeatability_mm, Some(0.05), "0.2mm clearance / 4");
        assert!(c.tightest_fit.unwrap().contains("0.200"));
    }

    #[test]
    fn an_incidental_feature_on_a_fastener_does_not_set_the_requirement() {
        // An M5 screw also carries small geometry, and the tightest fit in a whole machine was one
        // of those: `iso4017:M4x28 Ø1.90 in unidentified Ø1.94` demanded ±0.011mm. Identity alone
        // was not enough of a gate — the fit has to be at the fastener's OWN diameter.
        let coax = vec![eir::Coaxial {
            id: EntityId(1),
            a: Ref::new(eir::Kind::Instance, EntityId(1)),
            b: Ref::new(eir::Kind::Instance, EntityId(2)),
            axis: [0.0; 6],
            d_a: 1.94,
            d_b: 1.90,
            fit: Fit::Clearance { amount: 0.04 },
        }];
        let c = plan(&input(&[], &coax));
        assert_eq!(c.repeatability_mm, None, "got {:?}", c.tightest_fit);
    }

    #[test]
    fn a_press_fit_says_nothing_about_repeatability() {
        // Interference is pressed home by force, not placed by positional accuracy. Letting it set
        // the requirement would demand an arm accurate to a micron for a bearing nobody positions.
        let coax = vec![eir::Coaxial {
            id: EntityId(1),
            a: Ref::new(eir::Kind::Instance, EntityId(1)),
            b: Ref::new(eir::Kind::Instance, EntityId(2)),
            axis: [0.0; 6],
            d_a: 8.0,
            d_b: 8.01,
            fit: Fit::Interference { amount: 0.01 },
        }];
        let c = plan(&input(&[], &coax));
        assert_eq!(c.repeatability_mm, None);
        assert!(c.notes.iter().any(|n| n.contains("abstention")));
    }

    #[test]
    fn an_unidentified_bolt_gets_no_driver_rather_than_a_plausible_one() {
        let mut s = stack([0.0, 0.0, 1.0], "iso4762:M3x8");
        s.bolt_id = None;
        let c = plan(&input(&[s], &[]));
        assert_eq!(c.unknown_driver_ops, 1);
        assert!(c.drivers.is_empty());
    }

    #[test]
    fn drivers_come_from_the_family_and_a_washer_drives_nothing() {
        assert_eq!(driver_for("iso4762:M3x8").as_deref(), Some("hex 2.5 mm"));
        assert_eq!(driver_for("iso7380:M5x12").as_deref(), Some("hex 4 mm"));
        assert_eq!(
            driver_for("iso4017:M6x30").as_deref(),
            Some("spanner 10 mm")
        );
        assert_eq!(
            driver_for("iso7089:M4").as_deref(),
            None,
            "a washer is placed, not driven"
        );
        assert_eq!(driver_for("nonsense").as_deref(), None);
    }
}
