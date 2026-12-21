//! Design-for-manufacture checks over compiled EIR.
//!
//! The first consumer of the IR that is not a benchmark. Everything upstream exists to make this
//! kind of question cheap: the rules below are a few dozen lines each because L1 already knows what
//! a hole is, how deep it goes, whether it is threaded and what sits in its mouth.
//!
//! # These are rules of thumb, and they say so
//!
//! Manufacturing guidance is not physics. Minimum edge distance depends on material, process, load
//! and who you ask; "1.5×D" is a common shop convention, not a derivation. Every [`Finding`] carries
//! the threshold it applied and the assumption behind it, so a reader can disagree with the rule
//! rather than only with the verdict.
//!
//! Where the geometry cannot support a rule, the check **abstains** rather than guessing. An
//! `worldir dfm` run that reports nothing on a part it could not measure is telling the truth; one
//! that invents a clean bill of health is not.
//!
//! # What is deliberately not here
//!
//! No draft-angle, wall-thickness or undercut checks. Those need a solid model — the volume between
//! faces — and L0 carries a face inventory, not a solid. Guessing wall thickness from a bounding box
//! would produce confident nonsense on exactly the organic shapes where it matters most.

use eir::{Determined, Hole, HoleEntry, Part, ThreadHint};

/// How much a finding should worry someone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Severity {
    /// Will not manufacture, or will not assemble.
    Blocking,
    /// Manufacturable, but outside common practice — likely to be questioned.
    Advisory,
}

/// One DFM observation about one feature.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Finding {
    pub rule: &'static str,
    pub severity: Severity,
    pub part: String,
    /// Human-readable statement of what was measured.
    pub detail: String,
    /// The threshold applied, and where it comes from. Stated so the rule can be argued with.
    pub basis: &'static str,
    /// The L1 holes the finding is about, so a reader can resolve each one back to its geometry.
    pub holes: Vec<eir::EntityId>,
}

/// Minimum thread engagement, in multiples of nominal diameter.
///
/// 1×D is the usual floor for steel-into-steel; aluminium and plastics want 1.5–2×D because the
/// weaker material strips before the bolt yields. **The material is unknown** — an AP214 file
/// carries geometry, not a material spec — so this applies the most permissive threshold and says
/// so. A part that fails at 1×D fails in any material.
pub const MIN_ENGAGEMENT_D: f64 = 1.0;

/// Minimum hole-centre-to-edge distance, in multiples of hole diameter.
pub const MIN_EDGE_D: f64 = 1.5;

/// Minimum wall left between two parallel holes, as a fraction of the larger diameter.
///
/// Expressed as a WALL rather than a centre pitch, because the wall is the thing that fails. An
/// earlier version demanded 2×D centre-to-centre — equivalent to a wall of one full diameter — and
/// reported 58,531 findings on one machine. Two Ø3 holes 5 mm apart is a completely ordinary
/// bracket, and a rule that calls it a defect is measuring its own conservatism.
pub const MIN_WALL_D: f64 = 0.5;

/// Absolute floor on that wall, mm. Below this the ratio stops mattering: 0.3 mm of material is
/// thin whatever diameter it sits between.
pub const MIN_WALL_MM: f64 = 0.8;

/// Ignore features below this size, in mm.
///
/// Sub-millimetre "holes" in a STEP file are usually fillet or chamfer artefacts caught by the
/// cylinder clusterer, not features anyone drills. Reporting DFM findings about them would bury the
/// real ones.
pub const MIN_FEATURE_MM: f64 = 1.0;

/// Run every rule over one part.
pub fn check(part: &Part, holes: &[Hole]) -> Vec<Finding> {
    let mut out = Vec::new();
    let name = part
        .labels
        .first()
        .map(|l| l.text.clone())
        .unwrap_or_else(|| part.id.to_string());
    let real: Vec<&Hole> = holes
        .iter()
        .filter(|h| h.diameter >= MIN_FEATURE_MM)
        .collect();

    for h in &real {
        thread_engagement(h, &name, &mut out);
        counterbore_depth(h, &name, &mut out);
    }
    edge_distance(part, &real, &name, &mut out);
    hole_spacing(&real, &name, &mut out);
    out
}

