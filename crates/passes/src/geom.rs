//! L0 GEOM — the `parse`, `assembly-tree` and `topo` passes.
//!
//! Walks the STEP product structure to recover parts, their occurrences and their faces:
//!
//! ```text
//! SHAPE_DEFINITION_REPRESENTATION ─┬─▶ PRODUCT_DEFINITION_SHAPE ─▶ PRODUCT_DEFINITION
//!                                  │        ─▶ PRODUCT_DEFINITION_FORMATION ─▶ PRODUCT (label)
//!                                  └─▶ SHAPE_REPRESENTATION ─▶ items ─▶ MANIFOLD_SOLID_BREP
//!                                                                      ─▶ CLOSED_SHELL ─▶ faces
//!
//! NEXT_ASSEMBLY_USAGE_OCCURRENCE(.., parent_pd, child_pd, ..)   → the assembly edges
//! CONTEXT_DEPENDENT_SHAPE_REPRESENTATION → ITEM_DEFINED_TRANSFORMATION → the placement
//! ```

use crate::topo::{face_bbox, faces_of_item, EMPTY_BBOX};
use eir::{
    Determined, Document, EntityId, Face, FrameKind, Instance, Kind, LengthUnit, Part, RawLabel,
    Ref, ShapeHash, ShapeHasher, SurfaceKind, SurfaceParams,
};
use rustc_hash::{FxHashMap, FxHashSet};
use step::{compose, EntityTable, Header, Placement, IDENTITY};

/// The compiled L0 layer for one document.
#[derive(Debug, Default)]
pub struct L0 {
    pub document: Option<Document>,
    pub parts: Vec<Part>,
    pub instances: Vec<Instance>,
    pub faces: Vec<Face>,
    /// Source STEP entity id for each emitted face, parallel to `faces`.
    ///
    /// Provenance back to the file, and the handle any later pass needs to re-walk a face's
    /// bounding edges without L0 having to carry every vertex.
    pub face_src: Vec<u32>,
    /// Diagnostics raised during the walk. Never a panic, never a dropped part.
    pub diagnostics: Vec<String>,
}

impl L0 {
    /// Counts of each [`SurfaceKind`] across all faces — the measurement behind ADR-0003.
    pub fn surface_histogram(&self) -> [u32; 8] {
        let mut h = [0u32; 8];
        for f in &self.faces {
            h[f.kind as usize] += 1;
        }
        h
    }

    /// Fraction of faces whose parameters are readable straight from the file.
    pub fn analytic_fraction(&self) -> f64 {
        if self.faces.is_empty() {
            return 0.0;
        }
        let n = self.faces.iter().filter(|f| f.kind.is_analytic()).count();
        n as f64 / self.faces.len() as f64
    }
}

/// Options for the L0 compile.
#[derive(Debug, Clone)]
pub struct CompileOpts {
    pub source_id: String,
    pub blob_hash: [u8; 32],
    /// Benchmark mode: drop every name before any pass runs, so nothing downstream can read
    /// what it is being asked to recover. Enforced here, at the parser boundary — see ADR-0007.
    pub strip_names: bool,
}

impl Default for CompileOpts {
    fn default() -> Self {
        CompileOpts {
            source_id: "unknown".into(),
            blob_hash: [0; 32],
            strip_names: false,
        }
    }
}

/// A product definition and everything we recovered about it.
struct ProductNode {
    label: Option<String>,
    /// `SHAPE_REPRESENTATION` ids carrying this definition's geometry.
    reps: Vec<u32>,
    faces: Vec<u32>,
}

