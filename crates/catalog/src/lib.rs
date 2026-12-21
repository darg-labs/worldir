//! Standard-part catalogues and the deterministic dimensional matcher.
//!
//! The matcher runs **before** any agent and is the baseline agents must beat
//! (`docs/agents.md`). It is exact arithmetic over measured geometry against published
//! dimension tables — no model, no inference, and it returns **per-dimension residuals rather
//! than a verdict**, so its reasoning is checkable and its errors attributable.

pub mod bearings;
pub mod commodity;
pub mod corpus;
pub mod fsdata;
pub mod matcher;

pub use corpus::{CorpusCatalog, CorpusEntry, Observation};
pub use fsdata::{catalog_digest, load_dir, load_from_files, read_tables};
pub use matcher::{Candidate, Measured};

use std::collections::BTreeMap;

/// What kind of standard part a family describes.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum PartKind {
    /// Socket head cap screw (ISO 4762 / DIN 912).
    Shcs,
    /// Button head cap screw (ISO 7380).
    Bhcs,
    /// Countersunk / flat head cap screw (ISO 10642).
    Fhcs,
    /// Hexagon nut (ISO 4032 / DIN 934).
    HexNut,
    /// Plain washer (ISO 7089 normal, ISO 7093 large).
    Washer,
    /// Hexagon head bolt (ISO 4017 / 4014, DIN 933 / 931).
    HexBolt,
    /// Cross-recessed pan head screw (ISO 7045 / DIN 7985).
    PanHead,
    /// Deep-groove ball bearing (ISO 15 boundary dimensions).
    Bearing,
}

impl PartKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            PartKind::Shcs => "SHCS",
            PartKind::Bhcs => "BHCS",
            PartKind::Fhcs => "FHCS",
            PartKind::HexNut => "hex nut",
            PartKind::Washer => "washer",
            PartKind::HexBolt => "hex bolt",
            PartKind::PanHead => "pan head screw",
            PartKind::Bearing => "bearing",
        }
    }

    /// Does this kind have a length dimension? Nuts and washers do not.
    pub const fn has_length(self) -> bool {
        matches!(
            self,
            PartKind::Shcs
                | PartKind::Bhcs
                | PartKind::Fhcs
                | PartKind::HexBolt
                | PartKind::PanHead
        )
    }

    /// Is this kind's catalogue length measured **overall**, including the head?
    ///
    /// A countersunk head sits flush in the material, so ISO 10642 measures the screw's length
    /// end-to-end. A cap or button head protrudes, so ISO 4762 / 7380 measure from *under* the
    /// head. Getting this wrong made every countersunk screw read as a cap screw one length step
    /// short: an ISO 10642 M3x10 measures 10.00 mm overall, which matched `iso4762:M3x7`
    /// (7 + 3.0 head) instead.
    pub const fn length_includes_head(self) -> bool {
        matches!(self, PartKind::Fhcs)
    }

    /// Is this a rolling bearing? Matched on three dimensions rather than two, and the only kind
    /// whose bore and outer diameter are both load-bearing signals.
    pub const fn is_bearing(self) -> bool {
        matches!(self, PartKind::Bearing)
    }

    /// Expected range for `head_cylinder_height / catalogue head height`.
    ///
    /// Measured on Voron 2.4 and confirmed on Sovol, an independent vendor:
    ///
    /// | kind | ratio | why |
    /// |---|---:|---|
    /// | ISO 4762 cap head | 0.875–0.900 | the head IS a cylinder; the missing tenth is the chamfer |
    /// | ISO 7380 button / ISO 10642 countersunk | 0.11–0.32 | a dome and a cone; only a thin rim is cylindrical |
    /// | hexagon bolt | **> 1.2** | a hex head has *no* cylindrical surface at all |
    ///
    /// The third class is why a boolean was the wrong shape. A hex bolt's largest external cylinder
    /// is its **shank**, so the measurement is the shank length against a head height — always well
    /// above 1 for any real bolt. Returning `None` for it, as the boolean version did, left ISO 4017
    /// ungated: an M3×8 hex bolt is 8 + 2.0 = 10.00 mm overall, identical to a countersunk M3×10,
    /// and it won every one of those on tie-break. That single collision was the dominant error in
    /// four benchmark runs and in the deterministic arm itself.
    ///
    /// The hex-bolt bound is **reasoned, not measured** — this corpus contains no hex bolts to
    /// calibrate against, and saying so matters more than the bound looking as solid as the others.
    /// The reasoning is geometric rather than statistical: a hexagonal prism has no cylindrical
    /// face, so whatever the largest external cylinder is, it is not the head.
    ///
    /// `None` where the head form has not been established. Silence is not evidence.
    pub const fn head_form_ratio(self) -> Option<(f64, f64)> {
        match self {
            PartKind::Shcs => Some((0.5, 1.2)),
            PartKind::Bhcs | PartKind::Fhcs => Some((0.0, 0.5)),
            PartKind::HexBolt => Some((1.2, f64::INFINITY)),
            // Pan and cheese heads are rounded to varying degrees and unmeasured in this corpus.
            PartKind::PanHead => None,
            PartKind::HexNut | PartKind::Washer | PartKind::Bearing => None,
        }
    }

    /// Widest bounding-box extent expected for this kind, given its catalogue diameter.
    ///
    /// A hexagon nut's tables give **across flats** (`s_nom`), but its widest dimension — and so
    /// what a bounding box measures — is **across corners**, `s · 2/√3`. Measured on Voron 2.4:
    /// the ISO 4032 M5 nut has `s_nom` 8.0, across-corners 9.24, and the compiler measured
    /// exactly 9.24. Using across-flats here abstained on all 21 of them.
    pub fn expected_max_extent(self, catalog_d: f64) -> f64 {
        match self {
            // A hexagon BOLT HEAD has the same geometry as a nut: tables give across-flats, a
            // bounding box measures across-corners. Same rule, same reason.
            PartKind::HexNut | PartKind::HexBolt => catalog_d * 2.0 / 1.732_050_807_568_877_2,
            _ => catalog_d,
        }
    }
}

