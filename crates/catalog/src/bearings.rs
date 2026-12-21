//! ISO 15 deep-groove ball bearing boundary dimensions.
//!
//! Unlike the fastener families this is not loaded from FastenersWB — those tables cover screws
//! and nuts only. ISO 15 boundary dimensions (bore `d`, outside diameter `D`, width `B`) are
//! published dimension data, and they are what make a bearing identifiable from geometry: three
//! independent dimensions, two of which are cylinders on opposite sides of the material.
//!
//! That last point is why bearings were unmatchable before face sense existed. A bearing's bore
//! and its outer diameter are both cylinders; without knowing which side the material is on there
//! is no way to tell a Ø5 bore with a Ø16 outside from a Ø16 shaft with a Ø5 hole in it.

use crate::{PartKind, SizeSpec};

/// `(designation, bore d, outside D, width B)` in millimetres.
///
/// The miniature (6xx), thin-section (68xx/69xx) and light (60xx/62xx) series, which between them
/// cover essentially all desktop-machine and small-mechanism use. Voron 2.4 alone uses 625 and
/// F695.
pub const ISO15: &[(&str, f64, f64, f64)] = &[
    // 68xx — extra-thin section
    ("6800", 10.0, 19.0, 5.0),
    ("6801", 12.0, 21.0, 5.0),
    ("6802", 15.0, 24.0, 5.0),
    ("6803", 17.0, 26.0, 5.0),
    ("6804", 20.0, 32.0, 7.0),
    ("6805", 25.0, 37.0, 7.0),
    ("6806", 30.0, 42.0, 7.0),
    ("6807", 35.0, 47.0, 7.0),
    ("6808", 40.0, 52.0, 7.0),
    // 69xx — thin section
    ("693", 3.0, 8.0, 3.0),
    ("694", 4.0, 11.0, 4.0),
    ("695", 5.0, 13.0, 4.0),
    ("696", 6.0, 15.0, 5.0),
    ("697", 7.0, 17.0, 5.0),
    ("698", 8.0, 19.0, 6.0),
    ("699", 9.0, 20.0, 6.0),
    ("6900", 10.0, 22.0, 6.0),
    ("6901", 12.0, 24.0, 6.0),
    ("6902", 15.0, 28.0, 7.0),
    ("6903", 17.0, 30.0, 7.0),
    ("6904", 20.0, 37.0, 9.0),
    // 68x — miniature thin
    ("683", 3.0, 7.0, 3.0),
    ("684", 4.0, 9.0, 4.0),
    ("685", 5.0, 11.0, 5.0),
    ("686", 6.0, 13.0, 5.0),
    ("687", 7.0, 14.0, 3.5),
    ("688", 8.0, 16.0, 5.0),
    ("689", 9.0, 17.0, 5.0),
    // 62x — miniature light
    ("623", 3.0, 10.0, 4.0),
    ("624", 4.0, 13.0, 5.0),
    ("625", 5.0, 16.0, 5.0),
    ("626", 6.0, 19.0, 6.0),
    ("627", 7.0, 22.0, 7.0),
    ("628", 8.0, 24.0, 8.0),
    ("629", 9.0, 26.0, 8.0),
    // 60xx — light
    ("6000", 10.0, 26.0, 8.0),
    ("6001", 12.0, 28.0, 8.0),
    ("6002", 15.0, 32.0, 9.0),
    ("6003", 17.0, 35.0, 10.0),
    ("6004", 20.0, 42.0, 12.0),
    ("6005", 25.0, 47.0, 12.0),
    // 62xx — medium
    ("6200", 10.0, 30.0, 9.0),
    ("6201", 12.0, 32.0, 10.0),
    ("6202", 15.0, 35.0, 11.0),
    ("6203", 17.0, 40.0, 12.0),
    ("6204", 20.0, 47.0, 14.0),
    // 608 — the skate-bearing size, ubiquitous in open hardware
    ("608", 8.0, 22.0, 7.0),
    // MR metric miniature
    ("MR63", 3.0, 6.0, 2.0),
    ("MR83", 3.0, 8.0, 3.0),
    ("MR84", 4.0, 8.0, 3.0),
    ("MR85", 5.0, 8.0, 2.5),
    ("MR93", 3.0, 9.0, 4.0),
    ("MR104", 4.0, 10.0, 4.0),
    ("MR105", 5.0, 10.0, 4.0),
    ("MR106", 6.0, 10.0, 3.0),
    ("MR115", 5.0, 11.0, 4.0),
    ("MR126", 6.0, 12.0, 4.0),
    ("MR128", 8.0, 12.0, 3.5),
    ("MR148", 8.0, 14.0, 4.0),
    ("MR825", 5.0, 8.0, 2.5),
    ("MR117", 7.0, 11.0, 3.0),
    ("MR137", 7.0, 13.0, 4.0),
    ("MR6800", 10.0, 19.0, 5.0),
];