/// Compile a parsed STEP file to L0.
pub fn compile_l0(header: &Header, t: &EntityTable, opts: &CompileOpts) -> L0 {
    let mut out = L0::default();
    let units = step::length_unit(t);
    let scale = units.to_mm();

    // ---- product definitions → labels -------------------------------------------------------
    let mut nodes: FxHashMap<u32, ProductNode> = FxHashMap::default();
    for pd in t.of_type("PRODUCT_DEFINITION") {
        // PRODUCT_DEFINITION(id, description, formation, frame_of_reference)
        let label = pd
            .arg_ref(2)
            .and_then(|f| t.get(f))
            // PRODUCT_DEFINITION_FORMATION(id, description, of_product)
            .and_then(|f| f.arg_ref(2))
            .and_then(|p| step::product_label(t, p));
        nodes.insert(
            pd.id,
            ProductNode {
                label,
                reps: Vec::new(),
                faces: Vec::new(),
            },
        );
    }

    // ---- representation links ---------------------------------------------------------------
    // Many exporters (Autodesk's translation framework among them) do not put the B-Rep in the
    // SHAPE_REPRESENTATION named by SHAPE_DEFINITION_REPRESENTATION. That representation holds
    // only placements, and the solids live in a separate ADVANCED_BREP_SHAPE_REPRESENTATION
    // reached through a standalone SHAPE_REPRESENTATION_RELATIONSHIP:
    //
    //   SHAPE_REPRESENTATION_RELATIONSHIP('SRR','None', #shape_rep, #advanced_brep_shape_rep)
    //
    // Measured on Voron 2.4: 1,438 SHAPE_REPRESENTATION but 1,314 ADVANCED_BREP_SHAPE_
    // REPRESENTATION behind 1,314 relationships. Without following this link the walk finds no
    // geometry at all.
    //
    // The relationship is undirected in practice, so link both ways and follow whichever end we
    // did not arrive from. Complex REPRESENTATION_RELATIONSHIP instances (the assembly-transform
    // carriers) intern under their first type and are not picked up here.
    let mut rep_links: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for srr in t.of_type("SHAPE_REPRESENTATION_RELATIONSHIP") {
        let (Some(a), Some(b)) = (srr.arg_ref(2), srr.arg_ref(3)) else {
            continue;
        };
        rep_links.entry(a).or_default().push(b);
        rep_links.entry(b).or_default().push(a);
    }
    for v in rep_links.values_mut() {
        v.sort_unstable();
        v.dedup();
    }

    // ---- shape definitions → geometry -------------------------------------------------------
    // SHAPE_DEFINITION_REPRESENTATION(definition, used_representation)
    for sdr in t.of_type("SHAPE_DEFINITION_REPRESENTATION") {
        let (Some(defn), Some(rep)) = (sdr.arg_ref(0), sdr.arg_ref(1)) else {
            continue;
        };
        // definition is a PRODUCT_DEFINITION_SHAPE(name, description, definition)
        let Some(pd) = t.get(defn).and_then(|e| e.arg_ref(2)) else {
            continue;
        };
        if let Some(node) = nodes.get_mut(&pd) {
            node.reps.push(rep);
            if let Some(linked) = rep_links.get(&rep) {
                node.reps.extend(linked.iter().copied());
            }
        }
    }
    for node in nodes.values_mut() {
        node.reps.sort_unstable();
        node.reps.dedup();
    }

    for node in nodes.values_mut() {
        let mut seen = FxHashSet::default();
        for &rep in &node.reps {
            let Some(re) = t.get(rep) else { continue };
            // SHAPE_REPRESENTATION(name, items, context)
            let Some(items) = re.arg(1).and_then(|v| v.ref_list()) else {
                continue;
            };
            for item in items {
                faces_of_item(t, item, &mut node.faces, &mut seen);
            }
        }
        node.faces.sort_unstable();
        node.faces.dedup();
    }

    // ---- emit parts + faces -----------------------------------------------------------------
    // One Part per product definition that carries geometry. Canonical shape dedup (Phase 2)
    // collapses equivalent geometry across definitions; here identity is still per-definition.
    let mut pd_to_part: FxHashMap<u32, (Ref, ShapeHash)> = FxHashMap::default();
    let mut pds: Vec<u32> = nodes.keys().copied().collect();
    pds.sort_unstable(); // deterministic emission order
    let mut part_ord: u128 = 0;

    for pd in &pds {
        let node = &nodes[pd];
        if node.faces.is_empty() {
            continue;
        }

        let mut faces = Vec::with_capacity(node.faces.len());
        let mut hist = [0u32; 8];
        // Accumulated in source units, converted to mm once at the end.
        let mut raw_bbox = EMPTY_BBOX;

        // Face rows are built first so the shape hash can be computed over frame-invariant
        // descriptors derived from them; the part id is patched in afterwards.
        let mut face_rows: Vec<FaceRow> = Vec::new();
        for &fid in &node.faces {
            let Some(af) = step::advanced_face(t, fid) else {
                continue;
            };
            let Some(surf) = step::surface(t, af.surface_ref) else {
                continue;
            };
            let m = surf.placement;
            let params = scale_params(surf.params, scale);
            let axis = [
                m.origin[0] * scale,
                m.origin[1] * scale,
                m.origin[2] * scale,
                m.axis[0],
                m.axis[1],
                m.axis[2],
            ];
            hist[surf.kind as usize] += 1;

            // Bounds from vertices AND exact circular-edge extents. Vertices alone badly
            // under-cover rotationally-symmetric geometry — see topo::circle_bounds.
            face_bbox(t, fid, &mut raw_bbox);

            face_rows.push((
                surf.kind,
                params,
                axis,
                af.bounds.len() as u16,
                af.same_sense,
                fid,
            ));
        }

        let mut bbox = if raw_bbox[0] > raw_bbox[3] {
            [0.0; 6]
        } else {
            let mut b = raw_bbox;
            for v in b.iter_mut() {
                *v *= scale;
            }
            b
        };
        if !bbox.iter().all(|v| v.is_finite()) {
            bbox = [0.0; 6];
        }
        let shape_hash = canonical_hash(&face_rows, &bbox, &hist);
        // Stable emission order, so face ids are reproducible across compiles.
        face_rows.sort_by_key(face_key);
        let shard = shape_hash.shard();
        let part_id = EntityId::new(shard, Kind::Part, part_ord);
        let part_ref = Ref::new(Kind::Part, part_id);
        part_ord += 1;

        for (i, (kind, params, axis, n_loops, orientation, src)) in
            face_rows.into_iter().enumerate()
        {
            out.face_src.push(src);
            faces.push(Face {
                id: EntityId::new(shard, Kind::Face, (part_ord << 40) | i as u128),
                part: part_ref,
                kind,
                params,
                axis,
                area: Determined::NotComputed,
                orientation,
                n_loops,
            });
        }

        let n_faces = faces.len() as u32;
        let labels = match (&node.label, opts.strip_names) {
            (Some(l), false) => vec![RawLabel {
                text: l.clone(),
                source_id: opts.source_id.clone(),
                count: 1,
            }],
            _ => Vec::new(),
        };

        out.parts.push(Part {
            id: part_id,
            shape_hash,
            // Mass properties are a later pass; without them the frame is not yet determined.
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [
                (bbox[0] + bbox[3]) / 2.0,
                (bbox[1] + bbox[4]) / 2.0,
                (bbox[2] + bbox[5]) / 2.0,
            ],
            bbox,
            n_solids: 0,
            n_shells: 0,
            n_faces,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: hist,
            labels,
        });
        out.faces.extend(faces);
        pd_to_part.insert(*pd, (part_ref, shape_hash));
    }

    // ---- assembly tree ----------------------------------------------------------------------
    let transforms = nauo_transforms(t, scale);
    let mut children: FxHashMap<u32, Vec<(u32, u32)>> = FxHashMap::default(); // parent → (nauo, child)
    let mut is_child: FxHashSet<u32> = FxHashSet::default();
    for nauo in t.of_type("NEXT_ASSEMBLY_USAGE_OCCURRENCE") {
        // NAUO(id, name, description, relating_pd, related_pd, reference_designator)
        let (Some(parent), Some(child)) = (nauo.arg_ref(3), nauo.arg_ref(4)) else {
            continue;
        };
        children.entry(parent).or_default().push((nauo.id, child));
        is_child.insert(child);
    }
    for v in children.values_mut() {
        v.sort_unstable(); // deterministic traversal
    }

    let roots: Vec<u32> = {
        let mut r: Vec<u32> = nodes
            .keys()
            .copied()
            .filter(|pd| !is_child.contains(pd))
            .collect();
        r.sort_unstable();
        r
    };

    let mut inst_ord: u128 = 0;
    for root in roots {
        walk(
            t,
            root,
            None,
            None,
            IDENTITY,
            0,
            &children,
            &transforms,
            &nodes,
            &pd_to_part,
            opts,
            &mut inst_ord,
            &mut out,
        );
    }

    out.document = Some(Document {
        id: EntityId::new(0, Kind::Document, 0),
        source_id: opts.source_id.clone(),
        blob_hash: opts.blob_hash,
        schema: header.ap(),
        units,
        producer: header.originating_system.clone(),
        root: out
            .instances
            .first()
            .map(|i| Ref::new(Kind::Instance, i.id)),
        partial: false,
    });

    if units == LengthUnit::Unknown {
        out.diagnostics
            .push("length unit not declared; assumed millimetres".into());
    }
    if out.parts.is_empty() {
        out.diagnostics
            .push("no geometry-bearing product definitions found".into());
    }

    out
}

