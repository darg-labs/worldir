//! Loader for FreeCAD FastenersWB `FsData/*.csv` dimension tables (LGPL-2.1, fetched by `scripts/fetch-catalog.sh`, never vendored).
//!
//! These are the highest-value catalogue data available openly: ~60 machine-readable ISO / DIN /
//! ASME tables. Format per file:
//!
//! ```text
//! "ISO4762def"                                  <- table name
//! "Dia","P","b","dk_max",...,"k",...             <- column headers
//! "M3",0.5,18.0,5.5,...,3.0,...                  <- dimension rows
//! "M3","5","30"                                  <- length-range rows (fewer columns)
//! ```
//!
//! Some files carry more than one dimension block (ISO 7380 has -1 and -2 variants). We take the
//! **first** row for a given designation and ignore later variants, because the matcher needs one
//! canonical size per designation and the variants differ by fractions of a millimetre — well
//! inside the tolerance band. That is a deliberate simplification, not an oversight.

use crate::{Catalog, PartKind, SizeSpec};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// Which columns of a table carry the dimensions we need.
struct Spec {
    family_id: &'static str,
    standard: &'static str,
    kind: PartKind,
    file: &'static str,
    /// Header name for head / across-flats diameter.
    head_d: &'static str,
    /// Header name for head height (nut thickness).
    head_h: &'static str,
}

