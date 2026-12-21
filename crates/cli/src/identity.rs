//! Standard-part identity, as a plug-in.
//!
//! Identity is what turns "an elongated part with a Ø3.0 shaft and a Ø5.5 head" into
//! `iso4762:M3x8`, and L2 depends on it: a fastener stack is anchored on a part identified as a
//! bolt, because geometry alone cannot reliably tell a screw's shank from a plate's bore.
//!
//! Three providers ship:
//!
//! * [`CatalogMatcher`] — the deterministic dimensional matcher over the standards tables;
//! * [`IdentityTable`] — identities you state yourself, in a JSON file, keyed by part label or
//!   shape hash (a dowel pin, an in-house fastener, a part no standard describes);
//! * [`NoIdentity`] — abstains on everything.
//!
//! [`Chain`] asks them in order and takes the first answer. A provider that cannot decide returns
//! `None`; nothing downstream ever substitutes a guess.

use anyhow::{Context, Result};
use passes::interfaces::PartRole;
use std::path::Path;

/// What a provider says a part is.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    /// `family:size`, e.g. `iso4762:M3x8`.
    pub id: String,
    pub role: PartRole,
    /// Shank length under the head, mm. Bolts only.
    pub length_mm: Option<f64>,
    /// Nominal thread diameter, mm. Threaded parts only.
    pub thread_mm: Option<f64>,
    /// `(bore, outside diameter, width)`, mm. Bearings only.
    pub bearing: Option<(f64, f64, f64)>,
    /// Which provider answered.
    pub provider: &'static str,
    /// Matcher score where there is one (lower is better). `None` for stated identities.
    pub score: Option<f64>,
}

/// Everything a provider may look at.
pub struct Evidence<'a> {
    pub part: &'a eir::Part,
    pub measured: &'a catalog::Measured,
}

/// A source of standard-part identity.
pub trait IdentityProvider {
    fn name(&self) -> &'static str;
    fn identify(&self, ev: &Evidence<'_>) -> Option<Identity>;
}

/// Abstains on every part. The open compiler runs with this when asked to (`--identity none`), and
/// L2 then reports every axis group as unresolved instead of inventing bolts.
pub struct NoIdentity;

impl IdentityProvider for NoIdentity {
    fn name(&self) -> &'static str {
        "none"
    }
    fn identify(&self, _: &Evidence<'_>) -> Option<Identity> {
        None
    }
}

/// Role assignment is gated on match quality.
///
/// Run ungated over every part and a bracket with a Ø8 cylinder and the right bounding box gets
/// called an M8x70, which then anchors a fastener stack that does not exist.
pub const ROLE_SCORE_MAX: f64 = 0.35;

/// The deterministic dimensional matcher over the loaded standards tables.
pub struct CatalogMatcher {
    pub catalog: catalog::Catalog,
}

pub fn role_of(kind: catalog::PartKind) -> PartRole {
    match kind {
        // Every threaded, headed fastener anchors a stack the same way; the head style changes the
        // seat, not the role.
        catalog::PartKind::Shcs
        | catalog::PartKind::Bhcs
        | catalog::PartKind::Fhcs
        | catalog::PartKind::HexBolt
        | catalog::PartKind::PanHead => PartRole::Bolt,
        catalog::PartKind::HexNut => PartRole::Nut,
        catalog::PartKind::Washer => PartRole::Washer,
        catalog::PartKind::Bearing => PartRole::Bearing,
    }
}

impl CatalogMatcher {
    /// The identity a catalogue entry implies, independent of how it was chosen.
    pub fn from_entry(e: &catalog::Entry, provider: &'static str, score: Option<f64>) -> Identity {
        Identity {
            id: e.id.clone(),
            role: role_of(e.kind),
            length_mm: e.length,
            thread_mm: (e.thread_d > 0.0 && !e.kind.is_bearing()).then_some(e.thread_d),
            // For a bearing, head_d carries the outside diameter and head_h the width.
            bearing: e.bore.map(|bore| (bore, e.head_d, e.head_h)),
            provider,
            score,
        }
    }
}

impl IdentityProvider for CatalogMatcher {
    fn name(&self) -> &'static str {
        "catalog"
    }
    fn identify(&self, ev: &Evidence<'_>) -> Option<Identity> {
        let c = catalog::matcher::best(&self.catalog, ev.measured)?;
        if c.score > ROLE_SCORE_MAX {
            return None;
        }
        let e = self.catalog.get(&c.id)?;
        Some(Self::from_entry(e, "catalog", Some(c.score)))
    }
}

/// One row of a stated-identity file.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableRow {
    /// Match a part whose label, with occurrence suffixes stripped, equals this (case-insensitive).
    #[serde(default)]
    pub label: Option<String>,
    /// Or match a part by its shape hash (32 hex characters).
    #[serde(default)]
    pub shape_hash: Option<String>,
    pub id: String,
    /// `bolt`, `nut`, `washer`, `bearing` or `member`.
    pub role: String,
    #[serde(default)]
    pub length_mm: Option<f64>,
    #[serde(default)]
    pub thread_mm: Option<f64>,
    /// `[bore, outside diameter, width]`, mm.
    #[serde(default)]
    pub bearing: Option<[f64; 3]>,
}