#[allow(clippy::too_many_arguments, clippy::only_used_in_recursion)]
fn walk(
    t: &EntityTable,
    pd: u32,
    parent: Option<Ref>,
    // Label of the nearest enclosing assembly node, geometry-bearing or not.
    enclosing: Option<&str>,
    xform: [f64; 12],
    depth: u16,
    children: &FxHashMap<u32, Vec<(u32, u32)>>,
    transforms: &FxHashMap<u32, [f64; 12]>,
    nodes: &FxHashMap<u32, ProductNode>,
    pd_to_part: &FxHashMap<u32, (Ref, ShapeHash)>,
    opts: &CompileOpts,
    ord: &mut u128,
    out: &mut L0,
) {
    // Deep or cyclic assembly structures exist in the wild; bound the recursion rather than
    // overflow the stack on a deep assembly.
    const MAX_DEPTH: u16 = 512;
    if depth > MAX_DEPTH {
        out.diagnostics.push(format!(
            "assembly depth exceeded {MAX_DEPTH} at #{pd}; subtree skipped"
        ));
        return;
    }

    let me = if let Some(&(part_ref, sh)) = pd_to_part.get(&pd) {
        let id = EntityId::new(sh.shard(), Kind::Instance, *ord);
        *ord += 1;
        let name = match (
            nodes.get(&pd).and_then(|n| n.label.as_ref()),
            opts.strip_names,
        ) {
            (Some(l), false) => Some(l.clone()),
            _ => None,
        };
        let assembly_label = match opts.strip_names {
            true => None,
            false => enclosing.map(str::to_owned),
        };
        out.instances.push(Instance {
            id,
            part: part_ref,
            parent,
            transform: xform,
            name,
            assembly_label,
            depth,
        });
        Some(Ref::new(Kind::Instance, id))
    } else {
        // A pure assembly node with no geometry of its own: it still parents its children.
        parent
    };

    let Some(kids) = children.get(&pd) else {
        return;
    };
    // This node is the enclosing assembly for everything beneath it, whether or not it carried
    // geometry of its own.
    let enclosing_for_kids = nodes
        .get(&pd)
        .and_then(|n| n.label.as_deref())
        .or(enclosing);
    for &(nauo, child) in kids {
        let local = transforms.get(&nauo).copied().unwrap_or(IDENTITY);
        walk(
            t,
            child,
            me,
            enclosing_for_kids,
            compose(&xform, &local),
            depth + 1,
            children,
            transforms,
            nodes,
            pd_to_part,
            opts,
            ord,
            out,
        );
    }
}