/// The families the matcher knows.
///
/// The first five cover the overwhelming majority of fasteners in the desktop-machine corpus
/// (measured on Voron 2.4 — SHCS/BHCS/FHCS account for 415 of 795 labelled instances, nuts a
/// further 220). The rest were added once the standards catalogue turned out to be the mechanism
/// that carries identification **across vendors** — 70.6% on the Sovol SV06, against 0% for the
/// shape hash — which makes family coverage load-bearing rather than a nicety.
///
/// Adding a family widens the candidate pool, and breadth without discrimination has hurt this
/// system's precision before. Two judgements follow from that:
///
/// **The admission rule, arrived at by breaking it twice.** A family may be added only if it is
/// distinguishable from every already-loaded family **at every size**, on the dimensions the
/// matcher actually measures — overall length, thread diameter, and widest cross extent. Not on
/// the dimensions its table happens to contain.
///
/// * **DIN 934 (hex nut) is excluded, and it is the subtler case.** It genuinely differs from
///   ISO 4032 — an M5 is 4.00 mm thick against 4.70 — which looked like grounds to load it as its
///   own family. But a nut has no length term to score on, and at M3 both tables give across-flats
///   5.5, so both predict 6.35 mm across corners and **nothing separates them**. Voron 0.2 fell
///   97.5% → 72.8%, twenty M3 hex nuts lost to `din934` on alphabetical order. Distinguishable at
///   one size is not distinguishable; the label alias to ISO 4032 is restored, and the thickness
///   difference is recorded here rather than acted on.
///
/// * **ISO 1207 (slotted cheese head) is excluded on measurement, not on principle.** Loading it
///   cost Voron 2.4 T1 98.6% → 64.1%, all 148 new failures naming it: a cheese-head M3×9 is
///   9 + 2.0 = 11.00 mm overall with a Ø5.5 head, and an ISO 4762 M3×8 is 8 + 3.0 = 11.00 mm with
///   a Ø5.5 head. **Every dimension the matcher measures agrees**, so the tie fell to alphabetical
///   order and `iso1207` won it.
///
///   This is a different limit from duplication and it refines the breadth rule: exactness of the
///   *table* is not enough, because two exact entries can still be indistinguishable under the
///   dimensions actually *measured*. A round-headed family sharing ISO 4762's head diameter cannot
///   be admitted until head height is measured separately from overall length.
///
/// * **Most of the unloaded tables are dimensional duplicates**, which is not obvious from the
///   file count. Measured on the M5 row, ISO 4017, ISO 4014, ISO 4016, ISO 4018, ISO 8676,
///   ISO 8765, DIN 933 and DIN 961 all give across-flats 8.0 and head height 3.5 — one head, eight
///   standard numbers, differing in thread length, pitch or tolerance class, none of which a
///   bounding box can see. Loading them would add seven indistinguishable duplicate candidates for
///   every size: pure precision loss with no recall gain. Only ISO 4017 is loaded.
/// * Thin nuts (ISO 4035) and nyloc nuts (ISO 7040) reuse `HexNut` rather than earning their own
///   kind, because they differ from ISO 4032 only in thickness, which the table already carries.
const SPECS: &[Spec] = &[
    Spec {
        family_id: "iso4762",
        standard: "ISO 4762",
        kind: PartKind::Shcs,
        file: "iso4762def.csv",
        head_d: "dk_max",
        head_h: "k",
    },
    Spec {
        family_id: "iso7380",
        standard: "ISO 7380",
        kind: PartKind::Bhcs,
        file: "iso7380def.csv",
        head_d: "dk",
        head_h: "k",
    },
    Spec {
        family_id: "iso10642",
        standard: "ISO 10642",
        kind: PartKind::Fhcs,
        file: "iso10642def.csv",
        head_d: "dk_theo",
        // ISO 10642 has no `k` column; the countersunk head height is `csh_height`.
        head_h: "csh_height",
    },
    Spec {
        family_id: "iso4032",
        standard: "ISO 4032",
        kind: PartKind::HexNut,
        file: "iso4032def.csv",
        head_d: "s_nom",
        head_h: "m",
    },
    Spec {
        family_id: "iso7089",
        standard: "ISO 7089",
        kind: PartKind::Washer,
        file: "iso7089def.csv",
        head_d: "d2_max",
        head_h: "h",
    },
    // The LARGE washer. Distinct from ISO 7089 in outside diameter only, which is exactly the
    // dimension a match turns on — an ISO 7093 M3 is Ø9.0 against ISO 7089's Ø7.0. This is the
    // family whose absence forced `parse_label` to abstain on Sovol's `GB/T 96.1` labels.
    Spec {
        family_id: "iso7093",
        standard: "ISO 7093",
        kind: PartKind::Washer,
        file: "iso7093def.csv",
        head_d: "d2_max",
        head_h: "h",
    },
    Spec {
        family_id: "iso4017",
        standard: "ISO 4017",
        kind: PartKind::HexBolt,
        file: "iso4017head.csv",
        // `s` is across-flats; `expected_max_extent` converts to across-corners for the bbox.
        head_d: "s",
        head_h: "k",
    },
    Spec {
        family_id: "iso7045",
        standard: "ISO 7045",
        kind: PartKind::PanHead,
        file: "iso7045def.csv",
        head_d: "dk_max",
        head_h: "k",
    },
    Spec {
        family_id: "iso4035",
        standard: "ISO 4035",
        kind: PartKind::HexNut,
        file: "iso4035def.csv",
        head_d: "s_nom",
        head_h: "m",
    },
    Spec {
        family_id: "iso7040",
        standard: "ISO 7040",
        kind: PartKind::HexNut,
        file: "iso7040def.csv",
        head_d: "s_max",
        head_h: "h_max",
    },
    // Low-head socket cap screw. Same head DIAMETER as ISO 4762 (M5: 8.5) and a different head
    // HEIGHT (3.5 vs 5.0), which is exactly the dimension that separates them in a bounding box.
    Spec {
        family_id: "din6912",
        standard: "DIN 6912",
        kind: PartKind::Shcs,
        file: "din6912def.csv",
        head_d: "dk_max",
        head_h: "k",
    },
    // Knurled thumb screw. In the corpus: Sovol's `GB835-M3X18 Flat head knurled thumb screws`,
    // which previously had no family to resolve against at all.
    Spec {
        family_id: "din653",
        standard: "DIN 653",
        kind: PartKind::PanHead,
        file: "din653def.csv",
        head_d: "dk_max",
        head_h: "k_nom_max",
    },
];

/// Minimal CSV field splitter for these files: comma-separated, optional double quotes, no
/// embedded commas inside quotes anywhere in the corpus.
fn fields(line: &str) -> Vec<String> {
    line.split(',')
        .map(|f| f.trim().trim_matches('"').to_owned())
        .collect()
}

/// Parse a thread designation (`"M3"`, `"M2.5"`) to its nominal diameter in mm.
pub fn thread_diameter(designation: &str) -> Option<f64> {
    designation
        .trim()
        .strip_prefix('M')?
        .split('x')
        .next()?
        .parse()
        .ok()
}

