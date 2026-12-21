//! Corpus-derived catalogue entries — `Method::LabelVote` from `docs/ir.md`.
//!
//! The standards families (ISO 4762, ISO 15, …) cover screws, nuts, washers and bearings. They do
//! not cover drop-in T-nuts, heat-set inserts, shims, linear-rail carriages or GT2 pulleys — which
//! on Voron 2.4 is 400-odd instances, every one of them excluded from scoring and a large share of
//! the remaining false positives.
//!
//! Hard-coding dimensions for those would mean **inventing precision**: T-nut and insert geometry
//! varies by vendor, and a wrong table is worse than no table because it produces confident wrong
//! answers instead of honest exclusions.
//!
//! The corpus already contains the answer. Thousands of engineers labelled these parts, and the
//! geometry beside each label is exact. So: cluster labelled parts by canonical shape hash, take
//! the label they agree on, and record the **measured** dimensions as a catalogue entry.
//!
//! # The leakage rule
//!
//! A corpus catalogue harvested from an assembly is that assembly's answer key. Scoring against it
//! would be circular and meaningless.
//!
//! So a harvested catalogue is only ever applied to a **different** assembly. Harvest Trident,
//! score Voron; harvest Voron, score Trident. That is not a workaround — it is the mechanism the
//! global parts graph runs on at scale, tested at n=2.

use crate::{Measured, PartKind};
use std::collections::BTreeMap;

/// A part identity learned from labels rather than from a standard.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CorpusEntry {
    /// `corpus:M3 Threaded Insert`
    pub id: String,
    /// The label the copies agreed on.
    pub label: String,
    /// Corpus source the entry was harvested from. Scoring against this same source is leakage.
    pub source: String,
    /// Distinct shapes that carried this label.
    pub shapes: u32,
    /// Instances backing it.
    pub instances: u32,
    /// Fraction of copies of these shapes that agreed on the label.
    pub agreement: f32,
    /// Other names the same geometry carries in other sources.
    ///
    /// Discovered, not configured: when two sources' entries have near-identical fingerprints they
    /// are the same part, so their labels are synonyms. Voron machines call one component
    /// `M3 Threaded Insert` and `M3 Heat Set`; nothing but the geometry says those are one thing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Measured geometric signature.
    pub sig: Signature,
}

/// The measured dimensions an entry is recognised by.
///
/// Deliberately the same quantities the standards matcher uses, so both paths compare like with
/// like — and so a corpus entry can never claim a dimension the geometry did not supply.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Signature {
    pub shaft_diameters: Vec<f64>,
    pub bore_diameters: Vec<f64>,
    pub overall_length: Option<f64>,
    pub cross_extent: Option<f64>,
    pub min_extent: Option<f64>,
    pub n_faces: u32,
    /// Geometry fingerprint, when the harvester supplied one.
    ///
    /// The coarse fields above are a gate; this is the discriminator. Growing the catalogue from
    /// 110 to 251 entries on coarse fields alone cost nine points of precision, because a
    /// low-resolution descriptor finds a plausible-but-wrong nearest neighbour more often as the
    /// pool grows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<fingerprint::Fingerprint>,
}

impl Signature {
    pub fn of(m: &Measured) -> Signature {
        Signature {
            shaft_diameters: m.shaft_diameters.clone(),
            bore_diameters: m.bore_diameters.clone(),
            overall_length: m.overall_length,
            cross_extent: m.cross_extent,
            min_extent: m.min_extent,
            n_faces: m.n_faces,
            fingerprint: None,
        }
    }

    /// Attach a fingerprint to a signature built from measurements alone.
    pub fn with_fingerprint(mut self, fp: fingerprint::Fingerprint) -> Signature {
        self.fingerprint = Some(fp);
        self
    }