/// Recover the placement of each assembly occurrence.
///
/// `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(rep_relation, represented_product_relation)` links a
/// NAUO to a `REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION`, whose transformation operator is
/// an `ITEM_DEFINED_TRANSFORMATION(name, description, transform_item_1, transform_item_2)`. The
/// occurrence's placement is `item_2` expressed relative to `item_1`.
fn nauo_transforms(t: &EntityTable, scale: f64) -> FxHashMap<u32, [f64; 12]> {
    let mut out = FxHashMap::default();
    for cdsr in t.of_type("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
        let (Some(rel), Some(prr)) = (cdsr.arg_ref(0), cdsr.arg_ref(1)) else {
            continue;
        };
        // PRODUCT_DEFINITION_SHAPE(name, description, definition) where definition is the NAUO
        let Some(nauo) = t.get(prr).and_then(|e| e.arg_ref(2)) else {
            continue;
        };

        // The relationship is a complex instance; the parser flattened its arguments, so scan
        // for the ITEM_DEFINED_TRANSFORMATION rather than relying on a fixed index.
        let Some(re) = t.get(rel) else { continue };
        let idt = re
            .args
            .iter()
            .filter_map(|v| v.as_ref_id())
            .find(|&r| t.type_of(r) == Some("ITEM_DEFINED_TRANSFORMATION"));
        let Some(idt) = idt else { continue };
        let Some(ie) = t.get(idt) else { continue };

        let a = ie
            .arg_ref(2)
            .and_then(|p| step::placement(t, p))
            .unwrap_or_default();
        let b = ie
            .arg_ref(3)
            .and_then(|p| step::placement(t, p))
            .unwrap_or_default();
        out.insert(nauo, relative(a, b, scale));
    }
    out
}

