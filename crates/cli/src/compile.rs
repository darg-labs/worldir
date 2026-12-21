//! One compile, shared by every command and by the MCP server, so they cannot drift.
//!
//! STEP bytes → L0 (parts, instances, faces) → L1 (holes and shafts per part) → identity per part
//! (pluggable, see [`crate::identity`]) → L2 (coaxial relations, fastener stacks, bearing seats).
//! L3 and the robot outputs are derived from this in [`crate::ops`] and [`crate::report`].

use crate::identity::{Evidence, Identity, IdentityProvider};
use anyhow::{Context, Result};
use eir::{EntityId, Hole, Kind, Ref};
use passes::geom::CompileOpts;
use passes::interfaces::{IfaceInput, IfaceStats, PartRole, L2};
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::path::Path;

/// Options for one compile.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Benchmark mode: drop every name at the parser (ADR-0007).
    pub strip_names: bool,
}

/// A compiled assembly, with every layer the commands serve.
pub struct Compiled {
    /// File name only, never a path: outputs must not leak where a file lived.
    pub source: String,
    pub bytes: usize,
    /// blake3 of the file bytes, hex.
    pub blake3: String,
    pub header: step::Header,
    pub parse: step::ParseStats,
    pub l0: passes::geom::L0,
    /// Part id → bores (L1 holes), in the part's frame.
    pub holes: BTreeMap<EntityId, Vec<Hole>>,
    /// Part id → shafts (external cylinders), in the part's frame.
    pub shafts: BTreeMap<EntityId, Vec<Hole>>,
    pub measured: BTreeMap<EntityId, catalog::Measured>,
    /// Part id → identity, where a provider answered.
    pub identity: BTreeMap<EntityId, Identity>,
    pub l2: L2,
    pub stats: IfaceStats,
    pub hole_stats: passes::HoleStats,
    /// Instance id → instance.
    pub instances: BTreeMap<EntityId, eir::Instance>,
    /// Part id → part.
    pub parts: BTreeMap<EntityId, eir::Part>,
    /// Providers consulted, in order.
    pub providers: Vec<&'static str>,
}

impl Compiled {
    pub fn role_counts(&self) -> [usize; 4] {
        [
            PartRole::Bolt,
            PartRole::Nut,
            PartRole::Washer,
            PartRole::Bearing,
        ]
        .map(|want| self.identity.values().filter(|i| i.role == want).count())
    }

    pub fn part_of_instance(&self, inst: &Ref) -> Option<&eir::Part> {
        let i = self.instances.get(&inst.id)?;
        self.parts.get(&i.part.id)
    }

    /// A human label for a part where names were kept: its first label, occurrence suffix stripped.
    pub fn part_label(&self, part: EntityId) -> Option<String> {
        self.parts
            .get(&part)?
            .labels
            .first()
            .map(|l| eir::label::strip_occurrence_suffix(&l.text))
    }
}

pub fn compile_file(
    path: &Path,
    ident: &dyn IdentityProvider,
    providers: Vec<&'static str>,
    opts: &Options,
) -> Result<Compiled> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let source = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "input.step".into());
    compile_bytes(&bytes, &source, ident, providers, opts)
}