    /// Distance to a measurement, or `None` if they are not the same kind of thing.
    ///
    /// Face count is a **gate**, not a score term: two parts with materially different topology are
    /// not the same part however close their bounding boxes happen to be. That single condition
    /// removes most of the accidental matches a pure-dimension comparison would make.
    /// Distance including fingerprint agreement, when both sides carry one.
    ///
    /// The coarse fields still gate — they are cheap and reject most candidates outright — but the
    /// fingerprint dominates the ranking among survivors, which is what lets the catalogue grow
    /// without collisions growing faster.
    pub fn distance_fp(
        &self,
        m: &Measured,
        probe: Option<&fingerprint::Fingerprint>,
    ) -> Option<f64> {
        let coarse = self.distance(m)?;
        match (&self.fingerprint, probe) {
            (Some(a), Some(b)) => {
                let d = a.distance(b);
                if d > FINGERPRINT_MAX {
                    return None;
                }
                Some(coarse * 0.25 + d / FINGERPRINT_MAX)
            }
            // One side has no fingerprint: fall back to coarse rather than refusing, so an older
            // catalogue keeps working.
            _ => Some(coarse),
        }
    }

    pub fn distance(&self, m: &Measured) -> Option<f64> {
        let lo = self.n_faces.min(m.n_faces) as f64;
        let hi = self.n_faces.max(m.n_faces) as f64;
        if hi > 0.0 && lo / hi < FACE_COUNT_MIN_RATIO {
            return None;
        }

        let mut d = 0.0;
        let mut terms = 0.0;
        for (a, b) in [
            (self.overall_length, m.overall_length),
            (self.cross_extent, m.cross_extent),
            (self.min_extent, m.min_extent),
        ] {
            match (a, b) {
                (Some(x), Some(y)) => {
                    let e = (x - y).abs();
                    if e > EXTENT_TOL {
                        return None;
                    }
                    d += e / EXTENT_TOL;
                    terms += 1.0;
                }
                (None, None) => {}
                // One side measured it and the other did not: not comparable.
                _ => return None,
            }
        }
        d += set_distance(&self.shaft_diameters, &m.shaft_diameters)?;
        d += set_distance(&self.bore_diameters, &m.bore_diameters)?;
        terms += 2.0;
        Some(if terms > 0.0 { d / terms } else { d })
    }
}

/// Extent agreement band, mm.
const EXTENT_TOL: f64 = 0.40;
/// Diameter agreement band, mm.
const DIAMETER_TOL: f64 = 0.20;
/// Smaller face count over larger. Below this the two are not the same part.
const FACE_COUNT_MIN_RATIO: f64 = 0.8;
/// Maximum cosine distance between fingerprints for two parts to be the same.
pub const FINGERPRINT_MAX: f64 = 0.06;

/// Fingerprint distance below which two differently-named entries are taken to be one part.
///
/// Much tighter than [`FINGERPRINT_MAX`]: claiming two *names* mean the same thing is a stronger
/// assertion than ranking a candidate, and a wrong synonym silently merges two real parts.
pub const SYNONYM_MAX: f64 = 0.005;

/// Deterministic label normalisation — case, separators and spacing.
///
/// Rules run **before** any semantic layer (`docs/ir.md`): `M3_Washer` and
/// `M3 Washer` differing by an underscore is a syntactic accident, not a judgement call, and
/// resolving it here keeps the model's job small and its errors legible.
pub use eir::label::normalise as normalise_label;

/// Compare two diameter sets. Every diameter on each side must have a partner on the other.
fn set_distance(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != b.len() {
        return None;
    }
    let mut total = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        let e = (x - y).abs();
        if e > DIAMETER_TOL {
            return None;
        }
        total += e / DIAMETER_TOL;
    }
    Some(if a.is_empty() {
        0.0
    } else {
        total / a.len() as f64
    })
}

/// A harvested catalogue.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CorpusCatalog {
    pub source: String,
    pub entries: Vec<CorpusEntry>,
}

/// One labelled shape, as harvested from a compile.
pub struct Observation {
    pub label: String,
    /// Geometry fingerprint, if the harvester computed one.
    pub fingerprint: Option<fingerprint::Fingerprint>,
    /// Canonical shape hash, as 32 hex chars. Observations sharing one are the SAME PART and are
    /// merged before anything is counted.
    pub shape: String,
    pub instances: u32,
    pub measured: Measured,
}

/// Minimum instances behind an entry. One occurrence of one shape is an anecdote.
pub const MIN_INSTANCES: u32 = 2;

