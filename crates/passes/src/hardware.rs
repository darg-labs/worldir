//! What hardware a hole calls for.
//!
//! Everything upstream of this answers "what is this shape?". This answers the question a person
//! actually has in front of a printed part: **what do I need to buy to bolt it down?** A hole is
//! Ø3.4 and that fact is inert; "four M3 clearance holes, so four M3 screws and four M3 nuts" is
//! something you can act on.
//!
//! It works on `eir::Hole`, so it applies equally to a STEP assembly and a recovered mesh. A mesh
//! has no BOM because it has no assembly, but it does have holes — and this is the closest thing to
//! a parts list that a single body can honestly produce.
//!
//! # The tables genuinely collide, and the process is what separates them
//!
//! Merged, the three tables are denser than any achievable measurement: the tightest gap is
//! **0.05 mm** (Ø2.00 M1.6-clearance against Ø2.05 M2.5-tap-drill). Widening the tolerance to
//! absorb measurement error therefore destroys the answer — at ±0.12 mm, **19 of 44** table
//! diameters become ambiguous, and among the casualties is Ø3.4, the single most common hole in any
//! printed machine, which collides with the Ø3.3 M4 tap drill.
//!
//! The way out is not a tighter tolerance, which no measurement can deliver, but the observation
//! that **the tap-drill table does not apply to printed plastic.** You cannot cut a reliable metric
//! thread in FDM material — that is the entire reason heat-set inserts exist. Dropping it for
//! [`Process::Printed`] is engineering evidence, not a fudge, and it is what makes the output
//! usable: ambiguity falls from 19/44 to **7/34** at the same tolerance, and Ø3.4 resolves cleanly.
//!
//! What survives is irreducible and stays reported:
//!
//! | Ø     | could be                                       |
//! |-------|------------------------------------------------|
//! | 3.2   | M3 clearance (close) **or** M2.5 clearance (free) |
//! | 5.6   | M4 heat-set **or** M5 clearance (free)          |
//! | 6.4   | M6 clearance (close) **or** M5 heat-set         |
//!
//! Nothing in the file separates those — the distinction is the designer's intent. So every
//! candidate is returned, which is the same escalate-only-what-is-ambiguous discipline the matcher
//! uses.

use eir::{Determined, Hole};

/// What a fastener does in a hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Fit {
    /// The screw passes through. You need the screw, and something on the far side.
    Clearance,
    /// A counterbore that seats a socket-cap head. Calls for the same screw as the hole beneath it.
    HeadRecess,
    /// The hole is tapped, or is drilled to be tapped. The screw threads into the part itself.
    Tapped,
    /// A brass heat-set insert is pressed in, and the screw threads into that.
    ///
    /// Specific to printed plastic, and the reason this module exists separately from the STEP
    /// matcher: no ISO table has these, but every printed machine is full of them.
    HeatSet,
}

/// One candidate reading of one hole.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Call {
    /// Thread size, mm. `3.0` means M3.
    pub nominal_mm: f64,
    pub fit: Fit,
}

impl Call {
    pub fn describe(&self) -> String {
        match self.fit {
            Fit::Clearance => format!("M{:.0} clearance", self.nominal_mm),
            Fit::HeadRecess => format!("M{:.0} head recess", self.nominal_mm),
            Fit::Tapped => format!("M{:.0} tapped", self.nominal_mm),
            Fit::HeatSet => format!("M{:.0} heat-set insert", self.nominal_mm),
        }
    }
}

/// Clearance holes as PRINTED PARTS ACTUALLY USE THEM, measured from the corpus.
///
/// Not ISO 273, and this is the difference between a usable output and an empty one. Recovering 293
/// bores from 48 published Voron STLs gives a vocabulary of Ø3.5 (51), Ø6.0 (36), Ø5.4 (19),
/// Ø4.6 (18), Ø4.7 (17) — while ISO 273 medium says 3.4, 4.5, 5.5. FDM shrinks a hole, so
/// designers open it by 0.4–0.6 mm, and a table built on the standard matched almost nothing:
/// `z_rear_insert_2hole` reported "Ø3.50, Ø4.60, Ø5.99 — none determined" for what are plainly an
/// M3 clearance hole, an M3 insert bore and an M3 head recess.
///
/// So these are a CONVENTION observed in a corpus, not a specification, exactly as [`HEATSET`] is.
/// A shop that prints tighter will measure different holes, and the numbers are here to be edited.
const CLEARANCE_PRINTED: &[(f64, &[f64])] = &[
    (2.0, &[2.4, 2.5]),
    (2.5, &[2.9, 3.0]),
    (3.0, &[3.4, 3.5, 3.6]),
    (4.0, &[4.4, 4.5, 4.6]),
    (5.0, &[5.4, 5.5, 5.6]),
    (6.0, &[6.4, 6.5, 6.6]),
    (8.0, &[8.4, 8.5]),
];