/// A tapped hole must be deep enough for the thread to hold.
fn thread_engagement(h: &Hole, name: &str, out: &mut Vec<Finding>) {
    let ThreadHint::NominalFit { nominal_mm } = h.thread else {
        return;
    };
    // A through hole engages the full thickness and cannot be short by this measure.
    if matches!(h.through, Determined::Known(true)) {
        return;
    }
    if h.depth <= 0.0 {
        // Depth unresolved: the hole's bounding vertices did not give a span. Abstain rather than
        // report a zero-depth hole, which is a measurement failure and not a design fault.
        return;
    }
    let ratio = h.depth / nominal_mm;
    if ratio < MIN_ENGAGEMENT_D {
        out.push(Finding {
            rule: "thread-engagement",
            severity: Severity::Blocking,
            part: name.to_owned(),
            detail: format!(
                "M{nominal_mm:.0} tapped hole is {:.2}mm deep — {ratio:.2}×D of thread engagement",
                h.depth
            ),
            basis: "1×D is the floor for steel into steel; aluminium and plastics want 1.5–2×D. \
                    Material is unknown (AP214 carries no material spec), so the most permissive \
                    threshold is applied — a part failing here fails in any material.",
            holes: vec![h.id],
        });
    }
}

/// A hole too near an edge blows out when drilled and tears under load.
///
/// One finding per part naming the worst hole, for the same reason as `hole_spacing`: a compact
/// bracket has many holes near its outline and one finding each buries everything else.
fn edge_distance(part: &Part, holes: &[&Hole], name: &str, out: &mut Vec<Finding>) {
    let mut worst: Option<(f64, f64, eir::EntityId)> = None;
    let mut n = 0usize;
    for h in holes {
        if let Some((gap, d)) = edge_gap(part, h) {
            n += 1;
            if worst.is_none_or(|(w, _, _)| gap < w) {
                worst = Some((gap, d, h.id));
            }
        }
    }
    let Some((gap, d, worst_id)) = worst else {
        return;
    };
    out.push(Finding {
        rule: "edge-distance",
        severity: Severity::Advisory,
        part: name.to_owned(),
        detail: format!(
            "closest hole to an edge is Ø{d:.2} at {gap:.2}mm — {:.2}×D, wanted {MIN_EDGE_D:.1}×D; \
             {n} hole(s) below the minimum",
            gap / d
        ),
        basis: "1.5×D centre-to-edge is a MACHINING convention. FDM and injection-moulded parts \
                routinely and acceptably sit under it, and this system does not know the process — \
                so on a printed assembly treat this as a census, not a defect list.",
        holes: vec![worst_id],
    });
}

fn edge_gap(part: &Part, h: &Hole) -> Option<(f64, f64)> {
    // Distance from the hole axis to each bounding-box face, perpendicular to the axis. The bbox is
    // a conservative outer bound: a real edge can only be closer, so a finding here is never a
    // false alarm caused by the approximation, and a clean result is not proof of clearance.
    let p = [h.axis[0], h.axis[1], h.axis[2]];
    let d = [h.axis[3], h.axis[4], h.axis[5]];
    let need = MIN_EDGE_D * h.diameter;
    let mut nearest: Option<f64> = None;
    for ax in 0..3 {
        // Only axes the hole runs across; distance along the hole's own direction is depth.
        if d[ax].abs() > 0.9 {
            continue;
        }
        for edge in [part.bbox[ax], part.bbox[ax + 3]] {
            let gap = (p[ax] - edge).abs();
            if nearest.is_none_or(|w| gap < w) {
                nearest = Some(gap);
            }
        }
    }
    nearest.filter(|g| *g < need).map(|g| (g, h.diameter))
}

/// Two holes too close leave a wall thinner than the material can carry.
///
/// Reported as ONE finding per part naming the worst pair, not one per pair. A part with a hole
/// array has O(n²) close pairs and emitting each drowns everything else — 58,531 findings on one
/// machine, against 104 that were actually blocking.
fn hole_spacing(holes: &[&Hole], name: &str, out: &mut Vec<Finding>) {
    let mut worst: Option<(f64, f64, f64, [eir::EntityId; 2])> = None;
    let mut n_close = 0usize;
    for (i, a) in holes.iter().enumerate() {
        for b in holes.iter().skip(i + 1) {
            // Only holes on parallel axes: two holes crossing at an angle are a different feature.
            let dot = a.axis[3] * b.axis[3] + a.axis[4] * b.axis[4] + a.axis[5] * b.axis[5];
            if dot.abs() < 0.99 {
                continue;
            }
            let v = [
                a.axis[0] - b.axis[0],
                a.axis[1] - b.axis[1],
                a.axis[2] - b.axis[2],
            ];
            let along = v[0] * a.axis[3] + v[1] * a.axis[4] + v[2] * a.axis[5];
            let perp = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2] - along * along)
                .max(0.0)
                .sqrt();
            let larger = a.diameter.max(b.diameter);
            // NESTED, not adjacent. A counterbore sits over its own hole, and a hole recovered
            // twice sits over itself; in both cases one centre lies inside the other circle and
            // there is no wall between them to be thin. The exact-coaxial test this replaces let a
            // pair 0.39mm apart through and reported the wall as -5.61mm, which is not a thin wall
            // but a statement that the two overlap.
            if perp < larger / 2.0 {
                continue;
            }
            // The wall is what fails, not the pitch.
            let wall = perp - (a.diameter + b.diameter) / 2.0;
            if wall < (MIN_WALL_D * larger).max(MIN_WALL_MM) {
                worst = Some(match worst {
                    Some((w, _, _, _)) if w <= wall => worst.unwrap(),
                    _ => (wall, a.diameter, b.diameter, [a.id, b.id]),
                });
                n_close += 1;
            }
        }
    }
    if let Some((wall, da, db, pair)) = worst {
        out.push(Finding {
            rule: "hole-spacing",
            severity: Severity::Advisory,
            part: name.to_owned(),
            detail: format!(
                "thinnest wall between parallel holes is {wall:.2}mm (between Ø{da:.2} and \
                 Ø{db:.2}); {n_close} pair(s) below the minimum"
            ),
            basis: "Wall must be at least 0.5×D of the larger hole, floored at 0.8mm — expressed \
                    as a WALL because that is what fails. Parallel, non-nested holes only; \
                    crossing holes are a \
                    different feature.",
            holes: pair.to_vec(),
        });
    }
}

