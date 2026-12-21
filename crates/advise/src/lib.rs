//! Recommendations: what to change, on what evidence, and what it buys.
//!
//! Everything upstream *reports*. `worldir dfm` says a wall is thin, `worldir bench` says a stack was
//! predicted, `worldir graph` says an M3×8 holds the rails down. None of it says **do this instead**,
//! and a report that leaves the decision entirely to the reader has done the easy half of the job.
//!
//! # What makes a recommendation legitimate here
//!
//! Only two things, and both are hard requirements:
//!
//! 1. **It follows from measured geometry**, not from a style guide. Every item below is derived
//!    from L2 grip lengths and catalogue dimensions the compiler already produced.
//! 2. **It carries its own evidence and its own effect**, so it can be argued with. A
//!    recommendation nobody can check is an instruction, and this system does not give instructions.
//!
//! # Why fastener length is the first one worth making
//!
//! Because L2 measures **grip** — the thickness a bolt actually clamps — and nothing else in the
//! world does. A supplier knows an M3×8's dimensions; a drawing knows what was specified; only the
//! compiled assembly knows that a particular joint clamps 6.2 mm and therefore needs at least
//! 9.2 mm of screw. That turns two questions into arithmetic:
//!
//! * **Is this screw the wrong length?** Engagement below one diameter of thread will strip.
//! * **How few screw lengths would do?** Each joint admits a *range* of acceptable lengths, so
//!   choosing lengths is a minimum point cover over intervals — see [`minimum_cover`], which is
//!   optimal rather than a heuristic.
//!
//! The second is the one worth money. A machine specified with seven M3 lengths that three would
//! satisfy carries four extra line items through purchasing, goods-in, storage and the build
//! instructions, forever.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Severity {
    /// Will not work as drawn.
    Blocking,
    /// Works, but costs more than it needs to.
    Advisory,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Advice {
    pub kind: &'static str,
    pub severity: Severity,
    /// What the recommendation is about — a part, a family, a joint.
    pub subject: String,
    /// What to do. An imperative, because that is the point.
    pub action: String,
    /// Why we say so. Numbers, not adjectives.
    pub evidence: String,
    /// What changes if it is done.
    pub effect: String,
}

/// Minimum thread engagement, in thread diameters.
///
/// Matches `dfm::MIN_ENGAGEMENT_D`, and for the same reason: 1×D is the floor for steel into steel,
/// and material is unknown, so the most permissive threshold is applied. A joint failing here fails
/// in any material.
pub const MIN_ENGAGEMENT_D: f64 = 1.0;

/// Grips below this are not joints, mm.
///
/// L2 resolves stacks where the clamped span is a few tenths of a millimetre — a bolt grazing a
/// washer edge, or two features that overlap without bearing on each other. Feeding those into a
/// length decision drags the answer toward screws that clamp nothing.
pub const MIN_REAL_GRIP_MM: f64 = 0.5;

/// Most engagement worth having, in thread diameters, before extra length is just protrusion.
///
/// Deliberately generous. A screw into a heat-set insert must not bottom out — that is a real
/// failure and a common one — but the insert's depth is not something the IR measures, so this
/// cannot be tightened without inventing a number. It is a bound on what is *sensible*, not a
/// claim about what fits.
pub const MAX_ENGAGEMENT_D: f64 = 3.0;

/// One joint, reduced to what a length decision needs.
#[derive(Debug, Clone)]
pub struct Joint {
    /// Catalogue id of the bolt as drawn, e.g. `iso4762:M3x8`.
    pub bolt_id: String,
    /// Family part of that id, e.g. `iso4762`.
    pub family: String,
    /// Thread diameter, mm.
    pub thread_mm: f64,
    /// Length of the bolt as drawn, mm.
    pub length_mm: f64,
    /// What it clamps, mm — the number only a compiled assembly knows.
    pub grip_mm: f64,
}

impl Joint {
    /// The lengths that would work here: `[grip + 1×D, grip + 3×D]`.
    pub fn acceptable(&self) -> (f64, f64) {
        (
            self.grip_mm + MIN_ENGAGEMENT_D * self.thread_mm,
            self.grip_mm + MAX_ENGAGEMENT_D * self.thread_mm,
        )
    }
}