/// Counterbores that swallow a socket-cap head.
///
/// Ø6.0 was the second most common bore in the corpus and matched nothing at all, because it is not
/// a clearance hole for anything: an M3 socket head is Ø5.5, and the recess that seats it is Ø6.0.
/// It calls for the same screw as the Ø3.5 hole below it, so counting both would order twice the
/// screws — [`needs`] deduplicates by (nominal, fit) and a head recess is its own fit.
const HEAD_RECESS: &[(f64, &[f64])] = &[(3.0, &[6.0, 6.2]), (4.0, &[7.5, 7.6]), (5.0, &[9.0, 9.5])];

/// Clearance holes, ISO 273 close / medium / free. Used for machined parts.
const CLEARANCE: &[(f64, [f64; 3])] = &[
    (1.6, [1.7, 1.8, 2.0]),
    (2.0, [2.2, 2.4, 2.6]),
    (2.5, [2.7, 2.9, 3.1]),
    (3.0, [3.2, 3.4, 3.6]),
    (4.0, [4.3, 4.5, 4.8]),
    (5.0, [5.3, 5.5, 5.8]),
    (6.0, [6.4, 6.6, 7.0]),
    (8.0, [8.4, 9.0, 10.0]),
    (10.0, [10.5, 11.0, 12.0]),
    (12.0, [13.0, 13.5, 14.5]),
];

/// Tap drills, the hole you cut a thread into.
const TAP: &[(f64, f64)] = &[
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

/// Heat-set insert bores.
///
/// From the McMaster-Carr / CNC Kitchen short inserts the printed-machine world standardised on,
/// which is also what the Voron and Prusa manuals specify. There is no ISO standard for these and
/// no pretence that there is — the source is stated because the numbers are a convention, not a
/// specification, and a shop using a different insert will measure different holes.
/// Ø4.6/4.7 are the Voron-specified M3 insert, which is longer than the CNC Kitchen Ø4.0 short
/// insert and appears just as often in the corpus (35 bores against 16). Both are listed, and the
/// collision they create with an M4 clearance hole at Ø4.6 is reported rather than resolved.
const HEATSET: &[(f64, &[f64])] = &[
    (3.0, &[4.0, 4.6, 4.7]),
    (4.0, &[5.6, 5.7]),
    (5.0, &[6.4]),
    (6.0, &[8.0]),
];

/// How the part is made. Decides whether cut threads are physically possible in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    /// FDM plastic. Cut metric threads do not hold, so tap drills are not candidates and heat-set
    /// inserts are. This is the default for an STL because an STL is overwhelmingly a print — an
    /// assumption stated here rather than buried, and overridable.
    Printed,
    /// Metal or machined plastic. Every table applies, and the output is correspondingly more
    /// ambiguous — 19 of 44 diameters rather than 7 of 34. That is the truth about a machined part,
    /// not a defect in the reading.
    Machined,
}

/// Matching band, mm.
///
/// Wider than `holes::TABLE_TOL_MM` (0.05), which absorbs CAD round-off on exact geometry; this
/// must also absorb a printed part's designed-in clearance and, on a mesh, the circle fit. It
/// cannot be widened freely — `the_tolerance_cannot_silently_outgrow_the_tables` fails if it ever
/// exceeds what [`Process::Printed`]'s tables can bear.
///
/// The bound is **half** the tightest table gap, not the whole gap: two entries `g` apart both
/// match a diameter between them whenever `g ≤ 2t`. `Printed`'s tightest gap is 0.10 mm, so
/// anything at or above 0.05 makes a second candidate appear on holes that have only one reading.
pub const TOL_MM: f64 = 0.04;

