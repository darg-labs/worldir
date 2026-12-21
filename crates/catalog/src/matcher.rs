//! The deterministic dimensional matcher.
//!
//! Runs before any agent, and is the baseline agents must beat. It returns **per-dimension
//! residuals rather than a verdict** (`docs/mcp.md`) so a downstream consumer — or a
//! reviewer — can see exactly why a candidate ranked where it did.
//!
//! # What it matches on, and why
//!
//! Measured against a real assembly, the two dimensions that are both *reliably recoverable* and
//! *discriminating* are:
//!
//! * **thread diameter**, from a cylindrical face radius. Exact: the Voron `M3x8 SHCS` carries a
//!   `CYLINDRICAL_SURFACE` of radius 1.500, straight from the file.
//! * **overall length**, from the longest bounding-box extent. The same part measures 11.00 mm =
//!   8 mm shank + 3.0 mm ISO 4762 head height.
//!
//! Head diameter is deliberately a **weak** signal. The same part's largest cylinder radius is
//! 2.585 against a catalogue `dk_max/2` of 2.75 — the modelled head is chamfered, so the radius
//! is not the catalogue diameter. Weighting it strongly would reject correct answers.

use crate::{Catalog, Entry, PartKind, NOMINAL_THREADS};

/// Geometry measured from L0/L1, in mm. Every field optional: a pass that could not determine a
/// dimension reports nothing rather than guessing.
///
/// Serialisable so a caller can keep a snapshot of a compile and answer from it later, rather than
/// compiling the STEP file again per request.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Measured {
    /// Distinct cylindrical-face diameters present on the part, ascending.
    pub cylinder_diameters: Vec<f64>,
    /// External cylinders — material inside. A thread can only ever be one of these.
    pub shaft_diameters: Vec<f64>,
    /// Internal cylinders — material outside.
    pub bore_diameters: Vec<f64>,
    /// Longest bounding-box extent — for a screw, head-to-tip.
    pub overall_length: Option<f64>,
    /// Second-longest bounding-box extent. Weak head-diameter proxy.
    pub cross_extent: Option<f64>,
    /// Smallest bounding-box extent. For a plate-like part (nut, washer) this is its thickness.
    pub min_extent: Option<f64>,
    /// Largest conical-face radius, mm.
    ///
    /// Measured but **not currently used as a discriminator**, and the reason is worth recording:
    /// the obvious use — requiring a head-sized cone for a countersunk screw — fails, because a
    /// cap screw's head chamfer and hex-socket bottom are *also* cones reaching well past 60% of
    /// the head radius. Gating on it dropped T1 size-exact from 98.5% to 57.9% by penalising the
    /// correct answer. Separating the two needs the cone's radius *range* (a countersink spans
    /// thread radius to head radius; a chamfer spans a fraction of that), which L0 does not carry
    /// yet. See docs/benchmarks.md.
    pub max_cone_radius: Option<f64>,
    /// Axial height of the head, mm — the largest-radius external cylinder's height.
    ///
    /// Derived exactly from `area / (2*pi*r)`, not estimated. This is the dimension that separates
    /// screws agreeing on overall length and head diameter: an ISO 4762 M3x8 and an ISO 1207 M3x9
    /// are both 11.00mm long and 5.5 across, and their heads are 3.0 and 2.0 tall.
    ///
    /// `None` for a countersunk screw, whose head is a cone and has no head cylinder at all —
    /// which is itself a signal, and a far more reliable one than asking whether a cone exists
    /// anywhere on the part (see `max_cone_radius`).
    pub head_height: Option<f64>,
    /// Face count, used only to break otherwise-equal ties toward simpler geometry.
    pub n_faces: u32,
}