/// The transform taking frame `a` to frame `b`: `inverse(a) ∘ b`, with translation in mm.
fn relative(a: Placement, b: Placement, scale: f64) -> [f64; 12] {
    let ma = a.to_matrix();
    let mb = b.to_matrix();
    // The rotation block is orthonormal, so its inverse is its transpose.
    let mut inv = [0.0f64; 12];
    for r in 0..3 {
        for c in 0..3 {
            inv[r * 4 + c] = ma[c * 4 + r];
        }
    }
    for r in 0..3 {
        inv[r * 4 + 3] = -(inv[r * 4] * ma[3] + inv[r * 4 + 1] * ma[7] + inv[r * 4 + 2] * ma[11]);
    }
    let mut m = compose(&inv, &mb);
    m[3] *= scale;
    m[7] *= scale;
    m[11] *= scale;
    m
}

fn scale_params(p: SurfaceParams, s: f64) -> SurfaceParams {
    match p {
        SurfaceParams::Cylinder { radius } => SurfaceParams::Cylinder { radius: radius * s },
        SurfaceParams::Sphere { radius } => SurfaceParams::Sphere { radius: radius * s },
        SurfaceParams::Cone { radius, half_angle } => SurfaceParams::Cone {
            radius: radius * s,
            half_angle,
        },
        SurfaceParams::Torus { major, minor } => SurfaceParams::Torus {
            major: major * s,
            minor: minor * s,
        },
        other => other,
    }
}

type FaceRow = (SurfaceKind, SurfaceParams, [f64; 6], u16, bool, u32);