/// A counterbore must be wider than the hole it covers, and not swallow the whole part.
fn counterbore_depth(h: &Hole, name: &str, out: &mut Vec<Finding>) {
    let Some(HoleEntry::Counterbore { diameter, depth }) = h.entry else {
        return;
    };
    if diameter <= h.diameter {
        out.push(Finding {
            rule: "counterbore-geometry",
            severity: Severity::Blocking,
            part: name.to_owned(),
            detail: format!(
                "counterbore Ø{diameter:.2} is not wider than the Ø{:.2} hole it covers",
                h.diameter
            ),
            basis: "A counterbore exists to seat a head; one no wider than the through hole seats \
                    nothing and is almost always a modelling error.",
            holes: vec![h.id],
        });
    }
    if h.depth > 0.0 && depth >= h.depth {
        out.push(Finding {
            rule: "counterbore-geometry",
            severity: Severity::Blocking,
            part: name.to_owned(),
            detail: format!(
                "counterbore is {depth:.2}mm deep into a {:.2}mm hole",
                h.depth
            ),
            basis: "A counterbore deeper than the feature it opens leaves no hole beneath it.",
            holes: vec![h.id],
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{EntityId, FrameKind, Kind, Ref, ShapeHash};

    fn part(bbox: [f64; 6]) -> Part {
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
            n_faces: 6,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: [0; 8],
            labels: vec![],
        }
    }

    fn hole(d: f64, depth: f64, axis: [f64; 6]) -> Hole {
        Hole {
            id: EntityId::new(0, Kind::Hole, 1),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, 1)),
            axis,
            diameter: d,
            depth,
            through: Determined::Known(false),
            entry: None,
            thread: ThreadHint::None,
            faces: vec![],
            confidence: 1.0,
        }
    }

    #[test]
    fn a_shallow_tapped_hole_is_blocking() {
        let mut h = hole(2.5, 2.0, [10.0, 10.0, 0.0, 0.0, 0.0, 1.0]);
        h.thread = ThreadHint::NominalFit { nominal_mm: 3.0 };
        let f = check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 10.0]), &[h]);
        let e = f
            .iter()
            .find(|f| f.rule == "thread-engagement")
            .expect("should fire");
        assert_eq!(e.severity, Severity::Blocking);
        assert!(e.detail.contains("0.67×D"), "{}", e.detail);
    }

    #[test]
    fn a_deep_enough_tapped_hole_is_silent() {
        let mut h = hole(2.5, 6.0, [10.0, 10.0, 0.0, 0.0, 0.0, 1.0]);
        h.thread = ThreadHint::NominalFit { nominal_mm: 3.0 };
        let f = check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 10.0]), &[h]);
        assert!(!f.iter().any(|f| f.rule == "thread-engagement"));
    }

    #[test]
    fn a_through_hole_cannot_be_short_of_engagement() {
        // It engages the full thickness by definition; measuring it as shallow is meaningless.
        let mut h = hole(2.5, 1.0, [10.0, 10.0, 0.0, 0.0, 0.0, 1.0]);
        h.thread = ThreadHint::NominalFit { nominal_mm: 3.0 };
        h.through = Determined::Known(true);
        assert!(!check(&part([0.0; 6]), &[h])
            .iter()
            .any(|f| f.rule == "thread-engagement"));
    }

    #[test]
    fn an_unmeasured_depth_abstains_rather_than_reporting_zero() {
        // depth 0 is a measurement failure, not a design fault. Reporting it as one would make
        // every part with unresolved vertices look catastrophically bad.
        let mut h = hole(2.5, 0.0, [10.0, 10.0, 0.0, 0.0, 0.0, 1.0]);
        h.thread = ThreadHint::NominalFit { nominal_mm: 3.0 };
        assert!(check(&part([0.0; 6]), &[h]).is_empty());
    }

    #[test]
    fn a_hole_near_an_edge_is_flagged() {
        // Ø6 hole 3mm from the x=0 face: 0.5×D against a wanted 1.5×D.
        let h = hole(6.0, 5.0, [3.0, 20.0, 0.0, 0.0, 0.0, 1.0]);
        let f = check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 10.0]), &[h]);
        assert!(f.iter().any(|f| f.rule == "edge-distance"), "{f:#?}");
    }

    #[test]
    fn a_centred_hole_is_not_flagged() {
        let h = hole(6.0, 5.0, [20.0, 20.0, 0.0, 0.0, 0.0, 1.0]);
        assert!(!check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 10.0]), &[h])
            .iter()
            .any(|f| f.rule == "edge-distance"));
    }

    #[test]
    fn crowded_parallel_holes_are_flagged_and_coaxial_ones_are_not() {
        let a = hole(4.0, 5.0, [20.0, 20.0, 0.0, 0.0, 0.0, 1.0]);
        let mut b = hole(4.0, 5.0, [24.0, 20.0, 0.0, 0.0, 0.0, 1.0]); // 4mm apart, want 8
        b.id = EntityId::new(0, Kind::Hole, 2);
        let p = part([0.0, 0.0, 0.0, 100.0, 100.0, 10.0]);
        assert!(check(&p, &[a.clone(), b])
            .iter()
            .any(|f| f.rule == "hole-spacing"));

        // The same hole seen twice — a counterbore over its own bore — is one feature, not two.
        let mut coax = a.clone();
        coax.id = EntityId::new(0, Kind::Hole, 3);
        coax.diameter = 8.0;
        assert!(!check(&p, &[a, coax])
            .iter()
            .any(|f| f.rule == "hole-spacing"));
    }

    #[test]
    fn sub_millimetre_features_are_ignored() {
        // Fillet and chamfer artefacts caught by the cylinder clusterer would otherwise bury the
        // real findings.
        let mut h = hole(0.4, 0.1, [0.1, 0.1, 0.0, 0.0, 0.0, 1.0]);
        h.thread = ThreadHint::NominalFit { nominal_mm: 3.0 };
        assert!(check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 10.0]), &[h]).is_empty());
    }

    #[test]
    fn a_counterbore_narrower_than_its_hole_is_blocking() {
        let mut h = hole(6.0, 20.0, [20.0, 20.0, 0.0, 0.0, 0.0, 1.0]);
        h.entry = Some(HoleEntry::Counterbore {
            diameter: 5.0,
            depth: 2.0,
        });
        let f = check(&part([0.0, 0.0, 0.0, 40.0, 40.0, 30.0]), &[h]);
        assert!(f
            .iter()
            .any(|f| f.rule == "counterbore-geometry" && f.severity == Severity::Blocking));
    }

    #[cfg(test)]
    mod nesting_tests {
        use super::*;

        fn hole(d: f64, at: [f64; 3]) -> Hole {
            Hole {
                id: eir::EntityId(1),
                part: eir::Ref::new(eir::Kind::Part, eir::EntityId(1)),
                axis: [at[0], at[1], at[2], 0.0, 0.0, 1.0],
                diameter: d,
                depth: 5.0,
                through: Determined::Known(true),
                entry: None,
                thread: ThreadHint::None,
                faces: vec![],
                confidence: 1.0,
            }
        }

        #[test]
        fn a_counterbore_over_its_own_hole_is_not_a_thin_wall() {
            // Nested, so there is no wall between them. Before this, a pair 0.39mm off-axis reported
            // "thinnest wall is -5.61mm", which is not a finding but arithmetic on overlapping circles.
            let (a, b) = (hole(6.0, [0.0, 0.0, 0.0]), hole(3.5, [0.39, 0.0, 0.0]));
            let mut out = Vec::new();
            hole_spacing(&[&a, &b], "p", &mut out);
            assert!(out.is_empty(), "{out:?}");
        }

        #[test]
        fn genuinely_adjacent_holes_are_still_reported() {
            // And the guard must not swallow the real case: two Ø3 holes 3.2mm apart leave a 0.2mm wall.
            let (a, b) = (hole(3.0, [0.0, 0.0, 0.0]), hole(3.0, [3.2, 0.0, 0.0]));
            let mut out = Vec::new();
            hole_spacing(&[&a, &b], "p", &mut out);
            assert_eq!(out.len(), 1, "{out:?}");
            assert!(out[0].detail.contains("0.20"), "{}", out[0].detail);
        }
    }
}