impl Measured {
    /// Diameters that plausibly correspond to a nominal metric thread.
    ///
    /// Band is tight because CAD geometry is exact — it absorbs modelling round-off, not
    /// manufacturing tolerance.
    pub fn thread_candidates(&self) -> Vec<f64> {
        // EXTERNAL cylinders only. A thread is an external feature; a bore is not a thread, and
        // treating one as such is what let a Ø8-bore idler pulley match an M8 screw exactly.
        // Falls back to the full set when face sense is unavailable, so a caller that cannot
        // supply it degrades to the old behaviour rather than silently matching nothing.
        let source = if self.shaft_diameters.is_empty() && self.bore_diameters.is_empty() {
            &self.cylinder_diameters
        } else {
            &self.shaft_diameters
        };
        let mut out: Vec<f64> = Vec::new();
        for &d in source {
            if let Some(&n) = NOMINAL_THREADS.iter().find(|&&n| (d - n).abs() <= 0.12) {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        out
    }
}

/// A ranked catalogue candidate.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Candidate {
    pub id: String,
    pub label: String,
    pub kind: PartKind,
    /// Per-dimension deviation from the catalogue entry, mm. Signed: measured − catalogue.
    pub residuals: Vec<(&'static str, f64)>,
    /// Lower is better. Weighted sum of normalised residuals.
    pub score: f64,
}

/// Tolerance bands, mm. Outside these a candidate is not returned at all.
pub const TOL_THREAD: f64 = 0.12;
/// Overall-length band, mm.
///
/// **Must stay below the smallest gap between adjacent standard lengths**, or the band admits an
/// off-by-one-length-step error — precisely the error that matters commercially. The ISO 888 series
/// steps by 0.5 mm at the bottom (2.0, 2.5, 3.0) and by 1 mm through the common range, so this is
/// asserted by `band_is_tighter_than_adjacent_standard_lengths` rather than left to judgement.
pub const TOL_LENGTH: f64 = 0.40;

/// Outer dimension of a plate-like part. Looser than length: across-corners is a modelled
/// dimension with chamfers, not a datum.
const TOL_OUTER: f64 = 0.50;
const TOL_THICKNESS: f64 = 0.40;
/// Bearing bore and outside diameter, mm. Bearings are made to tight boundary tolerances and
/// modelled at nominal, so this can be tight — which is what makes a three-dimensional match
/// nearly unforgeable by coincidence.
const TOL_BEARING_D: f64 = 0.15;
const TOL_BEARING_W: f64 = 0.30;

/// Rank catalogue entries against measured geometry.
///
/// Returns at most `limit` candidates, best first. An empty result is a valid, meaningful answer:
/// it means nothing in the catalogue fits, which is what the caller should report rather than
/// forcing a nearest match.
pub fn search(cat: &Catalog, m: &Measured, limit: usize) -> Vec<Candidate> {
    let threads = m.thread_candidates();
    let mut out: Vec<Candidate> = Vec::new();

    // Bearings take their own path, and it is the most discriminating in the matcher: THREE
    // dimensions, two of which sit on opposite sides of the material. A bearing has a bore AND an
    // outside diameter, so before face sense existed there was no way to tell a Ø5 bore with a Ø16
    // outside from a Ø16 shaft with a Ø5 hole through it.
    for e in cat.entries.iter().filter(|e| e.kind.is_bearing()) {
        let (Some(bore), Some(width)) = (e.bore, m.min_extent) else {
            continue;
        };
        let has_bore = m
            .bore_diameters
            .iter()
            .any(|d| (d - bore).abs() <= TOL_BEARING_D);
        let has_outer = m
            .shaft_diameters
            .iter()
            .any(|d| (d - e.head_d).abs() <= TOL_BEARING_D);
        if !has_bore || !has_outer {
            continue;
        }
        let dw = width - e.head_h;
        if dw.abs() > TOL_BEARING_W {
            continue;
        }
        let db = m
            .bore_diameters
            .iter()
            .map(|d| d - bore)
            .min_by(|a, b| a.abs().partial_cmp(&b.abs()).unwrap())
            .unwrap_or(0.0);
        let do_ = m
            .shaft_diameters
            .iter()
            .map(|d| d - e.head_d)
            .min_by(|a, b| a.abs().partial_cmp(&b.abs()).unwrap())
            .unwrap_or(0.0);
        out.push(Candidate {
            id: e.id.clone(),
            label: e.label(),
            kind: e.kind,
            residuals: vec![("bore", db), ("outside_d", do_), ("width", dw)],
            score: db.abs() / TOL_BEARING_D
                + do_.abs() / TOL_BEARING_D
                + 2.0 * dw.abs() / TOL_BEARING_W,
        });
    }

    // Plate-like parts take a different path. A nut's bore is threaded, so it is modelled as a
    // helical or revolution surface rather than a plain cylinder — the thread-diameter gate used
    // for screws finds nothing and abstains on every nut in the corpus. They are matched on their
    // outer dimension and thickness instead, which geometry does expose.
    for e in cat
        .entries
        .iter()
        .filter(|e| !e.kind.has_length() && !e.kind.is_bearing())
    {
        let (Some(width), Some(thick)) = (m.overall_length, m.min_extent) else {
            continue;
        };
        let expected_w = e.kind.expected_max_extent(e.head_d);
        let dw = width - expected_w;
        let dt = thick - e.head_h;
        if dw.abs() > TOL_OUTER || dt.abs() > TOL_THICKNESS {
            continue;
        }
        out.push(Candidate {
            id: e.id.clone(),
            label: e.label(),
            kind: e.kind,
            residuals: vec![("across_corners", dw), ("thickness", dt)],
            score: dw.abs() / TOL_OUTER + 2.0 * dt.abs() / TOL_THICKNESS,
        });
    }

    if threads.is_empty() {
        out.sort_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        out.truncate(limit);
        return out;
    }

    for e in cat.entries.iter().filter(|e| e.kind.has_length()) {
        // Thread diameter is a gate, not a score term: a part whose cylinders do not include the
        // entry's thread diameter is a different size, full stop.
        let Some(&t) = threads
            .iter()
            .find(|&&t| (t - e.thread_d).abs() <= TOL_THREAD)
        else {
            continue;
        };

        let mut residuals = vec![("thread_d", t - e.thread_d)];
        let mut score = (t - e.thread_d).abs() / TOL_THREAD;

        // Length is the discriminating dimension once the size is fixed.
        let Some(meas_len) = m.overall_length else {
            continue;
        };
        let dl = meas_len - e.overall_length();
        if dl.abs() > TOL_LENGTH {
            continue;
        }
        residuals.push(("overall_length", dl));
        score += 4.0 * dl.abs() / TOL_LENGTH;

        // HEAD FORM. A cap head is a cylinder and a button or countersunk head is not, and the
        // measured separation is enormous — 0.89 of the catalogue head height against 0.11–0.14.
        // Gating on it costs nothing when it agrees and is decisive when it does not.
        //
        // Applied only where both sides make a claim: kinds whose head form has not been measured
        // return `None` from `head_is_cylindrical` and are not judged on it. Silence is not
        // evidence.
        if let (Some(hh), Some((lo, hi))) = (m.head_height, e.kind.head_form_ratio()) {
            let ratio = hh / e.head_h.max(1e-6);
            if ratio < lo || ratio > hi {
                continue;
            }
            residuals.push(("head_form", ratio));
        }

        // Head diameter: recorded for auditability, weighted lightly. See the module note on why
        // a modelled head radius does not equal the catalogue diameter.
        //
        // Compared against `expected_max_extent`, not the raw catalogue figure. A hexagon head's
        // table gives ACROSS FLATS while a bounding box measures ACROSS CORNERS — the same
        // distinction `Entry::expected_max_extent` was written for and which this call site did
        // not use. It cost nothing while every loaded family had a round head; adding ISO 4017
        // made an M3 hex bolt's head read as Ø5.5 instead of Ø6.35, identical to an M3 cap screw,
        // and 152 Voron cap screws were mis-identified as hex bolts of the next length up.
        if let Some(cross) = m.cross_extent {
            let expected = e.kind.expected_max_extent(e.head_d);
            let dh = cross - expected;
            residuals.push(("head_d", dh));
            score += 0.15 * (dh.abs() / expected.max(1.0)).min(1.0);
        }

        out.push(Candidate {
            id: e.id.clone(),
            label: e.label(),
            kind: e.kind,
            residuals,
            score,
        });
    }

    // Deterministic ordering: score, then id, so equal-scoring candidates never reorder between
    // runs. Replayability depends on this.
    out.sort_by(|a, b| {
        a.score
            .partial_cmp(&b.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.id.cmp(&b.id))
    });
    out.truncate(limit);
    out
}

/// Candidates the measured geometry **cannot** separate.
///
/// The compiler's job is to be deterministic, not to be certain. When two catalogue entries agree
/// on every dimension that was measured, picking one is not a decision — it is a coin toss wearing
/// a sort order. That is precisely how ISO 1207 and DIN 934 stole 168 correct answers: the tie
/// fell to alphabetical id and nobody was told a tie had occurred.
///
/// So ambiguity is **reported**, not resolved. This is the boundary the whole architecture is built
/// on: L0–L3 state what is measured, and what cannot be settled from measurement is handed to an
/// agent as a typed question with the evidence attached.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Ambiguity {
    /// Tied candidates, best-scoring first.
    pub candidates: Vec<Candidate>,
    /// Dimensions on which every candidate fits **equally well** — the residuals are identical.
    ///
    /// Not the same as the candidates agreeing on a dimension, and the difference is the most
    /// useful thing here. A part with both a Ø5 and a Ø8 cylinder matches an M5 entry against one
    /// and an M8 entry against the other, and *both* score a zero thread residual. The part
    /// offered each candidate the measurement that suited it.
    ///
    /// So this names evidence an agent should not bother re-deriving: it cannot discriminate, and
    /// where the catalogue values below differ it is because the part is multi-diameter, not
    /// because the entries are alike.
    pub fits_equally_on: Vec<&'static str>,
    /// What **would** settle it: catalogue dimensions that differ across the candidates.
    ///
    /// The actionable half. A tie on length and thread where the head heights are 3.0 and 2.0 is a
    /// question with an answer; the answer just is not in what was measured.
    pub would_separate: Vec<Discriminator>,
}

/// A catalogue dimension that differs across tied candidates.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Discriminator {
    pub dimension: &'static str,
    /// `(candidate id, catalogue value)`.
    pub values: Vec<(String, f64)>,
    /// Whether the compiler measured this dimension for the part in hand.
    ///
    /// `true` means the measurement exists and still did not separate them — a harder case, and
    /// one worth knowing about, because it means the tolerance band is too loose rather than the
    /// evidence being absent.
    pub measured: bool,
    /// What the part actually measures on this dimension, when it was measured at all.
    ///
    /// The catalogue values alone cannot be acted on. `head_h M10x85=6.20 M20x85=10.16` reads as a
    /// live question; the same line with `measured 40.1` says the part is NEITHER and the honest
    /// answer is to abstain. Without this, a work queue cannot distinguish "go and check" from
    /// "stop asking".
    pub measured_value: Option<f64>,
}