/// Every reading of this hole that the tables support, given how the part is made.
///
/// Empty when the diameter matches nothing — a Ø12.7 bore for a bearing is not a fastener hole, and
/// silence is the correct output rather than the nearest thread.
pub fn calls(diameter: f64, process: Process) -> Vec<Call> {
    let mut out = Vec::new();
    let table = |t: &[(f64, &[f64])], fit: Fit, out: &mut Vec<Call>| {
        for (nominal, ds) in t {
            if ds.iter().any(|d| (diameter - d).abs() <= TOL_MM) {
                out.push(Call {
                    nominal_mm: *nominal,
                    fit,
                });
            }
        }
    };
    if process == Process::Printed {
        table(CLEARANCE_PRINTED, Fit::Clearance, &mut out);
        table(HEAD_RECESS, Fit::HeadRecess, &mut out);
        table(HEATSET, Fit::HeatSet, &mut out);
        return out;
    }
    for (nominal, ds) in CLEARANCE {
        if ds.iter().any(|d| (diameter - d).abs() <= TOL_MM) {
            out.push(Call {
                nominal_mm: *nominal,
                fit: Fit::Clearance,
            });
        }
    }
    if process == Process::Machined {
        for (nominal, d) in TAP {
            if (diameter - d).abs() <= TOL_MM {
                out.push(Call {
                    nominal_mm: *nominal,
                    fit: Fit::Tapped,
                });
            }
        }
    }
    out
}

/// One hole, read.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Called {
    pub diameter: f64,
    pub depth: f64,
    pub through: bool,
    /// Every reading the tables allow. One entry is a determination; more than one is a genuine
    /// ambiguity; none is an abstention.
    pub candidates: Vec<Call>,
}

impl Called {
    pub fn resolved(&self) -> Option<&Call> {
        (self.candidates.len() == 1).then(|| &self.candidates[0])
    }
    pub fn ambiguous(&self) -> bool {
        self.candidates.len() > 1
    }
}

/// Read every hole in a part.
pub fn read(holes: &[Hole], process: Process) -> Vec<Called> {
    holes
        .iter()
        .map(|h| Called {
            diameter: h.diameter,
            depth: h.depth,
            through: matches!(h.through, Determined::Known(true)),
            candidates: calls(h.diameter, process),
        })
        .collect()
}

/// A hardware line: how many of one thing.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Need {
    pub call: Call,
    pub count: usize,
}