/// One size row from a dimension table, before length is applied.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeSpec {
    /// `"M3"`
    pub designation: String,
    /// Nominal thread diameter, mm.
    pub thread_d: f64,
    /// Head (or across-flats) diameter, mm.
    pub head_d: f64,
    /// Head height, mm. For a nut, its thickness.
    pub head_h: f64,
    /// Standard length range for this size, mm. `None` for nuts and washers.
    pub len_range: Option<(f64, f64)>,
    /// Bore diameter, mm. Bearings only — the dimension that makes them three-dimensional to
    /// match, and the one `shaft`/`bore` face sense finally makes usable.
    pub bore: Option<f64>,
}

/// A concrete purchasable part: family × size × length.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `"iso4762:M3x8"`
    pub id: String,
    pub kind: PartKind,
    /// `"ISO 4762"`
    pub standard: String,
    /// `"M3"`
    pub designation: String,
    pub thread_d: f64,
    /// Shank length excluding the head, mm. `None` for nuts and washers.
    pub length: Option<f64>,
    pub head_d: f64,
    pub head_h: f64,
    /// Bore diameter, mm. Bearings only.
    pub bore: Option<f64>,
}

impl Entry {
    /// End-to-end length of the physical part, mm — what a bounding box measures.
    ///
    /// For a cap screw this is shank + head. This is the quantity the matcher compares against,
    /// because it is what geometry actually exposes; the *catalogue* length excludes the head.
    pub fn overall_length(&self) -> f64 {
        match self.length {
            Some(l) if self.kind.length_includes_head() => l,
            Some(l) => l + self.head_h,
            None => self.head_h,
        }
    }

    /// Human label, e.g. `"M3x8 SHCS"` — the form the corpus labels use.
    pub fn label(&self) -> String {
        match (self.kind, self.length) {
            // A bearing's designation IS its name; "625 bearing" reads wrong.
            (PartKind::Bearing, _) => self.designation.clone(),
            (_, Some(l)) => format!("{}x{} {}", self.designation, fmt_mm(l), self.kind.as_str()),
            (_, None) => format!("{} {}", self.designation, self.kind.as_str()),
        }
    }
}

fn fmt_mm(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v}")
    }
}

/// The ISO 888 preferred length series. Derived lengths snap to this.
pub const STANDARD_LENGTHS: &[f64] = &[
    2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0,
    25.0, 28.0, 30.0, 32.0, 35.0, 38.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 75.0, 80.0, 85.0,
    90.0, 95.0, 100.0,
];

/// Nominal metric coarse thread diameters, mm.
pub const NOMINAL_THREADS: &[f64] = &[
    1.6, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0,
];

/// A loaded catalogue.
#[derive(Debug, Default, Clone)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    /// family id → size designation → spec
    families: BTreeMap<String, BTreeMap<String, SizeSpec>>,
}