/// Score gap within which two candidates count as tied.
///
/// Not zero: floating-point residuals on identical geometry differ in the last bits, and a tie
/// that only triggers on exact equality would miss the cases that actually matter.
pub const TIE_EPSILON: f64 = 1e-6;

/// Report whether the top candidates are indistinguishable, and what would separate them.
///
/// Returns `None` when the best candidate wins outright — the common case, and the one where the
/// compiler should simply answer.
pub fn ambiguity(cat: &Catalog, m: &Measured, candidates: &[Candidate]) -> Option<Ambiguity> {
    let best = candidates.first()?;
    let tied: Vec<Candidate> = candidates
        .iter()
        .take_while(|c| c.score - best.score <= TIE_EPSILON)
        .cloned()
        .collect();
    if tied.len() < 2 {
        return None;
    }

    // Dimensions every tied candidate scored identically on: measurements that were taken and did
    // not help.
    let mut fits_equally_on: Vec<&'static str> = Vec::new();
    for (name, v) in &best.residuals {
        if tied.iter().all(|c| {
            c.residuals
                .iter()
                .any(|(n, x)| n == name && (x - v).abs() <= TIE_EPSILON)
        }) {
            fits_equally_on.push(name);
        }
    }

    // Catalogue dimensions that differ. `head_h` is listed even when unmeasured — especially then,
    // because an absent measurement is the most actionable thing an agent can be told.
    let entries: Vec<&Entry> = tied.iter().filter_map(|c| cat.get(&c.id)).collect();
    let mut would_separate = Vec::new();
    for (dimension, get, measured_value) in [
        (
            "head_h",
            (|e: &Entry| e.head_h) as fn(&Entry) -> f64,
            m.head_height,
        ),
        ("head_d", |e: &Entry| e.head_d, m.cross_extent),
        (
            "overall_length",
            |e: &Entry| e.overall_length(),
            m.overall_length,
        ),
        (
            "thread_d",
            |e: &Entry| e.thread_d,
            // The SMALLEST external cylinder, not the largest. A screw's widest shaft is its head,
            // so taking the max reported a thread diameter of 84.88 mm on a part whose head is
            // 84.88 mm — the same number twice, under two dimension names.
            m.shaft_diameters
                .iter()
                .copied()
                .fold(None, |a: Option<f64>, x| {
                    Some(a.map_or(x, |b: f64| b.min(x)))
                }),
        ),
    ] {
        let measured = measured_value.is_some();
        let vals: Vec<(String, f64)> = entries.iter().map(|e| (e.id.clone(), get(e))).collect();
        let lo = vals.iter().map(|v| v.1).fold(f64::INFINITY, f64::min);
        let hi = vals.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max);
        if hi - lo > 1e-6 {
            would_separate.push(Discriminator {
                dimension,
                values: vals,
                measured,
                measured_value,
            });
        }
    }
    // A tie with nothing to separate it is two catalogue entries describing one physical part —
    // a duplicate, not an ambiguity, and a different problem entirely.
    if would_separate.is_empty() {
        return None;
    }
    Some(Ambiguity {
        candidates: tied,
        fits_equally_on,
        would_separate,
    })
}

/// Best single candidate, or `None` when nothing fits.
pub fn best(cat: &Catalog, m: &Measured) -> Option<Candidate> {
    search(cat, m, 1).into_iter().next()
}