/// Parse one FsData table into size specs.
fn parse_table(text: &str, spec: &Spec) -> Vec<SizeSpec> {
    // Some files stack several block names before the header — `iso1207def.csv` opens with
    // `"ISO1207def"` then `"ISO14580def"`, and `iso4026def.csv` with three. Assuming exactly one
    // name line read a block name as the header and silently produced zero sizes. Find the header
    // by its content instead: it is the first row whose leading field is the designation column.
    let mut lines = text.lines().filter(|l| !l.trim().is_empty()).peekable();
    let mut headers = Vec::new();
    for l in lines.by_ref() {
        let f = fields(l);
        if f.first().is_some_and(|c| c.eq_ignore_ascii_case("dia")) {
            headers = f;
            break;
        }
    }
    if headers.is_empty() {
        return Vec::new();
    }
    let col = |name: &str| headers.iter().position(|h| h == name);
    let (Some(i_d), Some(i_h)) = (col(spec.head_d), col(spec.head_h)) else {
        return Vec::new();
    };

    let mut dims: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut ranges: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();

    for line in lines {
        let f = fields(line);
        if f.len() < 2 {
            continue;
        }
        let desig = f[0].clone();
        if thread_diameter(&desig).is_none() {
            continue;
        }
        // A length-range row is short and its two values are both plain numbers.
        if f.len() == 3 {
            if let (Ok(lo), Ok(hi)) = (f[1].parse::<f64>(), f[2].parse::<f64>()) {
                ranges.insert(desig, (lo, hi));
            }
            continue;
        }
        if f.len() <= i_d.max(i_h) {
            continue;
        }
        let (Ok(hd), Ok(hh)) = (f[i_d].parse::<f64>(), f[i_h].parse::<f64>()) else {
            continue;
        };
        // First variant wins — see the module note on multi-block files.
        if let std::collections::btree_map::Entry::Vacant(v) = dims.entry(desig.clone()) {
            order.push(desig);
            v.insert((hd, hh));
        }
    }

    order
        .into_iter()
        .filter_map(|d| {
            let (head_d, head_h) = *dims.get(&d)?;
            let thread_d = thread_diameter(&d)?;
            let len_range = if spec.kind.has_length() {
                ranges.get(&d).copied()
            } else {
                None
            };
            Some(SizeSpec {
                designation: d,
                thread_d,
                head_d,
                head_h,
                len_range,
                bore: None,
            })
        })
        .collect()
}

/// Add one table's family to `cat`, naming the table as `shown` if it parses to nothing.
fn add_table(
    cat: &mut Catalog,
    spec: &Spec,
    shown: &dyn std::fmt::Display,
    text: &str,
) -> Result<()> {
    let sizes = parse_table(text, spec);
    if sizes.is_empty() {
        // A file that is present but yields nothing means the column names in SPECS no longer
        // match its header. A silent zero here cost 44 parts of benchmark coverage before it
        // was noticed, so fail loudly instead.
        anyhow::bail!(
            "{shown} parsed to zero sizes — column names '{}'/'{}' do not match its header",
            spec.head_d,
            spec.head_h
        );
    }
    cat.add_family(spec.family_id, spec.standard, spec.kind, sizes);
    Ok(())
}

/// Bearings are not in FastenersWB — those tables are screws and nuts. ISO 15 boundary
/// dimensions are compiled in.
fn with_bearings(mut cat: Catalog) -> Catalog {
    cat.add_family(
        "iso15",
        "ISO 15",
        crate::PartKind::Bearing,
        crate::bearings::size_specs(),
    );
    cat
}

/// Load every known family from a directory of FsData CSVs.
///
/// Missing files are skipped rather than fatal: the catalogue is useful with a subset, and a
/// partial fetch should degrade the score rather than fail the run.
pub fn load_dir(dir: impl AsRef<Path>) -> Result<Catalog> {
    let dir = dir.as_ref();
    let mut cat = Catalog::default();
    for spec in SPECS {
        let path = dir.join(spec.file);
        if !path.exists() {
            continue;
        }
        let text =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        add_table(&mut cat, spec, &path.display(), &text)?;
    }
    Ok(with_bearings(cat))
}

/// The table files [`load_dir`] reads from `dir`, as `(file name, bytes)` in family order.
///
/// What a caller reads instead of a path when it has to name, store or ship the catalogue it
/// compiled against: [`load_from_files`] builds the same catalogue from them, and
/// [`catalog_digest`] names them.
pub fn read_tables(dir: impl AsRef<Path>) -> Result<Vec<(String, Vec<u8>)>> {
    let dir = dir.as_ref();
    let mut tables = Vec::new();
    for spec in SPECS {
        let path = dir.join(spec.file);
        if !path.exists() {
            continue;
        }
        let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        tables.push((spec.file.to_owned(), bytes));
    }
    Ok(tables)
}