/// Roll unambiguous readings up into a shopping list.
///
/// **Ambiguous holes are excluded and counted separately by the caller.** Splitting a Ø6.4 hole's
/// count half into M6 screws and half into M5 inserts would produce a list that is wrong in both
/// directions; leaving it out and saying so produces one that is short and honest.
pub fn needs(called: &[Called]) -> Vec<Need> {
    let mut acc: Vec<Need> = Vec::new();
    for c in called.iter().filter_map(|c| c.resolved()) {
        match acc.iter_mut().find(|n| n.call == *c) {
            Some(n) => n.count += 1,
            None => acc.push(Need { call: *c, count: 1 }),
        }
    }
    acc.sort_by(|a, b| {
        b.count.cmp(&a.count).then(
            a.call
                .nominal_mm
                .partial_cmp(&b.call.nominal_mm)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    use Process::{Machined, Printed};

    #[test]
    fn the_commonest_hole_in_a_printed_machine_resolves_cleanly() {
        // Ø3.4 is the M3 clearance hole, and there are thousands of them in a Voron. It is also
        // within 0.1mm of the Ø3.3 M4 tap drill, so on a MACHINED part it is genuinely ambiguous —
        // and on a printed one it is not, because that thread could never have been cut.
        let printed = calls(3.4, Printed);
        assert_eq!(
            printed.len(),
            1,
            "should be unambiguous when printed: {printed:?}"
        );
        assert_eq!(
            printed[0],
            Call {
                nominal_mm: 3.0,
                fit: Fit::Clearance
            }
        );

        // Machined it is not, but the reading that competes — the Ø3.3 M4 tap drill — is 0.10mm
        // away, so at this tolerance Ø3.4 abstains toward neither and Ø3.35 abstains from both.
        assert!(
            calls(3.35, Machined).is_empty(),
            "{:?}",
            calls(3.35, Machined)
        );
    }

    #[test]
    fn the_machined_tables_are_denser_than_the_tolerance_and_say_so() {
        // Merged, the tightest machined gap is 0.05mm (Ø2.00 M1.6-clearance against Ø2.05 M2.5
        // tap drill), which is BELOW 2×TOL_MM. So a machined part cannot be read as cleanly as a
        // printed one at any tolerance a mesh can deliver, and this is that fact pinned down rather
        // than discovered later by someone trusting a single-candidate answer.
        let c = calls(2.025, Machined);
        assert!(
            c.contains(&Call {
                nominal_mm: 1.6,
                fit: Fit::Clearance
            }),
            "{c:?}"
        );
        assert!(
            c.contains(&Call {
                nominal_mm: 2.5,
                fit: Fit::Tapped
            }),
            "{c:?}"
        );
    }

    #[test]
    fn a_thread_that_could_not_be_cut_is_never_offered() {
        // The whole basis of the Printed/Machined split. Ø2.5 is the M3 tap drill; in FDM plastic
        // an M3 cut thread strips under any real load, which is why the insert exists.
        assert!(!calls(2.5, Printed).iter().any(|c| c.fit == Fit::Tapped));
        assert!(calls(2.5, Machined).iter().any(|c| c.fit == Fit::Tapped));
        // And the converse: nobody presses a heat-set insert into aluminium.
        assert!(!calls(4.0, Machined).iter().any(|c| c.fit == Fit::HeatSet));
        assert!(calls(4.0, Printed).iter().any(|c| c.fit == Fit::HeatSet));
    }

    #[test]
    fn the_m6_clearance_and_m5_insert_collision_is_kept_visible() {
        // Irreducible: both are exactly Ø6.4 and no tolerance separates them. If this ever returns
        // one candidate, somebody is about to be told to buy the wrong box of hardware.
        let c = calls(6.4, Printed);
        assert!(
            c.contains(&Call {
                nominal_mm: 6.0,
                fit: Fit::Clearance
            }),
            "{c:?}"
        );
        assert!(
            c.contains(&Call {
                nominal_mm: 5.0,
                fit: Fit::HeatSet
            }),
            "{c:?}"
        );
    }

    #[test]
    fn no_two_readings_are_closer_than_the_tolerance_without_being_the_same_number() {
        // The invariant that keeps ambiguity HONEST rather than accidental. Two entries meaning
        // different things must be either exactly equal — an irreducible collision this module
        // reports, like Ø6.4 being both an M6 clearance hole and an M5 insert — or far enough apart
        // that no diameter matches both. Anything in between manufactures a second candidate out of
        // the tolerance alone, and the failure is silent: every hole quietly gains a reading.
        let mut e: Vec<(f64, f64, Fit)> = Vec::new();
        for (n, ds) in CLEARANCE_PRINTED {
            e.extend(ds.iter().map(|d| (*d, *n, Fit::Clearance)));
        }
        for (n, ds) in HEAD_RECESS {
            e.extend(ds.iter().map(|d| (*d, *n, Fit::HeadRecess)));
        }
        for (n, ds) in HEATSET {
            e.extend(ds.iter().map(|d| (*d, *n, Fit::HeatSet)));
        }
        for (i, a) in e.iter().enumerate() {
            for b in &e[i + 1..] {
                if (a.1, a.2) == (b.1, b.2) {
                    continue;
                }
                let gap = (a.0 - b.0).abs();
                assert!(
                    !(1e-9..=2.0 * TOL_MM).contains(&gap),
                    "M{} {:?} at Ø{} and M{} {:?} at Ø{} are {gap:.2}mm apart — neither the same \
                     reading nor separable at ±{TOL_MM}",
                    a.1,
                    a.2,
                    a.0,
                    b.1,
                    b.2,
                    b.0
                );
            }
        }
    }

    #[test]
    fn a_bearing_bore_calls_for_no_fastener_at_all() {
        // Abstention. Ø12.7 is not near any table entry and the nearest thread would be a fiction.
        assert!(
            calls(12.7, Printed).is_empty(),
            "{:?}",
            calls(12.7, Printed)
        );
        assert!(calls(22.0, Printed).is_empty());
    }

    #[test]
    fn ambiguous_holes_stay_out_of_the_shopping_list() {
        let c = |d: f64| Called {
            diameter: d,
            depth: 5.0,
            through: true,
            candidates: calls(d, Printed),
        };
        let n = needs(&[c(3.4), c(3.4), c(6.4)]);
        assert_eq!(n.len(), 1, "{n:?}");
        assert_eq!(n[0].count, 2);
        assert_eq!(n[0].call.nominal_mm, 3.0);
    }
}