/// Parse a corpus label into a catalogue id, for ground-truth harvesting.
///
/// Handles the forms the corpus actually uses, measured on Voron 2.4: `"M3x8 SHCS"`,
/// `"M5x16 BHCS"`, `"M3 Hex Nut"`, `"M3x10 FHCS"`, `"M3 Washer"`. Returns `None` for anything
/// unrecognised — a label that cannot be resolved is excluded from ground truth rather than
/// guessed at (`docs/adr/0007-name-stripped-eval.md`, step 2).
///
/// # National standards
///
/// The same physical screw carries a different designation in every standards body: an M4×20
/// socket head cap screw is ISO 4762, **DIN 912** and **GB/T 70.1**. Sovol labels its fasteners
/// with GB, so without this the ground truth for an entire vendor is empty — measured, T1 scored 0
/// parts on the SV06 not because the geometry failed but because no label parsed. DIN designations
/// are pervasive in European open hardware and cost nothing to add alongside.
///
/// Only equivalences that are **verified** are mapped, because a wrong one produces a confident
/// wrong answer, which is worse than an abstention. Deliberately absent:
///
/// * `GB/T 93` (spring lock washer) and `GB/T 80` (socket set screw) — no family loaded, so there
///   is nothing to resolve them against.
/// * `GB/T 96.1` — the large washer. ISO 7093 is now loaded, but GB washers are designated by
///   bare nominal diameter (`GB-T96.1-2022-3`) rather than an `M` size, which the size scanner
///   does not read. Left unmapped rather than half-mapped.
///
/// **These are equivalences, not identities.** Standards bodies differ in tolerance and sometimes
/// in a dimension; the mapping is close enough for identification and is not a substitution
/// recommendation.
pub fn parse_label(label: &str) -> Option<String> {
    let l = label.trim();
    let lower = l.to_ascii_lowercase();

    // Bearings are designated by number, not by an M-size, so they are recognised first and by a
    // different route entirely.
    if let Some(id) = crate::bearings::parse_label(l) {
        return Some(id);
    }

    // National-standard designations are checked first: they are explicit and authoritative, where
    // the descriptive text that follows is written by whoever drew the part. Measured on the SV06,
    // GB/T 70.3 is labelled "Hexagon socket head screw" — text that would resolve to the cap-screw
    // family, when the standard says countersunk.
    if let Some(gb) = national_designation(&lower) {
        // A GB label whose standard is not mapped ABSTAINS rather than falling through to the
        // descriptive text. Measured: `GB835-M3X18 Flat head knurled thumb screws` contains
        // "flat head", which the keyword path resolves to a countersunk cap screw — it is a
        // knurled thumb screw, and the resulting ground-truth label is simply wrong.
        //
        // An unmapped national standard is precisely where the free text is least trustworthy,
        // because the designation already carries the authoritative answer and whoever drew the
        // part felt free to describe it loosely. Excluding beats guessing (ADR-0007).
        return gb.map(|(fam, k)| with_size(&lower, fam, k))?;
    }

    let (family, kind) = if lower.contains("shcs") || lower.contains("socket head") {
        ("iso4762", PartKind::Shcs)
    } else if lower.contains("bhcs") || lower.contains("button head") {
        ("iso7380", PartKind::Bhcs)
    } else if lower.contains("fhcs") || lower.contains("countersunk") || lower.contains("flat head")
    {
        ("iso10642", PartKind::Fhcs)
    } else if lower.contains("hex nut") || lower.contains("hexnut") {
        ("iso4032", PartKind::HexNut)
    } else if lower.contains("washer") {
        ("iso7089", PartKind::Washer)
    } else {
        return None;
    };

    with_size(&lower, family, kind)
}