/// Build the bearing size table.
pub fn size_specs() -> Vec<SizeSpec> {
    ISO15
        .iter()
        .map(|&(designation, d, big_d, b)| SizeSpec {
            designation: designation.to_owned(),
            // For a bearing these carry outside diameter and width; `bore` carries the bore.
            thread_d: big_d,
            head_d: big_d,
            head_h: b,
            len_range: None,
            bore: Some(d),
        })
        .collect()
}

/// Strip the closure and seal suffixes a designation carries in the wild.
///
/// `"F695 ZZ"` → `"695"`, `"625 2RS"` → `"625"`, `"6805-2RS"` → `"6805"`.
///
/// The leading `F` marks a **flanged** variant. Its boundary dimensions are the base bearing's —
/// the flange adds a further diameter this table does not carry — so the flange is dropped and
/// the base dimensions used. That is a deliberate simplification: it identifies the bearing size
/// correctly while not claiming to know the flange.
pub fn normalise_designation(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_uppercase().replace(['-', '_'], " ");
    let head = s.split_whitespace().next()?;
    // Drop trailing seal codes fused to the number: 625ZZ, 6082RS.
    let mut core = head.to_owned();
    for suffix in [
        "2RSH", "2RS1", "2RS", "2Z", "RSH", "ZZ", "RS", "DDU", "VV", "NR", "Z",
    ] {
        if let Some(stripped) = core.strip_suffix(suffix) {
            if !stripped.is_empty() {
                core = stripped.to_owned();
                break;
            }
        }
    }
    let flanged =
        core.starts_with('F') && core.len() > 1 && core[1..2].chars().all(|c| c.is_ascii_digit());
    if flanged {
        core = core[1..].to_owned();
    }
    if ISO15.iter().any(|(d, ..)| *d == core) {
        Some(core)
    } else {
        None
    }
}

/// Does this label name a bearing we have dimensions for?
pub fn parse_label(label: &str) -> Option<String> {
    // Take the first token that normalises — labels are like "F695 ZZ" or "625 2RS Bearing".
    label
        .split_whitespace()
        .find_map(normalise_designation)
        .map(|d| format!("iso15:{d}"))
}

pub fn kind() -> PartKind {
    PartKind::Bearing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_internally_consistent() {
        for &(d, bore, outer, width) in ISO15 {
            assert!(
                bore > 0.0 && outer > bore,
                "{d}: outside {outer} must exceed bore {bore}"
            );
            assert!(
                width > 0.0 && width < outer,
                "{d}: implausible width {width}"
            );
        }
    }

    #[test]
    fn designations_are_unique() {
        let mut v: Vec<&str> = ISO15.iter().map(|(d, ..)| *d).collect();
        let n = v.len();
        v.sort_unstable();
        v.dedup();
        assert_eq!(v.len(), n, "duplicate designation in the table");
    }

    #[test]
    fn normalises_the_forms_the_corpus_uses() {
        // Measured on Voron 2.4: "F695 ZZ" x20 and "625 2RS" x12.
        assert_eq!(normalise_designation("F695 ZZ").as_deref(), Some("695"));
        assert_eq!(normalise_designation("625 2RS").as_deref(), Some("625"));
        assert_eq!(normalise_designation("6805-2RS").as_deref(), Some("6805"));
        assert_eq!(normalise_designation("608ZZ").as_deref(), Some("608"));
        assert_eq!(normalise_designation("MR105").as_deref(), Some("MR105"));
    }

    #[test]
    fn a_flanged_bearing_resolves_to_its_base_dimensions() {
        // F695's boundary dimensions are 695's; the flange adds a diameter this table does not
        // carry, so it is dropped rather than guessed at.
        assert_eq!(normalise_designation("F695").as_deref(), Some("695"));
        let s = size_specs();
        let b = s.iter().find(|s| s.designation == "695").unwrap();
        assert_eq!(b.bore, Some(5.0));
        assert_eq!(b.head_d, 13.0);
        assert_eq!(b.head_h, 4.0);
    }

    #[test]
    fn rejects_things_that_are_not_bearings() {
        assert_eq!(normalise_designation("M3x8"), None);
        assert_eq!(normalise_designation("MGN9H"), None);
        assert_eq!(normalise_designation("9999"), None);
        assert_eq!(normalise_designation(""), None);
        assert_eq!(parse_label("M3x8 SHCS"), None);
    }

    #[test]
    fn parses_a_full_label_to_a_catalogue_id() {
        assert_eq!(parse_label("F695 ZZ").as_deref(), Some("iso15:695"));
        assert_eq!(parse_label("625 2RS").as_deref(), Some("iso15:625"));
        assert_eq!(
            parse_label("Idler 625 bearing").as_deref(),
            Some("iso15:625")
        );
    }

    #[test]
    fn the_two_voron_bearings_have_the_right_dimensions() {
        let s = size_specs();
        let b625 = s.iter().find(|s| s.designation == "625").unwrap();
        assert_eq!(
            (b625.bore, b625.head_d, b625.head_h),
            (Some(5.0), 16.0, 5.0)
        );
        let b695 = s.iter().find(|s| s.designation == "695").unwrap();
        assert_eq!(
            (b695.bore, b695.head_d, b695.head_h),
            (Some(5.0), 13.0, 4.0)
        );
    }
}
