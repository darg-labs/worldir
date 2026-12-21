//! Finding the standard-part tables without the binary carrying them.
//!
//! The fastener tables the matcher reads are FreeCAD FastenersWB `FsData/*.csv`, which are
//! GPL-2.0. Embedding them would make this MIT/Apache binary a derived work of GPL data, so the
//! binary ships none of them: `scripts/fetch-catalog.sh` downloads a pinned copy, checked by
//! SHA256, into a cache directory, and this module finds it. The ISO 15 bearing boundary
//! dimensions are plain dimension data and are compiled in.
//!
//! **The binary never touches the network.** If no tables are found the compile still runs:
//! fastener identity abstains, bearings remain identifiable, and every output says so.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Where the fetch script puts the tables when nobody says otherwise.
pub fn default_dir() -> PathBuf {
    if let Ok(d) = std::env::var("WORLDIR_CATALOG_DIR") {
        return PathBuf::from(d);
    }
    let cache = std::env::var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|_| PathBuf::from(".cache"));
    cache.join("worldir").join("catalog")
}

/// What was loaded, stated on every output so a reader knows what identity could and could not see.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CatalogStatus {
    /// The directory read, if any.
    pub dir: Option<String>,
    /// Table files found and loaded.
    pub tables: usize,
    /// Concrete catalogue entries after expanding sizes over the length series.
    pub entries: usize,
    /// Families loaded, e.g. `iso4762`.
    pub families: Vec<String>,
    /// blake3 over the table files read (hex), so a result can name the catalogue it used.
    pub digest: Option<String>,
    /// Set when fastener identity cannot run and will abstain.
    pub note: Option<String>,
}

/// Load the catalogue from `explicit`, or the default directory, or nothing.
///
/// An explicit directory that does not exist is an error: the caller asked for something specific.
/// A missing default directory is not: the compile runs with bearings only and says so.
pub fn load(explicit: Option<&Path>) -> Result<(catalog::Catalog, CatalogStatus)> {
    let dir = match explicit {
        Some(d) => {
            anyhow::ensure!(
                d.is_dir(),
                "catalogue directory {} does not exist",
                d.display()
            );
            Some(d.to_path_buf())
        }
        None => {
            let d = default_dir();
            d.is_dir().then_some(d)
        }
    };
    let (cat, tables, digest) = match &dir {
        Some(d) => {
            let files = catalog::read_tables(d)
                .with_context(|| format!("reading catalogue tables in {}", d.display()))?;
            let digest = (!files.is_empty()).then(|| {
                let b = catalog::catalog_digest(files.iter().map(|(n, b)| (n.as_str(), b)));
                b.iter().map(|x| format!("{x:02x}")).collect::<String>()
            });
            let n = files.len();
            let cat = catalog::load_from_files(files)
                .with_context(|| format!("loading catalogue from {}", d.display()))?;
            (cat, n, digest)
        }
        None => (
            catalog::load_from_files(Vec::<(String, Vec<u8>)>::new())?,
            0,
            None,
        ),
    };
    let families: Vec<String> = cat.family_ids().into_iter().map(str::to_owned).collect();
    let note = (tables == 0).then(|| {
        "No fastener tables found, so standard fastener identity abstains (bearings are compiled \
         in and still identified). Run scripts/fetch-catalog.sh, or pass --catalog DIR."
            .to_owned()
    });
    Ok((
        cat.clone(),
        CatalogStatus {
            dir: dir.map(|d| d.display().to_string()),
            tables,
            entries: cat.len(),
            families,
            digest,
            note,
        },
    ))
}