/// The canonical shape hash — stages 1, 3, 4 and 5 of `docs/ir.md`, with stage 2
/// (frame canonicalisation) achieved by **invariance rather than alignment**.
///
/// # Why not align the frame
///
/// The spec's stage 2 diagonalises the inertia tensor and adopts its eigenvectors as the frame.
/// That needs mass properties, which is a later pass, and it is fragile for near-symmetric parts
/// where eigenvalues are close and eigenvectors jitter.
///
/// Instead every quantity fed to the hash is **already invariant** under rotation and
/// translation, so no frame needs choosing:
///
/// * surface kind and intrinsic parameters (radius, half-angle, major/minor) — invariant by
///   construction;
/// * `|p − c|`, the distance from each face's placement to the part's reference centre;
/// * `|cos θ|` between the face axis and the centre-to-face vector — absolute because a surface
///   axis has arbitrary sign;
/// * the **sorted** bbox extents, which absorb axis permutation (the `11.00×2.96×5.50` versus
///   `5.50×2.89×11.00` case measured on Voron `M3x8 SHCS`);
/// * the face-kind histogram and face count.
///
/// The descriptor multiset is sorted before hashing, so file entity ordering cannot leak in.
///
/// # The tradeoff, stated plainly
///
/// This is a *descriptor* hash, not a true canonical form. Two genuinely different parts sharing
/// every descriptor collide. That is the deliberate direction to err: a collision merges two
/// parts that look identical by every measure we have, while a split — the failure this
/// replaces — fragments one real part into many identities and destroys both the dedup ratio and
/// the label-vote supervision. Residual near-duplicate resolution is the geometry-fingerprint
/// ANN's job (`docs/ir.md`), not the hash's.
fn canonical_hash(rows: &[FaceRow], bbox: &[f64; 6], hist: &[u32; 8]) -> ShapeHash {
    let mut h = ShapeHasher::new();
    h.tag("part-v3").u32(rows.len() as u32);

    // Part-level invariants. Sorting the extents absorbs axis permutation between exporters.
    let mut dims = [bbox[3] - bbox[0], bbox[4] - bbox[1], bbox[5] - bbox[2]];
    dims.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    h.tag("bbox");
    for d in dims {
        h.length(d);
    }
    h.tag("hist");
    for k in hist {
        h.u32(*k);
    }

    // Reference centre. The bbox centre is frame-dependent as a *point*, but every quantity
    // measured against it below is not.
    let c = [
        (bbox[0] + bbox[3]) / 2.0,
        (bbox[1] + bbox[4]) / 2.0,
        (bbox[2] + bbox[5]) / 2.0,
    ];

    let mut descs: Vec<(u8, i64, i64, i64, u16, [f64; 3])> = Vec::with_capacity(rows.len());
    for (kind, params, axis, n_loops, _, _) in rows {
        let v = [axis[0] - c[0], axis[1] - c[1], axis[2] - c[2]];
        let d = [axis[3], axis[4], axis[5]];
        let dn = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let dir = if dn > 1e-12 {
            [d[0] / dn, d[1] / dn, d[2] / dn]
        } else {
            [0.0, 0.0, 1.0]
        };
        let along = v[0] * dir[0] + v[1] * dir[1] + v[2] * dir[2];

        // The placement origin is NOT geometrically meaningful for every surface type, and using
        // it naively was the dominant cause of hash splits:
        //
        //   * for a PLANE, the origin may sit anywhere *on* the plane;
        //   * for a CYLINDER or CONE, anywhere *along* the axis.
        //
        // Two exports of one part legitimately place these differently, so `|p − c|` varies for
        // identical geometry. The invariant is the perpendicular distance instead: to the plane
        // for a plane, to the axis line for a cylinder. For a sphere or torus the origin *is*
        // the centre, so the plain distance is already meaningful.
        let dist = match kind {
            SurfaceKind::Plane => along.abs(),
            SurfaceKind::Cylinder
            | SurfaceKind::Cone
            | SurfaceKind::Revolution
            | SurfaceKind::Extrusion => {
                let perp = [
                    v[0] - along * dir[0],
                    v[1] - along * dir[1],
                    v[2] - along * dir[2],
                ];
                (perp[0] * perp[0] + perp[1] * perp[1] + perp[2] * perp[2]).sqrt()
            }
            _ => (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(),
        };

        let (p1, p2) = match params {
            SurfaceParams::Cylinder { radius } | SurfaceParams::Sphere { radius } => (*radius, 0.0),
            SurfaceParams::Cone { radius, half_angle } => (*radius, *half_angle),
            SurfaceParams::Torus { major, minor } => (*major, *minor),
            _ => (0.0, 0.0),
        };
        descs.push((
            *kind as u8,
            eir::quantise(p1),
            eir::quantise(p2),
            eir::quantise(dist),
            *n_loops,
            v,
        ));
    }
    // Stage 4: a total order on the descriptor multiset, independent of entity numbering.
    descs.sort_by_key(|a| (a.0, a.1, a.2, a.3, a.4));
    for d in &descs {
        h.u8(d.0).i64(d.1).i64(d.2).i64(d.3).u32(d.4 as u32);
    }

    // Chirality. Every quantity above is a distance or a magnitude, so all of them survive
    // reflection — a left-hand and right-hand bracket hash identically. Measured on Voron 2.4:
    // several `X(Mirror)` pairs collided with their originals. Mirrored parts are genuinely
    // different parts; you cannot bolt a left bracket where a right one goes.
    //
    // One bit fixes it: the sign of the triple product of three face vectors chosen by the
    // reflection-invariant descriptor order. Reflection flips that sign; rotation and
    // translation do not.
    h.tag("chir").u8(chirality_bit(&descs));
    h.finish()
}

/// A single reflection-sensitive bit, or `0` when the shape is achiral, the determinant is too
/// near zero to be stable, **or the selecting descriptors are not unique**.
///
/// That last condition is the one that matters, and it cost a 66% split rate to find. The three
/// faces are chosen by position in the sorted descriptor list — but when several faces share an
/// identical descriptor, which of them lands at a given position is decided by the sort's
/// tie-break, i.e. by the file's entity ordering. Two exports of the same part then select
/// *different physical faces*, compute different triple products, and hash differently.
///
/// Measured: four instances of one part with identical face count, identical bounding box and
/// identical radii produced four distinct hashes for exactly this reason.
///
/// A duplicated selector means the shape has a symmetry at that descriptor, so its chirality is
/// not well defined from this evidence anyway. Abstaining costs only the mirror distinction, which
/// is the cheaper error by far.
#[allow(clippy::type_complexity)]
fn chirality_bit(descs: &[(u8, i64, i64, i64, u16, [f64; 3])]) -> u8 {
    if descs.len() < 3 {
        return 0;
    }
    let idx = [0, descs.len() / 2, descs.len() - 1];
    let key = |d: &(u8, i64, i64, i64, u16, [f64; 3])| (d.0, d.1, d.2, d.3, d.4);
    for i in idx {
        let k = key(&descs[i]);
        if descs.iter().filter(|d| key(d) == k).count() > 1 {
            return 0;
        }
    }
    let pick = [&descs[idx[0]], &descs[idx[1]], &descs[idx[2]]];
    let v: Vec<[f64; 3]> = pick.iter().map(|d| d.5).collect();
    let det = v[0][0] * (v[1][1] * v[2][2] - v[1][2] * v[2][1])
        - v[0][1] * (v[1][0] * v[2][2] - v[1][2] * v[2][0])
        + v[0][2] * (v[1][0] * v[2][1] - v[1][1] * v[2][0]);
    // Scale-relative threshold: a near-degenerate triple gives an unstable sign, and an unstable
    // bit would reintroduce splits. Abstaining costs only the chirality distinction.
    let scale = v
        .iter()
        .map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt())
        .fold(0.0f64, f64::max);
    let thresh = (scale * scale * scale) * 1e-3;
    if !det.is_finite() || det.abs() <= thresh {
        0
    } else if det > 0.0 {
        1
    } else {
        2
    }
}