/// Identities stated by the user, in a JSON file: `{"parts": [TableRow, ...]}`.
///
/// Matching by label needs names, so it does nothing on a `--strip-names` compile; matching by shape
/// hash works either way.
pub struct IdentityTable {
    rows: Vec<TableRow>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TableFile {
    parts: Vec<TableRow>,
}

impl IdentityTable {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let f: TableFile =
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        for r in &f.parts {
            anyhow::ensure!(
                r.label.is_some() || r.shape_hash.is_some(),
                "identity row {} names neither a label nor a shape_hash",
                r.id
            );
            parse_role(&r.role)?;
        }
        Ok(IdentityTable { rows: f.parts })
    }
}

fn parse_role(s: &str) -> Result<PartRole> {
    Ok(match s {
        "bolt" => PartRole::Bolt,
        "nut" => PartRole::Nut,
        "washer" => PartRole::Washer,
        "bearing" => PartRole::Bearing,
        "member" => PartRole::Member,
        other => anyhow::bail!("unknown role {other:?}: use bolt, nut, washer, bearing or member"),
    })
}

impl IdentityProvider for IdentityTable {
    fn name(&self) -> &'static str {
        "table"
    }
    fn identify(&self, ev: &Evidence<'_>) -> Option<Identity> {
        let hash = ev.part.shape_hash.to_string();
        let labels: Vec<String> = ev
            .part
            .labels
            .iter()
            .map(|l| eir::label::canonical(&l.text))
            .collect();
        let row = self.rows.iter().find(|r| {
            r.shape_hash
                .as_deref()
                .is_some_and(|h| h.eq_ignore_ascii_case(&hash))
                || r.label
                    .as_deref()
                    .is_some_and(|l| labels.contains(&eir::label::canonical(l)))
        })?;
        Some(Identity {
            id: row.id.clone(),
            role: parse_role(&row.role).ok()?,
            length_mm: row.length_mm,
            thread_mm: row.thread_mm,
            bearing: row.bearing.map(|b| (b[0], b[1], b[2])),
            provider: "table",
            score: None,
        })
    }
}

/// Ask several providers in order; the first answer wins.
pub struct Chain(pub Vec<Box<dyn IdentityProvider>>);

impl IdentityProvider for Chain {
    fn name(&self) -> &'static str {
        "chain"
    }
    fn identify(&self, ev: &Evidence<'_>) -> Option<Identity> {
        self.0.iter().find_map(|p| p.identify(ev))
    }
}

impl Chain {
    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|p| p.name()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{Determined, EntityId, FrameKind, Kind, RawLabel, ShapeHash};

    fn part(label: &str) -> eir::Part {
        eir::Part {
            id: EntityId::new(0, Kind::Part, 1),
            shape_hash: ShapeHash([7; 16]),
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [0.0; 3],
            bbox: [0.0; 6],
            n_solids: 0,
            n_shells: 0,
            n_faces: 0,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: [0; 8],
            labels: vec![RawLabel {
                text: label.into(),
                source_id: "t".into(),
                count: 1,
            }],
        }
    }

    #[test]
    fn no_identity_abstains() {
        let p = part("M3x8 SHCS");
        let m = catalog::Measured::default();
        assert!(NoIdentity
            .identify(&Evidence {
                part: &p,
                measured: &m
            })
            .is_none());
    }

    #[test]
    fn a_table_matches_by_label_ignoring_occurrence_suffixes() {
        let t = IdentityTable {
            rows: vec![TableRow {
                label: Some("Dowel pin 6x16".into()),
                shape_hash: None,
                id: "iso8734:6x16".into(),
                role: "member".into(),
                length_mm: Some(16.0),
                thread_mm: None,
                bearing: None,
            }],
        };
        let p = part("Dowel_Pin 6x16 (3)");
        let m = catalog::Measured::default();
        let id = t
            .identify(&Evidence {
                part: &p,
                measured: &m,
            })
            .unwrap();
        assert_eq!(id.id, "iso8734:6x16");
        assert_eq!(id.role, PartRole::Member);
    }

    #[test]
    fn a_table_matches_by_shape_hash() {
        let t = IdentityTable {
            rows: vec![TableRow {
                label: None,
                shape_hash: Some("07".repeat(16)),
                id: "x:1".into(),
                role: "nut".into(),
                length_mm: None,
                thread_mm: Some(3.0),
                bearing: None,
            }],
        };
        let mut p = part("anything");
        p.labels.clear();
        let m = catalog::Measured::default();
        let id = t
            .identify(&Evidence {
                part: &p,
                measured: &m,
            })
            .unwrap();
        assert_eq!(id.role, PartRole::Nut);
    }

    #[test]
    fn the_chain_takes_the_first_answer() {
        let c = Chain(vec![Box::new(NoIdentity)]);
        let p = part("x");
        let m = catalog::Measured::default();
        assert!(c
            .identify(&Evidence {
                part: &p,
                measured: &m
            })
            .is_none());
        assert_eq!(c.names(), vec!["none"]);
    }
}