/// The fewest points that hit every interval.
///
/// Classic and provably optimal: sort by right endpoint and, for each interval not yet hit, take
/// the **largest** available point inside it. That point hits the current interval and as many
/// later ones as any other choice could, so no smaller set exists.
///
/// Returns the chosen points and the intervals nothing available could hit — reported rather than
/// dropped, because "no standard screw fits this joint" is the most useful thing the function can
/// discover.
pub fn minimum_cover(intervals: &[(f64, f64)], available: &[f64]) -> (Vec<f64>, Vec<(f64, f64)>) {
    let mut idx: Vec<usize> = (0..intervals.len()).collect();
    idx.sort_by(|a, b| {
        intervals[*a]
            .1
            .partial_cmp(&intervals[*b].1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut pts: Vec<f64> = available.to_vec();
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let mut chosen: Vec<f64> = Vec::new();
    let mut uncoverable: Vec<(f64, f64)> = Vec::new();
    for i in idx {
        let (lo, hi) = intervals[i];
        if chosen.iter().any(|p| *p >= lo - 1e-9 && *p <= hi + 1e-9) {
            continue;
        }
        match pts
            .iter()
            .rev()
            .find(|p| **p >= lo - 1e-9 && **p <= hi + 1e-9)
        {
            Some(p) => chosen.push(*p),
            None => uncoverable.push((lo, hi)),
        }
    }
    chosen.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (chosen, uncoverable)
}

/// Everything the joints support saying.
pub fn from_joints(joints: &[Joint], lengths_for: &dyn Fn(&str, f64) -> Vec<f64>) -> Vec<Advice> {
    let mut out = Vec::new();
    let joints: Vec<&Joint> = joints
        .iter()
        .filter(|j| j.grip_mm >= MIN_REAL_GRIP_MM)
        .collect();

    // ---- 1. Screws that cannot hold ------------------------------------------------------------
    //
    // Here the catalogue is the right set to choose from: the joint does not work as drawn, so
    // buying a length not currently stocked is exactly what is being recommended.
    for j in &joints {
        let (need, _) = j.acceptable();
        if j.length_mm + 1e-9 >= need {
            continue;
        }
        let avail = lengths_for(&j.family, j.thread_mm);
        let fix = avail.iter().copied().find(|l| *l + 1e-9 >= need);
        out.push(Advice {
            kind: "fastener-too-short",
            severity: Severity::Blocking,
            subject: j.bolt_id.clone(),
            action: match fix {
                Some(l) => format!("use {} × {:.0} mm instead", family_name(&j.family), l),
                None => format!(
                    "no catalogued {} length reaches {need:.1} mm — shorten the stack or change family",
                    family_name(&j.family)
                ),
            },
            evidence: format!(
                "clamps {:.1} mm and is {:.1} mm long, leaving {:.1} mm of thread — under the \
                 {MIN_ENGAGEMENT_D:.0}×D ({:.1} mm) floor",
                j.grip_mm,
                j.length_mm,
                j.length_mm - j.grip_mm,
                MIN_ENGAGEMENT_D * j.thread_mm
            ),
            effect: "the joint holds instead of stripping under load".to_owned(),
        });
    }

    // ---- 2. Fewer lengths, same machine ---------------------------------------------------------
    //
    // Grouped by family AND thread: an M3 and an M5 are different line items whatever their length,
    // and a cap screw does not substitute for a countersunk one.
    let mut by_size: BTreeMap<(String, String), Vec<&Joint>> = BTreeMap::new();
    for j in &joints {
        by_size
            .entry((j.family.clone(), format!("M{:.0}", j.thread_mm)))
            .or_default()
            .push(*j);
    }
    for ((family, size), js) in by_size {
        // Two covers, because there are two questions and they have different answer sets.
        //
        // "Can this joint be built at all?" is asked of the CATALOGUE — if no manufactured length
        // lands in its range, that is a blocking fact about the design. "Could we stock fewer
        // lengths?" is asked of the lengths ALREADY USED, since adding an SKU to remove two is not
        // a saving. Running one cover for both said "no catalogued ISO 7380 provides 18.6–28.6 mm"
        // when ISO 7380 provides 20 and 25 and the machine simply did not use them.
        let intervals: Vec<(f64, f64)> = js.iter().map(|j| j.acceptable()).collect();
        let catalogue = lengths_for(&family, js[0].thread_mm);
        let (_, uncoverable) = minimum_cover(&intervals, &catalogue);
        // Consolidation is computed over the joints that are ALREADY CORRECT.
        //
        // A joint whose screw is outside its own acceptable range is a defect, reported above; it
        // must not also pull the stocking decision toward a length that suits a broken joint.
        let sound: Vec<&&Joint> = js
            .iter()
            .filter(|j| {
                let (lo, hi) = j.acceptable();
                j.length_mm >= lo - 1e-9 && j.length_mm <= hi + 1e-9
            })
            .collect();
        let sound_intervals: Vec<(f64, f64)> = sound.iter().map(|j| j.acceptable()).collect();
        let sound_used: Vec<f64> = {
            let mut v: Vec<f64> = sound.iter().map(|j| j.length_mm).collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            v
        };
        // Only from lengths ALREADY USED: the catalogue's series is not a purchase list. It expands
        // ISO 888 in full, so an M3 offers 7, 9, 11 mm beside the 8, 10, 12 a shop actually sells,
        // and "stock 9 mm to drop two" adds an SKU nobody stocks to remove two that exist.
        let (chosen, _) = minimum_cover(&sound_intervals, &sound_used);
        let used = sound_used;
        let js = &sound;
        if !uncoverable.is_empty() {
            out.push(Advice {
                kind: "no-length-fits",
                severity: Severity::Blocking,
                subject: format!("{} {size}", family_name(&family)),
                action: "change the stack or the fastener family".to_owned(),
                evidence: format!(
                    "{} joint(s) need a length no catalogued {} provides, e.g. {:.1}–{:.1} mm",
                    uncoverable.len(),
                    family_name(&family),
                    uncoverable[0].0,
                    uncoverable[0].1
                ),
                effect: "removes a joint that cannot be built from standard parts".to_owned(),
            });
        }
        if used.len() >= 2 && chosen.len() < used.len() && !chosen.is_empty() {
            let fmt = |v: &[f64]| {
                v.iter()
                    .map(|l| format!("{l:.0}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            // What actually goes away: the lengths in use that the cover does not need. Listing
            // every used length as "drop" put the same number on both sides of the sentence.
            let dropped: Vec<f64> = used
                .iter()
                .copied()
                .filter(|u| !chosen.iter().any(|c| (c - u).abs() < 1e-6))
                .collect();
            out.push(Advice {
                kind: "consolidate-lengths",
                severity: Severity::Advisory,
                subject: format!("{} {size}", family_name(&family)),
                action: format!("stock {} mm — drop {} mm", fmt(&chosen), fmt(&dropped)),
                evidence: format!(
                    "{} sound joint(s) use {} distinct lengths; every grip is between {:.1} and \
                     {:.1} mm, and {} length(s) cover all of them at \
                     {MIN_ENGAGEMENT_D:.0}–{MAX_ENGAGEMENT_D:.0}×D engagement",
                    js.len(),
                    used.len(),
                    js.iter().map(|j| j.grip_mm).fold(f64::MAX, f64::min),
                    js.iter().map(|j| j.grip_mm).fold(0.0, f64::max),
                    chosen.len()
                ),
                effect: format!(
                    "{} fewer line item(s) through purchasing, goods-in, storage and the build guide",
                    dropped.len()
                ),
            });
        }
    }

    out.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.subject.cmp(&b.subject))
    });
    out
}

/// Display name of a catalogue family, as used in an [`Advice::subject`].
pub fn family_name(family: &str) -> String {
    let upper = family.to_uppercase();
    match upper.split_once(|c: char| c.is_ascii_digit()) {
        Some((alpha, _)) if !alpha.is_empty() => {
            format!("{} {}", alpha, &upper[alpha.len()..])
        }
        _ => upper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(len: f64, grip: f64) -> Joint {
        Joint {
            bolt_id: format!("iso4762:M3x{len:.0}"),
            family: "iso4762".into(),
            thread_mm: 3.0,
            length_mm: len,
            grip_mm: grip,
        }
    }
    /// The ISO 888 short lengths an M3 cap screw actually comes in.
    fn m3_lengths(_f: &str, _d: f64) -> Vec<f64> {
        vec![4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0]
    }

    #[test]
    fn the_cover_is_minimal_and_not_merely_small() {
        // Three joints whose acceptable ranges overlap pairwise but share no common point:
        // [4,6], [5,9], [8,10]. One point cannot hit all three; two can (6 and 8). A greedy that
        // took the SMALLEST point in each interval would pick 4, then 8 — also two, but on other
        // inputs it is worse, so the rightmost rule is the one that is provably optimal.
        let (chosen, none) =
            minimum_cover(&[(4.0, 6.0), (5.0, 9.0), (8.0, 10.0)], &m3_lengths("", 3.0));
        assert!(none.is_empty());
        assert_eq!(chosen.len(), 2, "{chosen:?}");
        for (lo, hi) in [(4.0, 6.0), (5.0, 9.0), (8.0, 10.0)] {
            assert!(
                chosen.iter().any(|p| *p >= lo && *p <= hi),
                "{lo}–{hi} uncovered by {chosen:?}"
            );
        }
    }

    #[test]
    fn one_length_is_reported_when_one_length_does() {
        let (chosen, _) =
            minimum_cover(&[(5.0, 9.0), (6.0, 12.0), (4.0, 8.5)], &m3_lengths("", 3.0));
        assert_eq!(chosen, vec![8.0]);
    }

    #[test]
    fn a_joint_no_standard_length_fits_is_reported_not_dropped() {
        // The most useful thing this can discover, and the easiest to lose: silently covering what
        // it can would leave a joint that cannot be built with no mention of it anywhere.
        let (chosen, none) = minimum_cover(&[(6.5, 7.5), (5.0, 9.0)], &m3_lengths("", 3.0));
        assert_eq!(none, vec![(6.5, 7.5)]);
        assert!(
            !chosen.is_empty(),
            "the coverable interval is still covered"
        );
    }

    #[test]
    fn a_screw_too_short_to_hold_is_blocking_and_names_the_replacement() {
        // grip 6.0 needs 6 + 1×3 = 9.0 mm; an M3x8 leaves 2 mm of thread on a 3 mm screw.
        let a = from_joints(&[j(8.0, 6.0)], &m3_lengths);
        assert_eq!(a.len(), 1, "{a:?}");
        assert_eq!(a[0].kind, "fastener-too-short");
        assert_eq!(a[0].severity, Severity::Blocking);
        assert!(
            a[0].action.contains("10"),
            "should name the next length up: {}",
            a[0].action
        );
        assert!(a[0].evidence.contains("6.0"), "{}", a[0].evidence);
    }

    #[test]
    fn a_screw_with_enough_thread_prompts_nothing() {
        // The abstention that keeps the output readable. An advisor that comments on every joint is
        // one nobody reads.
        assert!(from_joints(&[j(12.0, 6.0)], &m3_lengths).is_empty());
    }

    #[test]
    fn consolidation_never_invents_a_length_you_do_not_already_buy() {
        // The catalogue expands ISO 888 in full, so an M3 offers 7, 9, 11 mm — sizes no shop sells
        // a cap screw in. A recommendation to stock one of those in order to drop two real ones is
        // worse than silence, so the cover may only choose from lengths already in use.
        let joints = vec![j(8.0, 5.0), j(10.0, 6.0), j(12.0, 7.0)];
        let a = from_joints(&joints, &m3_lengths);
        let c = a
            .iter()
            .find(|x| x.kind == "consolidate-lengths")
            .expect("should consolidate");
        for phantom in ["7", "9", "11", "14"] {
            assert!(
                !c.action.contains(&format!("stock {phantom} ")),
                "invented a length: {}",
                c.action
            );
        }
        // And what it drops must be lengths that were actually in use.
        assert!(c.action.contains("drop"), "{}", c.action);
    }

    #[test]
    fn a_length_kept_is_never_also_listed_as_dropped() {
        let joints = vec![j(8.0, 4.0), j(10.0, 5.0), j(12.0, 6.0), j(16.0, 9.0)];
        let a = from_joints(&joints, &m3_lengths);
        if let Some(c) = a.iter().find(|x| x.kind == "consolidate-lengths") {
            let (keep, drop) = c.action.split_once(" — drop ").expect("both halves");
            for k in keep
                .trim_start_matches("stock ")
                .trim_end_matches(" mm")
                .split(", ")
            {
                assert!(
                    !drop.contains(k),
                    "{k} is both kept and dropped: {}",
                    c.action
                );
            }
        }
    }

    #[test]
    fn a_grip_of_almost_nothing_is_not_a_joint() {
        // L2 resolves stacks clamping a few tenths of a millimetre. Letting those vote drags the
        // recommendation toward screws that hold nothing.
        let a = from_joints(&[j(8.0, 0.1), j(8.0, 0.2)], &m3_lengths);
        assert!(a.is_empty(), "{a:?}");
    }

    #[test]
    fn consolidation_only_fires_when_it_actually_removes_a_line_item() {
        // Four lengths for four joints whose ranges all contain 12 mm.
        let joints = vec![j(8.0, 5.0), j(10.0, 6.0), j(12.0, 7.0), j(16.0, 8.0)];
        let a = from_joints(&joints, &m3_lengths);
        let c = a
            .iter()
            .find(|x| x.kind == "consolidate-lengths")
            .expect("should consolidate");
        assert!(c.action.contains("stock"), "{}", c.action);
        assert!(c.effect.contains("fewer line item"), "{}", c.effect);

        // And when the lengths are already minimal, it stays quiet.
        let tight = vec![j(8.0, 4.0), j(30.0, 25.0)];
        assert!(
            !from_joints(&tight, &m3_lengths)
                .iter()
                .any(|x| x.kind == "consolidate-lengths"),
            "two genuinely different grips cannot share one length"
        );
    }

    #[test]
    fn a_single_length_is_never_consolidated_with_itself() {
        let a = from_joints(&[j(12.0, 6.0), j(12.0, 7.0)], &m3_lengths);
        assert!(!a.iter().any(|x| x.kind == "consolidate-lengths"));
    }
}