/// Load every known family from table files already in memory, by file name.
///
/// The catalogue [`load_dir`] builds from a directory holding the same files: a known table that
/// is absent is skipped, one that parses to nothing is an error, and a name no family reads is
/// ignored, as a stray file in the directory is. A name given twice is refused, because which of
/// the two to read would be a guess.
pub fn load_from_files<N, B>(files: impl IntoIterator<Item = (N, B)>) -> Result<Catalog>
where
    N: AsRef<str>,
    B: AsRef<[u8]>,
{
    let mut by_name: BTreeMap<String, B> = BTreeMap::new();
    for (name, bytes) in files {
        if by_name.insert(name.as_ref().to_owned(), bytes).is_some() {
            anyhow::bail!("catalogue file {} is given twice", name.as_ref());
        }
    }
    let mut cat = Catalog::default();
    for spec in SPECS {
        let Some(bytes) = by_name.get(spec.file) else {
            continue;
        };
        let text =
            std::str::from_utf8(bytes.as_ref()).with_context(|| format!("read {}", spec.file))?;
        add_table(&mut cat, spec, &spec.file, text)?;
    }
    Ok(with_bearings(cat))
}

/// The identity of a set of catalogue files: blake3 over every `(name, bytes)`, in name order.
///
/// The same files give the same digest in any order, and any change to a name or a byte gives a
/// different one; every name and body is length-prefixed, so bytes cannot move between a name and
/// its contents unnoticed. It covers the files only: the ISO 15 bearings compiled into this crate
/// are versioned with the binary that loads them, not with the tables.
pub fn catalog_digest<N, B>(files: impl IntoIterator<Item = (N, B)>) -> [u8; 32]
where
    N: AsRef<str>,
    B: AsRef<[u8]>,
{
    let mut files: Vec<(N, B)> = files.into_iter().collect();
    files.sort_by(|a, b| (a.0.as_ref(), a.1.as_ref()).cmp(&(b.0.as_ref(), b.1.as_ref())));
    let mut hash = blake3::Hasher::new();
    hash.update(b"worldir.catalog-digest.v1");
    hash.update(&(files.len() as u64).to_le_bytes());
    for (name, bytes) in &files {
        for part in [name.as_ref().as_bytes(), bytes.as_ref()] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    }
    *hash.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISO4762: &str = r#""ISO4762def"
"Dia","P","b","dk_max","da","ds_min","e","lf","k","r","s_mean","t","v","dw","w"
"M2",0.4,16.0,3.8,2.6,1.86,1.73,0.51,2.0,0.1,1.56,1.0,0.2,3.48,0.55
"M3",0.5,18.0,5.5,3.6,2.86,2.87,0.51,3.0,0.1,2.56,1.3,0.3,5.07,1.15
"M5",0.8,22.0,8.5,5.7,4.82,4.58,0.6,5.0,0.2,4.06,2.5,0.5,8.03,1.9
"M2","4","20"
"M3","5","30"
"M5","8","50"
"#;

    fn shcs_spec() -> Spec {
        Spec {
            family_id: "iso4762",
            standard: "ISO 4762",
            kind: PartKind::Shcs,
            file: "iso4762def.csv",
            head_d: "dk_max",
            head_h: "k",
        }
    }

    #[test]
    fn parses_dimensions_and_length_ranges() {
        let sizes = parse_table(ISO4762, &shcs_spec());
        assert_eq!(sizes.len(), 3);
        let m3 = sizes.iter().find(|s| s.designation == "M3").unwrap();
        assert_eq!(m3.thread_d, 3.0);
        assert_eq!(m3.head_d, 5.5);
        assert_eq!(m3.head_h, 3.0);
        assert_eq!(m3.len_range, Some((5.0, 30.0)));
    }

    #[test]
    fn thread_designations_parse() {
        assert_eq!(thread_diameter("M3"), Some(3.0));
        assert_eq!(thread_diameter("M2.5"), Some(2.5));
        assert_eq!(thread_diameter("M10"), Some(10.0));
        // Combined designations appear in some tables.
        assert_eq!(thread_diameter("M3x8"), Some(3.0));
        assert_eq!(thread_diameter("Dia"), None);
        assert_eq!(thread_diameter("1/4"), None);
    }

    #[test]
    fn a_multi_block_table_keeps_only_the_first_variant() {
        // ISO 7380 ships -1 and -2 blocks; the matcher needs one canonical size per designation.
        let two_blocks = r#""ISO7380def"
"Dia","P","b","a","da","dk","dk_mean","s_mean","t_min","r","k","e","w"
"M3",0.5,18.0,1.0,3.6,5.7,5.5,2.03,1.04,0.1,1.65,2.3,0.2
"M3",0.5,18.0,0.7,3.6,5.2,6.9,2.03,1.04,0.1,1.65,2.3,0.2
"M3","6","30"
"#;
        let spec = Spec {
            family_id: "iso7380",
            standard: "ISO 7380",
            kind: PartKind::Bhcs,
            file: "x",
            head_d: "dk",
            head_h: "k",
        };
        let sizes = parse_table(two_blocks, &spec);
        assert_eq!(sizes.len(), 1);
        assert_eq!(sizes[0].head_d, 5.7, "first variant wins");
    }

    #[test]
    fn an_unknown_column_name_yields_no_sizes_rather_than_wrong_ones() {
        let spec = Spec {
            family_id: "x",
            standard: "X",
            kind: PartKind::Shcs,
            file: "x",
            head_d: "nope",
            head_h: "k",
        };
        assert!(parse_table(ISO4762, &spec).is_empty());
    }

    #[test]
    fn builds_a_catalog_with_expandable_lengths() {
        let mut cat = Catalog::default();
        cat.add_family(
            "iso4762",
            "ISO 4762",
            PartKind::Shcs,
            parse_table(ISO4762, &shcs_spec()),
        );
        assert!(cat.get("iso4762:M3x8").is_some());
        assert_eq!(cat.get("iso4762:M3x8").unwrap().overall_length(), 11.0);
        // M2 range is 4..20, so 25 must not exist.
        assert!(cat.get("iso4762:M2x25").is_none());
    }

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("worldir-catalog-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn assert_same_catalog(a: &Catalog, b: &Catalog) {
        assert_eq!(a.entries, b.entries);
        assert_eq!(a.family_ids(), b.family_ids());
    }

    #[test]
    fn tables_in_memory_load_the_catalogue_their_directory_does() {
        let dir = scratch_dir("files");
        std::fs::write(dir.join("iso4762def.csv"), ISO4762).unwrap();
        // Not a table: the directory loader never reads it, and neither does this.
        std::fs::write(dir.join("README.md"), "not a table").unwrap();

        let tables = read_tables(&dir).unwrap();
        assert_eq!(
            tables.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["iso4762def.csv"]
        );
        let from_dir = load_dir(&dir).unwrap();
        assert!(from_dir.get("iso4762:M3x8").is_some() && from_dir.get("iso15:625").is_some());
        assert_same_catalog(&load_from_files(tables.clone()).unwrap(), &from_dir);
        let with_stray = tables
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .chain([("README.md", b"not a table".as_slice())]);
        assert_same_catalog(&load_from_files(with_stray).unwrap(), &from_dir);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_table_given_twice_or_parsing_to_nothing_is_refused_by_name() {
        let twice = load_from_files([("iso4762def.csv", ISO4762), ("iso4762def.csv", ISO4762)]);
        assert!(twice.unwrap_err().to_string().contains("given twice"));
        let empty = load_from_files([("iso4762def.csv", "\"Dia\",\"nope\"\n")]).unwrap_err();
        assert!(
            empty
                .to_string()
                .contains("iso4762def.csv parsed to zero sizes"),
            "{empty}"
        );
    }

    #[test]
    fn the_digest_names_the_files_in_whatever_order_they_come() {
        let files: [(&str, &[u8]); 2] = [("iso4762def.csv", b"one"), ("iso7380def.csv", b"two")];
        assert_eq!(catalog_digest(files), catalog_digest([files[1], files[0]]));
        // A changed byte, a renamed file, a file fewer, or bytes moved from a name into its
        // contents: each is a different catalogue.
        for other in [
            vec![files[0], ("iso7380def.csv", b"twO".as_slice())],
            vec![files[0], ("iso7089def.csv", b"two".as_slice())],
            vec![files[0]],
        ] {
            assert_ne!(catalog_digest(files), catalog_digest(other));
        }
        assert_ne!(
            catalog_digest([("ab", b"c".as_slice())]),
            catalog_digest([("a", b"bc".as_slice())])
        );
    }

    #[test]
    fn a_missing_directory_still_yields_the_compiled_in_bearings() {
        // Fastener tables come from FastenersWB on disk; ISO 15 boundary dimensions are compiled
        // in, so a missing corpus degrades to bearings-only rather than to nothing.
        let cat = load_dir("/nonexistent/path/xyz").unwrap();
        assert!(!cat.is_empty());
        assert_eq!(cat.kinds(), vec![PartKind::Bearing]);
        assert!(cat.get("iso15:625").is_some());
    }
}