/// Sort key giving faces a stable emission order independent of file entity numbering.
///
/// Uses only intrinsic parameters and the loop count, so it does not reintroduce the frame
/// dependence that [`canonical_hash`] exists to avoid.
fn face_key(f: &FaceRow) -> (u8, i64, u16) {
    let r = match f.1 {
        SurfaceParams::Cylinder { radius } | SurfaceParams::Sphere { radius } => radius,
        SurfaceParams::Cone { radius, .. } => radius,
        SurfaceParams::Torus { major, .. } => major,
        _ => 0.0,
    };
    (f.0 as u8, eir::quantise(r), f.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A two-part assembly: a plate and a pin, with the pin placed 20 mm along +X.
    const ASM: &str = r#"ISO-10303-21;
HEADER;
FILE_SCHEMA (('AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CARTESIAN_POINT('',(20.,0.,0.));
#6=AXIS2_PLACEMENT_3D('',#5,#2,#3);

#10=CYLINDRICAL_SURFACE('',#4,1.5);
#11=CARTESIAN_POINT('',(0.,0.,0.));
#12=CARTESIAN_POINT('',(0.,0.,8.));
#13=VERTEX_POINT('',#11);
#14=VERTEX_POINT('',#12);
#15=LINE('',#11,#60);
#16=EDGE_CURVE('',#13,#14,#15,.T.);
#17=ORIENTED_EDGE('',*,*,#16,.T.);
#18=EDGE_LOOP('',(#17));
#19=FACE_OUTER_BOUND('',#18,.T.);
#20=ADVANCED_FACE('',(#19),#10,.T.);
#21=CLOSED_SHELL('',(#20));
#22=MANIFOLD_SOLID_BREP('pin',#21);

#30=PLANE('',#4);
#31=ADVANCED_FACE('',(#19),#30,.T.);
#32=CLOSED_SHELL('',(#31));
#33=MANIFOLD_SOLID_BREP('plate',#32);

#40=PRODUCT('PLATE','PLATE','',());
#41=PRODUCT_DEFINITION_FORMATION('','',#40);
#42=PRODUCT_DEFINITION('design','',#41,$);
#43=PRODUCT_DEFINITION_SHAPE('','',#42);
#44=SHAPE_REPRESENTATION('plate',(#33),$);
#45=SHAPE_DEFINITION_REPRESENTATION(#43,#44);

#50=PRODUCT('M3x8 SHCS','M3x8 SHCS','',());
#51=PRODUCT_DEFINITION_FORMATION('','',#50);
#52=PRODUCT_DEFINITION('design','',#51,$);
#53=PRODUCT_DEFINITION_SHAPE('','',#52);
#54=SHAPE_REPRESENTATION('pin',(#22),$);
#55=SHAPE_DEFINITION_REPRESENTATION(#53,#54);

#60=VECTOR('',#2,1.);

#70=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#42,#52,$);
#71=ITEM_DEFINED_TRANSFORMATION('','',#4,#6);
#72=(REPRESENTATION_RELATIONSHIP('','',#44,#54)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#71)SHAPE_REPRESENTATION_RELATIONSHIP());
#73=PRODUCT_DEFINITION_SHAPE('','',#70);
#74=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#72,#73);
#80=(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)LENGTH_UNIT());
ENDSEC;
END-ISO-10303-21;
"#;

    fn compile(strip: bool) -> L0 {
        let (h, t, _) = step::parse(ASM.as_bytes()).unwrap();
        compile_l0(
            &h,
            &t,
            &CompileOpts {
                source_id: "test".into(),
                strip_names: strip,
                ..Default::default()
            },
        )
    }

    #[test]
    fn recovers_both_parts() {
        let l0 = compile(false);
        assert_eq!(l0.parts.len(), 2, "expected plate + pin");
        assert_eq!(l0.faces.len(), 2);
    }

    #[test]
    fn recovers_part_labels() {
        let l0 = compile(false);
        let mut labels: Vec<&str> = l0
            .parts
            .iter()
            .flat_map(|p| p.labels.iter())
            .map(|l| l.text.as_str())
            .collect();
        labels.sort_unstable();
        assert_eq!(labels, vec!["M3x8 SHCS", "PLATE"]);
    }

    #[test]
    fn benchmark_mode_strips_every_name_at_the_parser() {
        // ADR-0007: nothing downstream may read what it is asked to recover.
        let l0 = compile(true);
        assert!(
            l0.parts.iter().all(|p| p.labels.is_empty()),
            "part labels leaked"
        );
        assert!(
            l0.instances.iter().all(|i| i.name.is_none()),
            "instance names leaked"
        );
        // Geometry is unaffected — the same parts are still found.
        assert_eq!(l0.parts.len(), 2);
    }

    #[test]
    fn builds_the_assembly_tree_with_transforms() {
        let l0 = compile(false);
        assert_eq!(l0.instances.len(), 2, "root plate + child pin");
        let child = l0
            .instances
            .iter()
            .find(|i| i.depth == 1)
            .expect("a child instance");
        assert_eq!(
            [child.transform[3], child.transform[7], child.transform[11]],
            [20.0, 0.0, 0.0]
        );
        assert!(child.parent.is_some());
    }

    #[test]
    fn reads_the_cylinder_radius_into_the_face_row() {
        let l0 = compile(false);
        let cyl = l0
            .faces
            .iter()
            .find(|f| f.kind == SurfaceKind::Cylinder)
            .expect("a cylindrical face");
        assert_eq!(cyl.radius(), Some(1.5));
    }

    #[test]
    fn surface_histogram_and_analytic_fraction() {
        let l0 = compile(false);
        let h = l0.surface_histogram();
        assert_eq!(h[SurfaceKind::Plane as usize], 1);
        assert_eq!(h[SurfaceKind::Cylinder as usize], 1);
        assert_eq!(l0.analytic_fraction(), 1.0);
    }

    #[test]
    fn compilation_is_deterministic() {
        // The acceptance test for the whole compile plane.
        let a = compile(false);
        let b = compile(false);
        let ha: Vec<_> = a.parts.iter().map(|p| p.shape_hash).collect();
        let hb: Vec<_> = b.parts.iter().map(|p| p.shape_hash).collect();
        assert_eq!(ha, hb);
        let ia: Vec<_> = a.instances.iter().map(|i| (i.id, i.transform)).collect();
        let ib: Vec<_> = b.instances.iter().map(|i| (i.id, i.transform)).collect();
        assert_eq!(ia, ib);
    }

    #[test]
    fn different_geometry_gets_different_shape_hashes() {
        let l0 = compile(false);
        assert_ne!(l0.parts[0].shape_hash, l0.parts[1].shape_hash);
    }

    #[test]
    fn stripping_names_does_not_change_geometric_identity() {
        // If it did, benchmark scores would not transfer to production.
        let named: Vec<_> = compile(false).parts.iter().map(|p| p.shape_hash).collect();
        let stripped: Vec<_> = compile(true).parts.iter().map(|p| p.shape_hash).collect();
        assert_eq!(named, stripped);
    }

    #[test]
    fn detects_units_and_schema() {
        let (h, t, _) = step::parse(ASM.as_bytes()).unwrap();
        let l0 = compile_l0(&h, &t, &CompileOpts::default());
        let d = l0.document.unwrap();
        assert_eq!(d.units, LengthUnit::Millimetre);
        assert_eq!(d.schema, eir::SourceSchema::Ap214);
    }

    #[test]
    fn an_empty_data_section_yields_a_diagnostic_not_a_panic() {
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\n";
        let (h, t, _) = step::parse(src.as_bytes()).unwrap();
        let l0 = compile_l0(&h, &t, &CompileOpts::default());
        assert!(l0.parts.is_empty());
        assert!(l0.diagnostics.iter().any(|d| d.contains("no geometry")));
    }
}