/// Recognise a national-standard designation (GB/T, DIN) and map it to a catalogue family.
///
/// * `None` — not a national-standard label; the caller falls through to descriptive keywords.
/// * `Some(None)` — a designation whose standard is unmapped. The caller must abstain.
/// * `Some(Some(..))` — a verified equivalence.
#[allow(clippy::option_option)]
fn national_designation(lower: &str) -> Option<Option<(&'static str, PartKind)>> {
    // Separators vary (`GB-T-70.1-2000`, `GB/T70.1`), so normalise before matching.
    let squashed: String = lower
        .chars()
        .filter(|c| !matches!(c, '-' | '/' | ' ' | '.'))
        .collect();
    // `gb` alone is too weak — it appears inside ordinary words. Require a digit to follow the
    // designation prefix, which every GB standard number does.
    let has_designation = |prefix: &str| {
        squashed.find(prefix).is_some_and(|i| {
            let rest = &squashed[i + prefix.len()..];
            rest.starts_with(|c: char| c.is_ascii_digit())
                // GB/T and DIN EN both interpose letters before the number.
                || rest.strip_prefix('t').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
                || rest.strip_prefix("en").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    // ISO is a designation like any other and is checked here rather than left to the keyword
    // path. `DIN EN ISO 4762 - M3 x 50` is in the corpus — found by the cross-source label vote —
    // and carries no descriptive text at all, so keywords had nothing to match and it parsed to
    // nothing. A standard number is the most authoritative thing a label can carry; it should
    // never lose to prose that is not there.
    if !has_designation("gb") && !has_designation("din") && !has_designation("iso") {
        return None;
    }
    // Longest designations first: `gbt701` is a prefix of nothing here, but `gbt70` would match
    // `gbt701` if tested first.
    // Longest designations first: `din93` is a prefix of `din933`, so testing it first would
    // route every hex bolt to the nut family.
    for (pat, fam, kind) in [
        // ISO — the catalogue's own family ids, so these are identities rather than equivalences.
        ("iso10642", "iso10642", PartKind::Fhcs),
        ("iso4762", "iso4762", PartKind::Shcs),
        ("iso7380", "iso7380", PartKind::Bhcs),
        ("iso4032", "iso4032", PartKind::HexNut),
        ("iso4035", "iso4035", PartKind::HexNut),
        ("iso7089", "iso7089", PartKind::Washer),
        ("iso7093", "iso7093", PartKind::Washer),
        ("iso4017", "iso4017", PartKind::HexBolt),
        ("iso7045", "iso7045", PartKind::PanHead),
        ("iso7040", "iso7040", PartKind::HexNut),
        // GB/T — verified against standards references before mapping.
        ("gbt701", "iso4762", PartKind::Shcs),
        ("gbt703", "iso10642", PartKind::Fhcs),
        ("gbt6170", "iso4032", PartKind::HexNut),
        ("gbt5783", "iso4017", PartKind::HexBolt),
        ("gbt971", "iso7089", PartKind::Washer),
        // DIN — verified from a single equivalence table (TR Fastenings), which also warns that
        // these are equivalences and not exact substitutes.
        ("din7991", "iso10642", PartKind::Fhcs),
        ("din7985", "iso7045", PartKind::PanHead),
        ("din9021", "iso7093", PartKind::Washer),
        ("din912", "iso4762", PartKind::Shcs),
        // Aliased to ISO 4032. The tables do differ (M5: 4.00 mm thick vs 4.70), but a nut has no
        // length term to score on and at M3 both predict 6.35 mm across corners, so loading DIN 934
        // separately produced an unbreakable tie that cost Voron 0.2 twenty nuts.
        ("din934", "iso4032", PartKind::HexNut),
        ("din933", "iso4017", PartKind::HexBolt),
        ("din6912", "din6912", PartKind::Shcs),
        ("din653", "din653", PartKind::PanHead),
        ("din125", "iso7089", PartKind::Washer),
    ] {
        if squashed.contains(pat) {
            return Some(Some((fam, kind)));
        }
    }
    Some(None)
}

/// Extract the metric size from a label and build the catalogue id.
fn with_size(lower: &str, family: &str, kind: PartKind) -> Option<String> {
    // The size token is `M3x8`, `M3 x 8`, `M3-8` or bare `M3` — but it is not always the whole
    // token. GB labels embed it: `gb-t-70.1-2000-m4x20`. So scan for the first `m` followed by a
    // digit and read from there, rather than requiring the token to start with it.
    let toks: Vec<&str> = lower.split_whitespace().collect();
    let (at, tok) = toks.iter().enumerate().find_map(|(i, t)| {
        let b = t.as_bytes();
        (0..b.len().saturating_sub(1))
            .find(|&j| b[j] == b'm' && b[j + 1].is_ascii_digit())
            .map(|j| (i, &t[j..]))
    })?;
    let tok = tok.trim_end_matches(',');
    let (d_part, mut l_part) = match tok.split_once(['x', '-']) {
        Some((d, l)) if !l.is_empty() => (d, Some(l)),
        _ => (tok.trim_end_matches(['x', '-']), None),
    };
    // The size is not always one token: `DIN EN ISO 4762 - M3 x 50` spells it across three. The
    // docstring has always claimed `M3 x 8` was handled; it was not, because only a single token
    // was ever read. Look ahead only for the exact `x <number>` continuation, so an unrelated
    // number later in the label — `M3 SHCS for 20mm rail` — is never mistaken for a length.
    if l_part.is_none() {
        match toks.get(at + 1).map(|s| s.trim_end_matches(',')) {
            Some(n) if n.starts_with('x') && n.len() > 1 => l_part = Some(&n[1..]),
            Some("x") | Some("×") => l_part = toks.get(at + 2).map(|s| s.trim_end_matches(',')),
            _ => {}
        }
    }
    let d: f64 = d_part.strip_prefix('m')?.parse().ok()?;
    let d_s = if (d - d.round()).abs() < 1e-9 {
        format!("{}", d.round() as i64)
    } else {
        format!("{d}")
    };

    if kind.has_length() {
        let l: f64 = l_part?.parse().ok()?;
        let l_s = if (l - l.round()).abs() < 1e-9 {
            format!("{}", l.round() as i64)
        } else {
            format!("{l}")
        };
        Some(format!("{family}:M{d_s}x{l_s}"))
    } else {
        Some(format!("{family}:M{d_s}"))
    }
}

/// Do two catalogue ids agree on family (i.e. the part *class*, ignoring size)?
pub fn same_family(a: &str, b: &str) -> bool {
    a.split(':').next() == b.split(':').next()
}

/// Entry the label resolves to, if the catalogue contains it.
pub fn resolve<'a>(cat: &'a Catalog, label: &str) -> Option<&'a Entry> {
    cat.get(&parse_label(label)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SizeSpec;

    fn cat() -> Catalog {
        let mut c = Catalog::default();
        c.add_family(
            "iso4762",
            "ISO 4762",
            PartKind::Shcs,
            vec![
                SizeSpec {
                    designation: "M3".into(),
                    thread_d: 3.0,
                    head_d: 5.5,
                    head_h: 3.0,
                    len_range: Some((5.0, 30.0)),
                    bore: None,
                },
                SizeSpec {
                    designation: "M5".into(),
                    thread_d: 5.0,
                    head_d: 8.5,
                    head_h: 5.0,
                    len_range: Some((8.0, 50.0)),
                    bore: None,
                },
            ],
        );
        c.add_family(
            "iso4032",
            "ISO 4032",
            PartKind::HexNut,
            vec![SizeSpec {
                designation: "M3".into(),
                thread_d: 3.0,
                head_d: 5.5,
                head_h: 2.4,
                len_range: None,
                bore: None,
            }],
        );
        c
    }

    #[test]
    fn a_clear_winner_is_not_an_ambiguity() {
        // The common case. Reporting a question where none exists would bury the real ones.
        let c = cat();
        let cands = search(&c, &voron_m3x8(), 8);
        assert!(!cands.is_empty());
        assert!(ambiguity(&c, &voron_m3x8(), &cands).is_none());
    }

    #[test]
    fn tied_candidates_are_reported_with_what_would_separate_them() {
        // Two entries scoring identically. Picking one is a coin toss wearing a sort order, which
        // is exactly how ISO 1207 and DIN 934 stole 168 correct answers.
        let a = Candidate {
            id: "iso4762:M3x8".into(),
            label: "M3x8 SHCS".into(),
            kind: PartKind::Shcs,
            residuals: vec![("overall_length", 0.0)],
            score: 0.25,
        };
        let b = Candidate {
            id: "iso4032:M3".into(),
            label: "M3 nut".into(),
            ..a.clone()
        };
        let amb = ambiguity(&cat(), &voron_m3x8(), &[a, b]).expect("a tie must be reported");
        assert_eq!(amb.candidates.len(), 2);
        assert!(
            amb.fits_equally_on.contains(&"overall_length"),
            "{:?}",
            amb.fits_equally_on
        );
        assert!(
            amb.would_separate.iter().any(|d| d.dimension == "head_h"),
            "head height differs between a cap screw and a nut and must be offered"
        );
    }

    #[test]
    fn an_unmeasured_discriminator_is_flagged_as_such() {
        // The most actionable thing an agent can be told is which evidence does not exist yet.
        let a = Candidate {
            id: "iso4762:M3x8".into(),
            label: "x".into(),
            kind: PartKind::Shcs,
            residuals: vec![],
            score: 0.1,
        };
        let b = Candidate {
            id: "iso4032:M3".into(),
            ..a.clone()
        };
        let mut m = voron_m3x8();
        m.head_height = None;
        let amb = ambiguity(&cat(), &m, &[a, b]).unwrap();
        let d = amb
            .would_separate
            .iter()
            .find(|d| d.dimension == "head_h")
            .unwrap();
        assert!(
            !d.measured,
            "head height was not measured and must not be reported as if it were"
        );
    }

    #[test]
    fn a_score_gap_beyond_epsilon_is_a_decision_not_a_tie() {
        let a = Candidate {
            id: "iso4762:M3x8".into(),
            label: "x".into(),
            kind: PartKind::Shcs,
            residuals: vec![],
            score: 0.1,
        };
        let b = Candidate {
            id: "iso4032:M3".into(),
            score: 0.1 + 1e-3,
            ..a.clone()
        };
        assert!(ambiguity(&cat(), &voron_m3x8(), &[a, b]).is_none());
    }

    #[test]
    fn a_gb_designation_resolves_to_the_equivalent_iso_family() {
        // The same physical screw is ISO 4762, DIN 912 and GB/T 70.1. Sovol labels with GB, so
        // without this an entire vendor's ground truth is empty — measured, T1 scored 0 parts on
        // the SV06 because no label parsed, not because any geometry failed.
        assert_eq!(
            parse_label("GB-T-70.1-2000-M4x20 Hex socket head cap screw").as_deref(),
            Some("iso4762:M4x20")
        );
        assert_eq!(
            parse_label("GB-T-70.1-2000-M4X8 Hexagon socket head screw").as_deref(),
            Some("iso4762:M4x8")
        );
        // GB/T 70.3 is countersunk (verified: ≡ ISO 10642 / DIN 7991), despite Sovol describing it
        // as "Hexagon socket head screw". The designation outranks the prose.
        assert_eq!(
            parse_label("GB-T-70.3-2000-M3x8 Hexagon socket head screw").as_deref(),
            Some("iso10642:M3x8")
        );
    }

    #[test]
    fn an_unmapped_gb_standard_abstains_instead_of_trusting_the_prose() {
        // `GB835-M3X18 Flat head knurled thumb screws` contains "flat head", which the keyword
        // path resolves to a countersunk cap screw. It is a knurled thumb screw. An unmapped
        // national standard is exactly where free text is least trustworthy, because the
        // designation already carries the authoritative answer.
        assert_eq!(
            parse_label("GB835-M3X18 Flat head knurled thumb screws nickel-plated"),
            None
        );
        // GB/T 96.1 is the LARGE flat washer (≡ ISO 7093), not ISO 7089 — mapping it to the plain
        // washer family would claim the wrong outside diameter.
        assert_eq!(parse_label("GB-T96.1-2022-3 flat washer"), None);
        assert_eq!(parse_label("GB-T93-5 spring washer"), None);
        assert_eq!(
            parse_label("GB-T-80-2007-M3X2 Hexagon socket set screws"),
            None
        );
    }

    #[test]
    fn din_designations_resolve_like_gb_ones() {
        // DIN is pervasive in European open hardware. All verified from one equivalence table.
        assert_eq!(
            parse_label("DIN 912 M4x20").as_deref(),
            Some("iso4762:M4x20")
        );
        assert_eq!(
            parse_label("DIN7991-M3x8 countersunk").as_deref(),
            Some("iso10642:M3x8")
        );
        assert_eq!(
            parse_label("DIN 933 M5x20 hex bolt").as_deref(),
            Some("iso4017:M5x20")
        );
        assert_eq!(parse_label("DIN 934 M3").as_deref(), Some("iso4032:M3"));
        assert_eq!(
            parse_label("DIN 125 M4 washer").as_deref(),
            Some("iso7089:M4")
        );
        assert_eq!(
            parse_label("DIN 9021 M4 large washer").as_deref(),
            Some("iso7093:M4")
        );
        assert_eq!(
            parse_label("DIN 7985 M3x10").as_deref(),
            Some("iso7045:M3x10")
        );
    }

    #[test]
    fn longer_designations_win_over_their_own_prefixes() {
        // `din93` prefixes `din933`; testing it first would route every hex bolt to the nut family.
        assert_eq!(
            parse_label("DIN 933 M5x20").as_deref(),
            Some("iso4017:M5x20")
        );
        assert_eq!(parse_label("DIN 934 M5").as_deref(), Some("iso4032:M5"));
    }

    #[test]
    fn a_din_en_iso_label_is_read_as_iso() {
        // `DIN EN ISO 4762 - M3 x 50` names both bodies and is already an ISO designation. It is
        // in the corpus, discovered by the cross-source label vote.
        assert_eq!(
            parse_label("DIN EN ISO 4762 - M3 x 50").as_deref(),
            Some("iso4762:M3x50")
        );
    }

    #[test]
    fn an_unmapped_din_standard_abstains_too() {
        // Same rule as GB: the designation is authoritative, so unmapped means abstain rather than
        // trust whatever prose follows.
        assert_eq!(parse_label("DIN 985 M3 nyloc nut"), None);
        assert_eq!(parse_label("DIN 6798 M3 serrated washer"), None);
    }

    #[test]
    fn gb_detection_does_not_fire_on_ordinary_labels() {
        // "gb" appears inside real words; requiring a digit after the designation prefix is what
        // stops an ISO-labelled part from being abstained on by accident.
        assert_eq!(parse_label("M3x8 SHCS").as_deref(), Some("iso4762:M3x8"));
        assert_eq!(
            parse_label("Gearbox M3x8 SHCS").as_deref(),
            Some("iso4762:M3x8")
        );
        assert_eq!(parse_label("M3 Hex Nut").as_deref(), Some("iso4032:M3"));
    }

    #[test]
    fn an_embedded_size_token_is_found_without_breaking_leading_ones() {
        // GB labels bury the size: `gb-t-70.1-2000-m4x20`. Scanning for `m<digit>` anywhere must
        // not change how a label that leads with the size is read.
        assert_eq!(parse_label("M3-8 SHCS").as_deref(), Some("iso4762:M3x8"));
        assert_eq!(parse_label("M5x16 BHCS").as_deref(), Some("iso7380:M5x16"));
        assert_eq!(parse_label("M3 Washer").as_deref(), Some("iso7089:M3"));
        // A label with no metric size at all still resolves to nothing.
        assert_eq!(parse_label("Corner Clip 6mm SHCS bracket"), None);
    }

    /// The real Voron M3x8 SHCS measurement: radii 0.921/1.443/1.500/2.585, bbox 5.50x2.89x11.00.
    fn voron_m3x8() -> Measured {
        Measured {
            cylinder_diameters: vec![1.842, 2.886, 3.000, 5.170],
            // The shank and head are external; the hex socket is a bore.
            shaft_diameters: vec![2.886, 3.000, 5.170],
            bore_diameters: vec![1.842],
            overall_length: Some(11.00),
            cross_extent: Some(5.50),
            min_extent: Some(2.89),
            max_cone_radius: None,
            head_height: None,
            n_faces: 21,
        }
    }

    #[test]
    fn identifies_the_real_voron_m3x8_shcs() {
        // The end-to-end claim of the whole matcher, on a real measurement.
        let c = cat();
        let best = best(&c, &voron_m3x8()).expect("a candidate");
        assert_eq!(best.id, "iso4762:M3x8");
        assert_eq!(best.label, "M3x8 SHCS");
    }

    #[test]
    fn distinguishes_adjacent_lengths() {
        // The metric that matters: M3x8 not M3x10. 2mm apart, well outside the 0.6mm band.
        let c = cat();
        let ids: Vec<String> = search(&c, &voron_m3x8(), 5)
            .into_iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, vec!["iso4762:M3x8"], "only one length can fit");
    }

    #[test]
    fn reports_signed_per_dimension_residuals() {
        let c = cat();
        let b = best(&c, &voron_m3x8()).unwrap();
        let thread = b
            .residuals
            .iter()
            .find(|(n, _)| *n == "thread_d")
            .unwrap()
            .1;
        let len = b
            .residuals
            .iter()
            .find(|(n, _)| *n == "overall_length")
            .unwrap()
            .1;
        assert!(thread.abs() < 1e-9, "shaft is modelled at exactly 3.0mm");
        assert!(len.abs() < 1e-9, "11.00 = 8 + 3.0 head");
    }

    #[test]
    fn returns_nothing_when_no_thread_diameter_is_present() {
        // Abstention is a valid answer. No thread-like cylinder and no plate-like fit => nothing.
        let c = cat();
        let m = Measured {
            cylinder_diameters: vec![17.3, 42.0],
            overall_length: Some(11.0),
            ..Default::default()
        };
        assert!(search(&c, &m, 5).is_empty());
    }

    #[test]
    fn the_real_voron_m5_hex_nut_is_identified_without_a_thread_cylinder() {
        // Regression for the bug that abstained on all 21 M5 nuts: ISO 4032 M5 has s_nom 8.0, so
        // across corners is 8.0*2/sqrt(3) = 9.24 -- exactly what the compiler measured. Matching
        // the widest extent against across-*flats* found nothing.
        let mut c = Catalog::default();
        c.add_family(
            "iso4032",
            "ISO 4032",
            PartKind::HexNut,
            vec![SizeSpec {
                designation: "M5".into(),
                thread_d: 5.0,
                head_d: 8.0,
                head_h: 4.7,
                len_range: None,
                bore: None,
            }],
        );
        let m = Measured {
            cylinder_diameters: vec![],
            shaft_diameters: vec![],
            bore_diameters: vec![],
            overall_length: Some(9.24),
            cross_extent: Some(8.0),
            min_extent: Some(4.7),
            max_cone_radius: None,
            head_height: None,
            n_faces: 12,
        };
        assert_eq!(best(&c, &m).unwrap().id, "iso4032:M5");
    }

    #[test]
    fn hex_nut_across_corners_conversion_is_correct() {
        // s * 2/sqrt(3)
        assert!((PartKind::HexNut.expected_max_extent(8.0) - 9.2376).abs() < 1e-3);
        assert!((PartKind::HexNut.expected_max_extent(5.5) - 6.3509).abs() < 1e-3);
        // Screws and washers use their diameter unchanged.
        assert_eq!(PartKind::Shcs.expected_max_extent(5.5), 5.5);
        assert_eq!(PartKind::Washer.expected_max_extent(7.0), 7.0);
    }

    #[test]
    fn returns_nothing_when_the_length_fits_no_standard_entry() {
        let c = cat();
        let m = Measured {
            cylinder_diameters: vec![3.0],
            overall_length: Some(6.4),
            ..Default::default()
        };
        assert!(
            search(&c, &m, 5).is_empty(),
            "6.4mm overall is between M3 standard lengths"
        );
    }

    #[test]
    fn matches_a_nut_on_thickness() {
        let c = cat();
        // A hex nut's widest dimension is across corners: s_nom 5.5 -> 5.5*2/sqrt(3) = 6.35.
        // Its thickness (ISO 4032 M3 m = 2.4) is the smallest extent. The bore is threaded, so no
        // plain cylinder is required — the nut path does not use the thread gate at all.
        let m = Measured {
            cylinder_diameters: vec![],
            shaft_diameters: vec![],
            bore_diameters: vec![],
            overall_length: Some(6.35),
            cross_extent: Some(5.5),
            min_extent: Some(2.4),
            max_cone_radius: None,
            head_height: None,
            n_faces: 12,
        };
        let b = best(&c, &m).unwrap();
        assert_eq!(b.id, "iso4032:M3");
        assert_eq!(b.kind, PartKind::HexNut);
    }

    #[test]
    fn band_is_tighter_than_adjacent_standard_lengths() {
        // Guards the property both the matcher and the validator depend on. A band as wide as the
        // gap lets an M5x11 (13.75mm overall) pass as a measured M5x10 (12.75mm) — which is exactly
        // how the guardrail demo produced a false accept before this was tightened.
        let gaps = crate::STANDARD_LENGTHS.windows(2).map(|w| w[1] - w[0]);
        let min_gap = gaps.fold(f64::INFINITY, f64::min);
        assert!(
            TOL_LENGTH < min_gap,
            "length band {TOL_LENGTH} must be below the smallest standard-length gap {min_gap}"
        );
    }

    #[test]
    fn ranking_is_deterministic() {
        let c = cat();
        let m = voron_m3x8();
        let run = || {
            search(&c, &m, 5)
                .into_iter()
                .map(|x| (x.id, format!("{:.9}", x.score)))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn a_bore_is_never_a_thread_candidate() {
        // The GT2 idler case: a Ø8 BORE and an 18mm height matched iso10642:M8x18 at score 0.001,
        // because a screw's Ø8 thread and a pulley's Ø8 bore are the same number. A thread is an
        // external feature; face sense is what separates them.
        let idler = Measured {
            cylinder_diameters: vec![8.0, 20.0],
            shaft_diameters: vec![20.0],
            bore_diameters: vec![8.0],
            overall_length: Some(18.0),
            ..Default::default()
        };
        assert!(
            !idler.thread_candidates().contains(&8.0),
            "a bore must not be a thread"
        );

        let screw = Measured {
            cylinder_diameters: vec![8.0],
            shaft_diameters: vec![8.0],
            bore_diameters: vec![],
            overall_length: Some(18.0),
            ..Default::default()
        };
        assert!(screw.thread_candidates().contains(&8.0), "a shank must be");
    }

    #[test]
    fn without_face_sense_the_matcher_degrades_rather_than_matching_nothing() {
        // A caller that cannot supply sense should get the old behaviour, not silent zero recall.
        let m = Measured {
            cylinder_diameters: vec![3.0],
            ..Default::default()
        };
        assert_eq!(m.thread_candidates(), vec![3.0]);
    }

    #[test]
    fn thread_candidates_snap_to_nominal_sizes() {
        let m = Measured {
            shaft_diameters: vec![2.98, 5.02, 7.31],
            ..Default::default()
        };
        assert_eq!(
            m.thread_candidates(),
            vec![3.0, 5.0],
            "7.31 is not near a nominal thread"
        );
    }

    #[test]
    fn parses_the_label_forms_the_corpus_uses() {
        assert_eq!(parse_label("M3x8 SHCS").as_deref(), Some("iso4762:M3x8"));
        assert_eq!(parse_label("M5x16 BHCS").as_deref(), Some("iso7380:M5x16"));
        assert_eq!(parse_label("M3x10 FHCS").as_deref(), Some("iso10642:M3x10"));
        assert_eq!(parse_label("M3 Hex Nut").as_deref(), Some("iso4032:M3"));
        assert_eq!(parse_label("M3 Washer").as_deref(), Some("iso7089:M3"));
        assert_eq!(
            parse_label("M2.5x6 SHCS").as_deref(),
            Some("iso4762:M2.5x6")
        );
    }

    #[test]
    fn unrecognised_labels_are_excluded_rather_than_guessed() {
        // ADR-0007 step 2: a label that cannot be resolved is not ground truth.
        assert_eq!(parse_label("MGN9H - Carriage"), None);
        assert_eq!(
            parse_label("2020 Drop-in T-nut, M3"),
            None,
            "not a plain hex nut"
        );
        assert_eq!(parse_label("M3 Threaded Insert"), None);
        assert_eq!(parse_label(""), None);
    }

    #[test]
    fn bearing_designations_resolve_by_number_not_by_m_size() {
        // Measured on Voron 2.4: "F695 ZZ" x20 and "625 2RS" x12 — 51 bearing instances that were
        // excluded from every score until ISO 15 existed.
        assert_eq!(parse_label("F695 ZZ").as_deref(), Some("iso15:695"));
        assert_eq!(parse_label("625 2RS").as_deref(), Some("iso15:625"));
        // And a screw must not be dragged into the bearing path.
        assert_eq!(parse_label("M3x8 SHCS").as_deref(), Some("iso4762:M3x8"));
    }

    #[test]
    fn family_comparison_ignores_size() {
        assert!(same_family("iso4762:M3x8", "iso4762:M3x10"));
        assert!(!same_family("iso4762:M3x8", "iso7380:M3x8"));
    }

    #[test]
    fn resolve_finds_the_entry_for_a_label() {
        let c = cat();
        assert_eq!(
            resolve(&c, "M3x8 SHCS").map(|e| e.id.as_str()),
            Some("iso4762:M3x8")
        );
        // In-catalogue family but a length outside the size's range.
        assert!(resolve(&c, "M3x99 SHCS").is_none());
    }

    #[test]
    fn a_measurement_survives_serialisation_exactly() {
        // A stored snapshot is answered from these values, so a round trip must not round.
        let m = Measured {
            cylinder_diameters: vec![1.842, 2.886, 3.0, 5.17],
            shaft_diameters: vec![2.886, 3.0, 5.17],
            bore_diameters: vec![1.842],
            overall_length: Some(11.0),
            cross_extent: Some(5.5),
            min_extent: None,
            max_cone_radius: Some(0.1 + 0.2),
            head_height: Some(2.67),
            n_faces: 21,
        };
        let back: Measured = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }
}