impl CorpusCatalog {
    /// Build from labelled observations.
    ///
    /// Shapes are grouped by their agreed label; a label backed by too few instances is dropped
    /// rather than admitted on weak evidence. The representative signature is the one from the
    /// most-instanced shape, since that is the variant the assembly actually uses.
    pub fn harvest(
        source: &str,
        observations: Vec<Observation>,
        skip: &dyn Fn(&str) -> bool,
    ) -> CorpusCatalog {
        // MERGE BY CANONICAL SHAPE FIRST. An exporter that emits one PRODUCT per occurrence gives
        // eighteen separate part definitions for eighteen copies of one carriage; counting those as
        // eighteen distinct "shapes" makes a perfectly concentrated label look 6% concentrated and
        // filters it out. Canonical shape identity is the whole point of the hash — use it here.
        let mut merged: BTreeMap<(String, String), Observation> = BTreeMap::new();
        for o in observations {
            if skip(&o.label) {
                continue;
            }
            merged
                .entry((o.label.clone(), o.shape.clone()))
                .and_modify(|e| e.instances += o.instances)
                .or_insert(o);
        }

        let mut by_label: BTreeMap<String, Vec<Observation>> = BTreeMap::new();
        for (_, o) in merged {
            by_label.entry(o.label.clone()).or_default().push(o);
        }

        let mut entries = Vec::new();
        for (label, mut group) in by_label {
            let instances: u32 = group.iter().map(|o| o.instances).sum();
            if instances < MIN_INSTANCES {
                continue;
            }
            group.sort_by_key(|a| std::cmp::Reverse(a.instances));
            let best = &group[0];
            entries.push(CorpusEntry {
                id: format!("corpus:{label}"),
                label: label.clone(),
                source: source.to_owned(),
                shapes: group.len() as u32,
                instances,
                // Every shape in the group carried this label, so agreement within the group is
                // total by construction. The number that matters is how *concentrated* it is: a
                // label spread thinly over many distinct shapes is weak evidence of one part.
                agreement: best.instances as f32 / instances as f32,
                aliases: Vec::new(),
                sig: match best.fingerprint.clone() {
                    Some(fp) => Signature::of(&best.measured).with_fingerprint(fp),
                    None => Signature::of(&best.measured),
                },
            });
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        CorpusCatalog {
            source: source.to_owned(),
            entries,
        }
    }

    /// Best corpus match for a measurement, with its distance.
    pub fn best(&self, m: &Measured) -> Option<(&CorpusEntry, f64)> {
        self.best_fp(m, None)
    }

    /// Best match, using fingerprint agreement where available.
    pub fn best_fp(
        &self,
        m: &Measured,
        probe: Option<&fingerprint::Fingerprint>,
    ) -> Option<(&CorpusEntry, f64)> {
        let mut best: Option<(&CorpusEntry, f64)> = None;
        for e in &self.entries {
            let Some(d) = e.sig.distance_fp(m, probe) else {
                continue;
            };
            if best.as_ref().is_none_or(|(_, bd)| d < *bd) {
                best = Some((e, d));
            }
        }
        best
    }

    /// Fold another source's catalogue in.
    ///
    /// The point of a parts graph is that sources accumulate: a part learned once should be
    /// recognisable everywhere. When two sources describe the same label the better-evidenced entry
    /// wins — more instances behind it, then higher concentration — and instance counts add, so a
    /// part seen on three machines is stronger evidence than one seen on one.
    ///
    /// `source` becomes a comma-joined list, which is what the leakage guard checks: a merged
    /// catalogue containing the target's own harvest is still that target's answer key.
    pub fn merge(&mut self, other: CorpusCatalog) {
        let mut sources: Vec<String> = self
            .source
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        for s in other.source.split(',').filter(|s| !s.is_empty()) {
            if !sources.iter().any(|x| x == s) {
                sources.push(s.to_owned());
            }
        }

        let mut by_label: BTreeMap<String, CorpusEntry> = BTreeMap::new();
        for e in self.entries.drain(..).chain(other.entries) {
            match by_label.get_mut(&e.label) {
                None => {
                    by_label.insert(e.label.clone(), e);
                }
                Some(existing) => {
                    let better = (e.instances, (e.agreement * 1000.0) as u32)
                        > (existing.instances, (existing.agreement * 1000.0) as u32);
                    let total = existing.instances + e.instances;
                    let shapes = existing.shapes.max(e.shapes);
                    if better {
                        *existing = e;
                    }
                    existing.instances = total;
                    existing.shapes = shapes;
                }
            }
        }
        self.source = sources.join(",");
        let mut entries: Vec<CorpusEntry> = by_label.into_values().collect();
        entries.sort_by(|a, b| a.id.cmp(&b.id));

        // SYNONYM DISCOVERY. Two entries whose fingerprints are all but identical describe the same
        // physical part under different names. Merging sources without this counted every such pair
        // as an error: scoring Voron 2.4 against a three-machine catalogue produced 87 "wrong"
        // answers that were all `M3 Threaded Insert` matched to `M3 Heat Set` — the same insert,
        // named differently by two teams.
        //
        // Geometry is what unifies the naming, which is the parts-graph claim in miniature.
        let mut alias_of: Vec<Vec<String>> = vec![Vec::new(); entries.len()];
        for i in 0..entries.len() {
            for j in (i + 1)..entries.len() {
                let (Some(a), Some(b)) = (&entries[i].sig.fingerprint, &entries[j].sig.fingerprint)
                else {
                    continue;
                };
                // Fingerprint agreement alone is NOT enough to call two names one part. Measured:
                // `2020 Drop-in T-nut, M3` and `... M5` have all but identical fingerprints,
                // because their bodies are the same and only the bore differs — and a 16-bin log
                // histogram over four decades cannot separate a Ø3.2 bore from a Ø5.2 one in a
                // 10 mm part.
                //
                // Declaring two *names* to be one part is a strong assertion whose failure mode is
                // silently merging two real parts, so exact measured dimensions must agree too.
                // They are stronger evidence than any histogram.
                if a.distance(b) <= SYNONYM_MAX
                    && dimensions_agree(&entries[i].sig, &entries[j].sig)
                {
                    let (li, lj) = (entries[i].label.clone(), entries[j].label.clone());
                    alias_of[i].push(lj);
                    alias_of[j].push(li);
                }
            }
        }
        for (e, mut al) in entries.iter_mut().zip(alias_of) {
            al.sort();
            al.dedup();
            e.aliases = al;
        }
        self.entries = entries;
    }

    /// Does this entry answer to `label`, by its own name or a discovered synonym?
    pub fn entry_matches(e: &CorpusEntry, label: &str) -> bool {
        normalise_label(&e.label) == normalise_label(label)
            || e.aliases
                .iter()
                .any(|a| normalise_label(a) == normalise_label(label))
    }

    /// Sources this catalogue draws on.
    pub fn sources(&self) -> Vec<&str> {
        self.source.split(',').filter(|s| !s.is_empty()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Do two signatures agree on every exactly-measured dimension?
///
/// The gate on synonym discovery: a histogram can blur a Ø3.2 bore into a Ø5.2 one, but the
/// measured diameters cannot.
fn dimensions_agree(a: &Signature, b: &Signature) -> bool {
    let same_set = |x: &[f64], y: &[f64]| {
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| (p - q).abs() <= DIAMETER_TOL)
    };
    let same_opt = |x: Option<f64>, y: Option<f64>| match (x, y) {
        (Some(p), Some(q)) => (p - q).abs() <= EXTENT_TOL,
        (None, None) => true,
        _ => false,
    };
    same_set(&a.shaft_diameters, &b.shaft_diameters)
        && same_set(&a.bore_diameters, &b.bore_diameters)
        && same_opt(a.overall_length, b.overall_length)
        && same_opt(a.cross_extent, b.cross_extent)
        && same_opt(a.min_extent, b.min_extent)
}

/// Should this label be left to the standards catalogue?
///
/// Anything the standards path already resolves is not worth learning from the corpus — the ISO
/// dimensions are exact and a harvested approximation would only add noise and ambiguity.
pub fn covered_by_standards(label: &str, resolves: &dyn Fn(&str) -> bool) -> bool {
    resolves(label)
}

/// Corpus entries carry no `PartKind`; they are whatever the label says they are.
pub fn kind_of(_e: &CorpusEntry) -> Option<PartKind> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measured(shafts: &[f64], bores: &[f64], l: f64, c: f64, mn: f64, faces: u32) -> Measured {
        Measured {
            cylinder_diameters: shafts.iter().chain(bores).copied().collect(),
            shaft_diameters: shafts.to_vec(),
            bore_diameters: bores.to_vec(),
            overall_length: Some(l),
            cross_extent: Some(c),
            min_extent: Some(mn),
            max_cone_radius: None,
            head_height: None,
            n_faces: faces,
        }
    }

    fn obs(label: &str, n: u32, m: Measured) -> Observation {
        // Distinct shapes by construction, so each call is its own canonical part.
        let shape = format!("{label}-{n}-{:?}", m.overall_length);
        Observation {
            label: label.into(),
            shape,
            instances: n,
            measured: m,
            fingerprint: None,
        }
    }

    fn obs_shape(label: &str, shape: &str, n: u32, m: Measured) -> Observation {
        Observation {
            label: label.into(),
            shape: shape.into(),
            instances: n,
            measured: m,
            fingerprint: None,
        }
    }

    fn never(_: &str) -> bool {
        false
    }

    #[test]
    fn harvests_a_label_backed_by_enough_instances() {
        let c = CorpusCatalog::harvest(
            "voron-2",
            vec![obs(
                "M3 Threaded Insert",
                89,
                measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 12),
            )],
            &never,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c.entries[0].id, "corpus:M3 Threaded Insert");
        assert_eq!(c.entries[0].instances, 89);
        assert_eq!(c.entries[0].source, "voron-2");
    }

    #[test]
    fn drops_a_label_backed_by_one_instance() {
        // One occurrence of one shape is an anecdote, not a catalogue entry.
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs(
                "One Off Bracket",
                1,
                measured(&[], &[], 10.0, 5.0, 2.0, 8),
            )],
            &never,
        );
        assert!(c.is_empty());
    }

    #[test]
    fn matches_the_same_part_in_another_assembly() {
        // The whole point: a T-nut learned from one machine identified on another.
        let c = CorpusCatalog::harvest(
            "trident",
            vec![obs(
                "2020 Drop-in T-nut, M5",
                68,
                measured(&[], &[5.2], 10.0, 6.0, 5.0, 14),
            )],
            &never,
        );
        // Same part, sub-tolerance modelling differences.
        let probe = measured(&[], &[5.25], 10.05, 6.02, 5.0, 14);
        let (e, d) = c.best(&probe).expect("a match");
        assert_eq!(e.label, "2020 Drop-in T-nut, M5");
        assert!(d < 1.0, "distance {d} should be small for the same part");
    }

    #[test]
    fn a_different_part_does_not_match() {
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs("T-nut", 10, measured(&[], &[5.2], 10.0, 6.0, 5.0, 14))],
            &never,
        );
        // Wrong size entirely.
        assert!(c
            .best(&measured(&[], &[3.2], 40.0, 20.0, 12.0, 14))
            .is_none());
    }

    #[test]
    fn face_count_gates_the_match() {
        // Two parts with materially different topology are not the same part, however close their
        // bounding boxes are. This gate removes most accidental dimensional coincidences.
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs(
                "Insert",
                10,
                measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 12),
            )],
            &never,
        );
        let same_box_different_topology = measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 90);
        assert!(c.best(&same_box_different_topology).is_none());
    }

    #[test]
    fn a_missing_dimension_on_one_side_is_not_comparable() {
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs("X", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 10))],
            &never,
        );
        let mut probe = measured(&[], &[5.0], 10.0, 6.0, 5.0, 10);
        probe.min_extent = None;
        assert!(c.best(&probe).is_none());
    }

    #[test]
    fn differing_diameter_counts_do_not_match() {
        // A part with two bores is not the same as one with a single bore.
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs("X", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 10))],
            &never,
        );
        assert!(c
            .best(&measured(&[], &[5.0, 8.0], 10.0, 6.0, 5.0, 10))
            .is_none());
    }

    #[test]
    fn labels_covered_by_standards_are_skipped() {
        // ISO dimensions are exact; a harvested approximation would only add noise.
        let skip = |l: &str| l.contains("SHCS");
        let c = CorpusCatalog::harvest(
            "s",
            vec![
                obs(
                    "M3x8 SHCS",
                    138,
                    measured(&[3.0], &[1.8], 11.0, 5.5, 5.5, 21),
                ),
                obs(
                    "M3 Threaded Insert",
                    89,
                    measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 12),
                ),
            ],
            &skip,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c.entries[0].label, "M3 Threaded Insert");
    }

    #[test]
    fn copies_of_one_shape_merge_before_being_counted() {
        // Regression: an exporter emitting one PRODUCT per occurrence gave eighteen part
        // definitions for eighteen copies of one carriage. Counting those as eighteen distinct
        // shapes made a perfectly concentrated label read 6% concentrated, and the trust gate
        // filtered it out.
        let m = measured(&[], &[5.0], 10.0, 6.0, 5.0, 12);
        let c = CorpusCatalog::harvest(
            "s",
            (0..18)
                .map(|_| obs_shape("Carriage", "same-hash", 1, m.clone()))
                .collect(),
            &never,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(
            c.entries[0].shapes, 1,
            "eighteen copies of one shape are one shape"
        );
        assert_eq!(c.entries[0].instances, 18);
        assert_eq!(
            c.entries[0].agreement, 1.0,
            "and the label is perfectly concentrated"
        );
    }

    #[test]
    fn agreement_reflects_how_concentrated_a_label_is() {
        // One dominant shape is strong evidence; a label spread over many shapes is weak.
        let c = CorpusCatalog::harvest(
            "s",
            vec![
                obs_shape("Spread", "a", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 10)),
                obs_shape("Spread", "b", 5, measured(&[], &[9.0], 20.0, 8.0, 6.0, 12)),
            ],
            &never,
        );
        assert_eq!(c.entries[0].shapes, 2);
        assert!((c.entries[0].agreement - 0.5).abs() < 1e-6);
    }

    #[test]
    fn harvesting_is_deterministic() {
        let build = || {
            CorpusCatalog::harvest(
                "s",
                vec![
                    obs("B", 4, measured(&[], &[5.0], 10.0, 6.0, 5.0, 10)),
                    obs("A", 6, measured(&[3.0], &[], 8.0, 3.0, 3.0, 9)),
                ],
                &never,
            )
        };
        let ids = |c: &CorpusCatalog| c.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&build()), ids(&build()));
        assert_eq!(ids(&build()), vec!["corpus:A", "corpus:B"]);
    }

    #[test]
    fn merging_accumulates_evidence_across_sources() {
        // The parts-graph property: a part seen on several machines is stronger evidence.
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![obs_shape(
                "T-nut",
                "h",
                10,
                measured(&[], &[5.2], 10.0, 6.0, 5.0, 14),
            )],
            &never,
        );
        let b = CorpusCatalog::harvest(
            "m2",
            vec![obs_shape(
                "T-nut",
                "h",
                30,
                measured(&[], &[5.2], 10.0, 6.0, 5.0, 14),
            )],
            &never,
        );
        a.merge(b);
        assert_eq!(a.len(), 1);
        assert_eq!(a.entries[0].instances, 40, "instance counts add");
        assert_eq!(a.sources(), vec!["m1", "m2"]);
    }

    #[test]
    fn merging_keeps_the_better_evidenced_signature() {
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![obs_shape(
                "X",
                "a",
                3,
                measured(&[], &[5.0], 10.0, 6.0, 5.0, 14),
            )],
            &never,
        );
        let b = CorpusCatalog::harvest(
            "m2",
            vec![obs_shape(
                "X",
                "b",
                30,
                measured(&[], &[9.0], 20.0, 8.0, 6.0, 14),
            )],
            &never,
        );
        a.merge(b);
        assert_eq!(
            a.entries[0].sig.bore_diameters,
            vec![9.0],
            "the 30-instance description wins"
        );
    }

    #[test]
    fn merging_unions_distinct_labels() {
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![obs("A", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 14))],
            &never,
        );
        let b = CorpusCatalog::harvest(
            "m2",
            vec![obs("B", 5, measured(&[], &[9.0], 20.0, 8.0, 6.0, 14))],
            &never,
        );
        a.merge(b);
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn a_merged_source_list_names_every_contributor() {
        // The leakage guard checks against this: a merged catalogue containing the target's own
        // harvest is still that target's answer key.
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![obs("A", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 14))],
            &never,
        );
        a.merge(CorpusCatalog::harvest(
            "m2",
            vec![obs("B", 5, measured(&[], &[9.0], 20.0, 8.0, 6.0, 14))],
            &never,
        ));
        a.merge(CorpusCatalog::harvest(
            "m3",
            vec![obs("C", 5, measured(&[], &[7.0], 15.0, 7.0, 5.0, 14))],
            &never,
        ));
        assert_eq!(a.sources(), vec!["m1", "m2", "m3"]);
    }

    #[test]
    fn label_normalisation_absorbs_separators_and_case() {
        // `M3 Washer` vs `M3_Washer` cost three wrong answers before this existed.
        assert_eq!(normalise_label("M3_Washer"), normalise_label("M3 Washer"));
        assert_eq!(
            normalise_label("2020 Drop-in  T-nut, M5"),
            "2020 drop in t nut, m5"
        );
        assert_ne!(normalise_label("M3x8 SHCS"), normalise_label("M3x10 SHCS"));
    }

    fn with_fp(label: &str, shape: &str, n: u32, m: Measured, fp: Vec<i8>) -> Observation {
        Observation {
            label: label.into(),
            shape: shape.into(),
            instances: n,
            measured: m,
            fingerprint: Some(fingerprint::Fingerprint(fp)),
        }
    }

    #[test]
    fn merging_discovers_synonyms_from_geometry() {
        // The finding this exists for: two teams naming one insert differently. Nothing but the
        // geometry says they are the same thing.
        let m = measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 12);
        let fp = vec![100i8, 50, 25, 12];
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![with_fp(
                "M3 Threaded Insert",
                "h1",
                89,
                m.clone(),
                fp.clone(),
            )],
            &never,
        );
        let b = CorpusCatalog::harvest("m2", vec![with_fp("M3 Heat Set", "h2", 96, m, fp)], &never);
        a.merge(b);

        assert_eq!(
            a.len(),
            2,
            "both names are kept; neither is silently discarded"
        );
        let e = a.entries.iter().find(|e| e.label == "M3 Heat Set").unwrap();
        assert!(e.aliases.contains(&"M3 Threaded Insert".to_string()));
        assert!(
            CorpusCatalog::entry_matches(e, "M3 Threaded Insert"),
            "and it answers to the synonym"
        );
        assert!(
            CorpusCatalog::entry_matches(e, "m3_threaded_insert"),
            "normalised too"
        );
    }

    #[test]
    fn parts_differing_only_in_bore_do_not_become_synonyms() {
        // Regression. `2020 Drop-in T-nut, M3` and `... M5` share a body and differ only in bore,
        // so their fingerprints are all but identical — a histogram cannot separate a Ø3.2 bore
        // from a Ø5.2 one in a 10mm part. Exact dimensions can, and must.
        let fp = vec![100i8, 50, 25, 12];
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![with_fp(
                "T-nut M3",
                "h1",
                58,
                measured(&[], &[3.2], 10.0, 6.0, 5.0, 14),
                fp.clone(),
            )],
            &never,
        );
        a.merge(CorpusCatalog::harvest(
            "m2",
            vec![with_fp(
                "T-nut M5",
                "h2",
                68,
                measured(&[], &[5.2], 10.0, 6.0, 5.0, 14),
                fp,
            )],
            &never,
        ));
        assert!(
            a.entries.iter().all(|e| e.aliases.is_empty()),
            "different bores are different parts, however alike their fingerprints"
        );
    }

    #[test]
    fn genuinely_different_parts_do_not_become_synonyms() {
        let mut a = CorpusCatalog::harvest(
            "m1",
            vec![with_fp(
                "Insert",
                "h1",
                10,
                measured(&[4.6], &[2.5], 5.7, 4.6, 4.6, 12),
                vec![127i8, 0, 0, 0],
            )],
            &never,
        );
        a.merge(CorpusCatalog::harvest(
            "m2",
            vec![with_fp(
                "T-nut",
                "h2",
                10,
                measured(&[], &[5.2], 10.0, 6.0, 5.0, 14),
                vec![0i8, 127, 0, 0],
            )],
            &never,
        ));
        assert!(a.entries.iter().all(|e| e.aliases.is_empty()));
    }

    #[test]
    fn round_trips_through_json() {
        let c = CorpusCatalog::harvest(
            "s",
            vec![obs("X", 5, measured(&[], &[5.0], 10.0, 6.0, 5.0, 10))],
            &never,
        );
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(
            serde_json::from_str::<CorpusCatalog>(&s).unwrap().entries,
            c.entries
        );
    }
}