pub fn compile_bytes(
    bytes: &[u8],
    source: &str,
    ident: &dyn IdentityProvider,
    providers: Vec<&'static str>,
    opts: &Options,
) -> Result<Compiled> {
    let blake = blake3::hash(bytes);
    let (header, table, parse) = step::parse(bytes).context("parsing STEP")?;
    let l0 = passes::compile_l0(
        &header,
        &table,
        &CompileOpts {
            source_id: source.to_owned(),
            blob_hash: *blake.as_bytes(),
            strip_names: opts.strip_names,
        },
    );
    // Real bounding vertices per face. Without them every hole depth is 0, through/blind is
    // Unknown and grip length is meaningless: the whole of L2 rests on these spans.
    let vp = passes::verts_by_part(&table, &l0);
    let cp = passes::circles_by_part(&table, &l0);

    let mut faces_by_part: FxHashMap<EntityId, Vec<eir::Face>> = FxHashMap::default();
    for f in &l0.faces {
        faces_by_part.entry(f.part.id).or_default().push(f.clone());
    }
    let empty = Vec::new();
    let no_verts: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut hstats = passes::HoleStats::default();

    let mut holes = BTreeMap::new();
    let mut shafts = BTreeMap::new();
    let mut measured = BTreeMap::new();
    let mut identity = BTreeMap::new();
    let mut parts = BTreeMap::new();

    // L2's inputs.
    let mut cylinders: FxHashMap<EntityId, Vec<Hole>> = FxHashMap::default();
    let mut part_map: FxHashMap<EntityId, eir::Part> = FxHashMap::default();
    let mut roles: FxHashMap<EntityId, PartRole> = FxHashMap::default();
    let mut ids: FxHashMap<EntityId, String> = FxHashMap::default();
    let mut lengths: FxHashMap<EntityId, f64> = FxHashMap::default();
    let mut threads: FxHashMap<EntityId, f64> = FxHashMap::default();
    let mut bearing_dims: FxHashMap<EntityId, (f64, f64, f64)> = FxHashMap::default();

    for p in &l0.parts {
        let faces = faces_by_part.get(&p.id).unwrap_or(&empty);
        let verts = vp.get(&p.id).unwrap_or(&no_verts);
        let circles: &[Vec<f64>] = cp.get(&p.id).map(|v| v.as_slice()).unwrap_or(&[]);
        let hs = passes::extract_holes(p, faces, verts, circles, &mut hstats);
        let ss = passes::holes::extract_shafts(p, faces, verts, circles, &mut hstats);
        let m: catalog::Measured = passes::measure(p, faces, verts).into();

        let id = ident.identify(&Evidence {
            part: p,
            measured: &m,
        });
        // Shafts enter L2 only for identified parts. A stack is a shaft through bores, so the
        // projector needs the screw's shank and the bearing's outer race; but every convex fillet
        // on a printed bracket is also a shaft, and admitting those floods L2 with relations
        // between rounds that happen to lie near each other.
        let mut both = hs.clone();
        if let Some(i) = &id {
            roles.insert(p.id, i.role);
            ids.insert(p.id, i.id.clone());
            if let Some(l) = i.length_mm {
                lengths.insert(p.id, l);
            }
            if let Some(t) = i.thread_mm {
                threads.insert(p.id, t);
            }
            if let Some(b) = i.bearing {
                bearing_dims.insert(p.id, b);
            }
            both.extend(ss.iter().cloned());
            identity.insert(p.id, i.clone());
        }
        cylinders.insert(p.id, both);
        holes.insert(p.id, hs);
        shafts.insert(p.id, ss);
        measured.insert(p.id, m);
        parts.insert(p.id, p.clone());
        part_map.insert(p.id, p.clone());
    }

    let mut stats = IfaceStats::default();
    let l2 = passes::project_interfaces(
        &IfaceInput {
            instances: &l0.instances,
            parts: &part_map,
            holes: &cylinders,
            roles: &roles,
            ids: &ids,
            bolt_lengths: &lengths,
            bolt_threads: &threads,
            bearing_dims: &bearing_dims,
        },
        &mut stats,
    );
    let instances = l0.instances.iter().map(|i| (i.id, i.clone())).collect();

    Ok(Compiled {
        source: source.to_owned(),
        bytes: bytes.len(),
        blake3: blake.to_hex().to_string(),
        header,
        parse,
        l0,
        holes,
        shafts,
        measured,
        identity,
        l2,
        stats,
        hole_stats: hstats,
        instances,
        parts,
        providers,
    })
}

/// The determinism aggregate: blake3 over every part's `(shape hash, face count)` in emission
/// order, truncated to 128 bits. Two compiles of the same bytes must produce the same value.
pub fn aggregate(l0: &passes::geom::L0) -> String {
    let mut agg = blake3::Hasher::new();
    for p in &l0.parts {
        agg.update(&p.shape_hash.0);
        agg.update(&p.n_faces.to_le_bytes());
    }
    agg.finalize().to_hex()[..32].to_owned()
}

/// Entity id as the 32-hex-digit form every output uses.
pub fn hex(id: EntityId) -> String {
    id.to_string()
}

/// Which kind an id names, from its kind byte.
pub fn kind_of(id: EntityId) -> Option<Kind> {
    use Kind::*;
    [
        Document,
        Part,
        Instance,
        Face,
        Edge,
        Vertex,
        Hole,
        Fillet,
        Chamfer,
        Pocket,
        Thread,
        Contact,
        Coaxial,
        FastenerStack,
        BearingSeat,
        Joint,
        Precedence,
        Subassembly,
        StandardPart,
        Material,
        Diagnostic,
    ]
    .into_iter()
    .find(|k| *k as u8 == id.kind_byte())
}