impl Catalog {
    /// Register a family's size table and expand it into concrete entries across the standard
    /// length series, bounded by each size's own permitted range.
    pub fn add_family(
        &mut self,
        family_id: &str,
        standard: &str,
        kind: PartKind,
        sizes: Vec<SizeSpec>,
    ) {
        let map = self.families.entry(family_id.to_owned()).or_default();
        for s in sizes {
            if kind.has_length() {
                let (lo, hi) = s.len_range.unwrap_or((2.0, 100.0));
                for &l in STANDARD_LENGTHS.iter().filter(|&&l| l >= lo && l <= hi) {
                    self.entries.push(Entry {
                        id: format!("{family_id}:{}x{}", s.designation, fmt_mm(l)),
                        kind,
                        standard: standard.to_owned(),
                        designation: s.designation.clone(),
                        thread_d: s.thread_d,
                        length: Some(l),
                        head_d: s.head_d,
                        head_h: s.head_h,
                        bore: s.bore,
                    });
                }
            } else {
                self.entries.push(Entry {
                    id: format!("{family_id}:{}", s.designation),
                    kind,
                    standard: standard.to_owned(),
                    designation: s.designation.clone(),
                    thread_d: s.thread_d,
                    length: None,
                    head_d: s.head_d,
                    head_h: s.head_h,
                    bore: s.bore,
                });
            }
            map.insert(s.designation.clone(), s);
        }
        // Deterministic order, so matcher tie-breaks are reproducible.
        self.entries.sort_by(|a, b| a.id.cmp(&b.id));
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn family_ids(&self) -> Vec<&str> {
        self.families.keys().map(String::as_str).collect()
    }

    pub fn kinds(&self) -> Vec<PartKind> {
        let mut v: Vec<PartKind> = self.entries.iter().map(|e| e.kind).collect();
        v.sort();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m3_shcs() -> SizeSpec {
        // ISO 4762 M3: dk_max 5.5, k 3.0, length range 5..30
        SizeSpec {
            designation: "M3".into(),
            thread_d: 3.0,
            head_d: 5.5,
            head_h: 3.0,
            len_range: Some((5.0, 30.0)),
            bore: None,
        }
    }

    #[test]
    fn expands_a_size_across_the_standard_length_series() {
        let mut c = Catalog::default();
        c.add_family("iso4762", "ISO 4762", PartKind::Shcs, vec![m3_shcs()]);
        assert!(c.get("iso4762:M3x8").is_some());
        assert!(c.get("iso4762:M3x30").is_some());
        // Outside the size's permitted range.
        assert!(
            c.get("iso4762:M3x4").is_none(),
            "4mm is below the M3 minimum of 5"
        );
        assert!(
            c.get("iso4762:M3x35").is_none(),
            "35mm is above the M3 maximum of 30"
        );
    }

    #[test]
    fn countersunk_length_is_measured_overall_not_under_the_head() {
        // ISO 10642 M3x10: csh_height 1.86, but the head is flush so overall length is 10.00, not
        // 11.86. Adding the head made every FHCS match a cap screw one length step short.
        let mut c = Catalog::default();
        c.add_family(
            "iso10642",
            "ISO 10642",
            PartKind::Fhcs,
            vec![SizeSpec {
                designation: "M3".into(),
                thread_d: 3.0,
                head_d: 6.72,
                head_h: 1.86,
                len_range: Some((6.0, 30.0)),
                bore: None,
            }],
        );
        assert_eq!(c.get("iso10642:M3x10").unwrap().overall_length(), 10.0);
        assert!(PartKind::Fhcs.length_includes_head());
        assert!(!PartKind::Shcs.length_includes_head());
        assert!(!PartKind::Bhcs.length_includes_head());
    }

    #[test]
    fn overall_length_adds_the_head() {
        let mut c = Catalog::default();
        c.add_family("iso4762", "ISO 4762", PartKind::Shcs, vec![m3_shcs()]);
        // The measured Voron M3x8 SHCS bbox was 11.00mm = 8 shank + 3.0 head.
        assert_eq!(c.get("iso4762:M3x8").unwrap().overall_length(), 11.0);
    }

    #[test]
    fn labels_match_the_form_the_corpus_uses() {
        let mut c = Catalog::default();
        c.add_family("iso4762", "ISO 4762", PartKind::Shcs, vec![m3_shcs()]);
        assert_eq!(c.get("iso4762:M3x8").unwrap().label(), "M3x8 SHCS");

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
        assert_eq!(c.get("iso4032:M3").unwrap().label(), "M3 hex nut");
    }

    #[test]
    fn nuts_have_no_length_dimension() {
        assert!(!PartKind::HexNut.has_length());
        assert!(!PartKind::Washer.has_length());
        assert!(PartKind::Shcs.has_length());
    }

    #[test]
    fn entries_are_ordered_deterministically() {
        let mut a = Catalog::default();
        a.add_family("iso4762", "ISO 4762", PartKind::Shcs, vec![m3_shcs()]);
        let mut b = Catalog::default();
        b.add_family("iso4762", "ISO 4762", PartKind::Shcs, vec![m3_shcs()]);
        let ids = |c: &Catalog| c.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&a), ids(&b));
    }
}
