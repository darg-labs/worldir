//! The JSON every command prints and every MCP tool returns.
//!
//! One builder per surface, shared by the CLI and the MCP server so the two can never disagree.
//! Schemas are documented in `docs/json-output.md`; each payload names its schema and version.
//!
//! Conventions, held everywhere:
//!
//! * every entity is cited by its IR id, 32 hex digits (`kind` is encoded in the id);
//! * lengths are millimetres, positions are world frame unless a field says "part frame";
//! * a value that could not be determined is `null` or the string `"unknown"` /
//!   `"not_computed"`, never a plausible number, and the reason goes in `abstentions`.

use crate::catalogdir::CatalogStatus;
use crate::compile::{hex, kind_of, Compiled};
use crate::ops::{self, Ops};
use anyhow::Result;
use eir::{Determined, EntityId, Fit, HoleEntry, Kind, Ref, StackEnd, ThreadHint};
use serde_json::{json, Map, Value};

pub const IR_VERSION: &str = eir::EIR_VERSION;

/// Round to a micron (or a millionth): the IR quantises lengths at 1 µm, and more digits than that
/// are noise that makes outputs harder to diff.
pub fn r6(v: f64) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    let r = (v * 1e6).round() / 1e6;
    json!(if r == 0.0 { 0.0 } else { r })
}

fn v3(v: [f64; 3]) -> Value {
    json!([r6(v[0]), r6(v[1]), r6(v[2])])
}

fn det(d: Determined<f64>) -> Value {
    match d {
        Determined::Known(v) => r6(v),
        Determined::Unknown => json!("unknown"),
        Determined::NotComputed => json!("not_computed"),
    }
}

fn det_bool(d: Determined<bool>) -> Value {
    match d {
        Determined::Known(v) => json!(v),
        Determined::Unknown => json!("unknown"),
        Determined::NotComputed => json!("not_computed"),
    }
}

fn ids(v: &[Ref]) -> Value {
    json!(v.iter().map(|r| hex(r.id)).collect::<Vec<_>>())
}

fn fit(f: Fit) -> Value {
    match f {
        Fit::Interference { amount } => json!({"class": "interference", "amount_mm": r6(amount)}),
        Fit::Transition { amount } => json!({"class": "transition", "amount_mm": r6(amount)}),
        Fit::Clearance { amount } => json!({"class": "clearance", "amount_mm": r6(amount)}),
    }
}

fn end(e: &StackEnd) -> Value {
    match e {
        StackEnd::Nut(r) => json!({"kind": "nut", "instance": hex(r.id)}),
        StackEnd::TappedHole { part, nominal_mm } => {
            json!({"kind": "tapped", "instance": hex(part.id), "nominal_mm": r6(*nominal_mm)})
        }
        StackEnd::Unterminated => json!({"kind": "unterminated"}),
    }
}

fn abstain(what: &str, reason: &str) -> Value {
    json!({"what": what, "reason": reason})
}

/// The header every payload carries: which schema, which file, which compiler, which identity.
pub fn envelope(schema: &str, c: &Compiled, cat: &CatalogStatus) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("schema".into(), json!(schema));
    m.insert(
        "source".into(),
        json!({"file": c.source, "bytes": c.bytes, "blake3": c.blake3}),
    );
    m.insert(
        "compiler".into(),
        json!({
            "name": "worldir",
            "version": env!("CARGO_PKG_VERSION"),
            "ir": IR_VERSION,
            "pipeline": passes::PIPELINE_VERSION,
        }),
    );
    m.insert(
        "identity".into(),
        json!({
            "providers": c.providers,
            "catalog": {
                "tables": cat.tables,
                "entries": cat.entries,
                "families": cat.families,
                "digest": cat.digest,
                "note": cat.note,
            },
        }),
    );
    m
}

fn finish(mut m: Map<String, Value>, payload: Value, abstentions: Vec<Value>) -> Value {
    if let Value::Object(p) = payload {
        m.extend(p);
    }
    m.insert("abstentions".into(), json!(abstentions));
    Value::Object(m)
}

fn surface_names() -> [&'static str; 8] {
    [
        "plane",
        "cylinder",
        "cone",
        "sphere",
        "torus",
        "bspline",
        "revolution",
        "extrusion",
    ]
}

/// `worldir compile` / MCP `summary`.
pub fn summary(c: &Compiled, cat: &CatalogStatus) -> Value {
    let hist = c.l0.surface_histogram();
    let mut surfaces = Map::new();
    for (n, k) in surface_names().iter().zip(hist) {
        surfaces.insert((*n).into(), json!(k));
    }
    let [bolts, nuts, washers, bearings] = c.role_counts();
    let doc = c.l0.document.as_ref();
    let holes: usize = c.holes.values().map(Vec::len).sum();
    let shafts: usize = c.shafts.values().map(Vec::len).sum();
    let (mut clear, mut trans, mut interf) = (0usize, 0usize, 0usize);
    for x in &c.l2.coaxial {
        match x.fit {
            Fit::Clearance { .. } => clear += 1,
            Fit::Transition { .. } => trans += 1,
            Fit::Interference { .. } => interf += 1,
        }
    }
    let ops = ops::derive(c);
    let precedence: usize = ops.screws.iter().map(|o| o.after.len()).sum();
    let roots = c.l0.instances.iter().filter(|i| i.parent.is_none()).count();
    let max_depth = c.l0.instances.iter().map(|i| i.depth).max().unwrap_or(0);
    let unique_shapes = {
        let mut v: Vec<eir::ShapeHash> = c.l0.parts.iter().map(|p| p.shape_hash).collect();
        v.sort();
        v.dedup();
        v.len()
    };

    let mut abst = Vec::new();
    if c.identity.is_empty() {
        abst.push(abstain(
            "L2 fastener stacks",
            "no part was identified, so no bolt anchors a stack; axis groups are counted as unresolved",
        ));
    }
    if let Some(n) = &cat.note {
        abst.push(abstain("standard fastener identity", n));
    }
    abst.push(abstain(
        "part volume and mass",
        "STEP does not record volume and computing it needs a solid kernel; not computed",
    ));

    let payload = json!({
        "document": {
            "schema": doc.map(|d| format!("{:?}", d.schema)),
            "units": doc.map(|d| format!("{:?}", d.units)),
            "producer": c.header.originating_system,
            "entities": c.parse.entities,
            "skipped_records": c.parse.skipped,
            "diagnostics": c.l0.diagnostics,
        },
        "determinism_aggregate": crate::compile::aggregate(&c.l0),
        "layers": {
            "L0": {
                "parts": c.l0.parts.len(),
                "unique_shapes": unique_shapes,
                "instances": c.l0.instances.len(),
                "faces": c.l0.faces.len(),
                "surfaces": surfaces,
                "analytic_fraction": r6(c.l0.analytic_fraction()),
            },
            "L1": {
                "holes": holes,
                "shafts": shafts,
                "cylindrical_faces": c.hole_stats.cylindrical_faces,
            },
            "L2": {
                "coaxial": c.l2.coaxial.len(),
                "fits": {"clearance": clear, "transition": trans, "interference": interf},
                "fastener_stacks": c.l2.stacks.len(),
                "bearing_seats": c.l2.seats.len(),
                "axis_groups": c.stats.axis_groups,
                "unresolved_axis_groups": c.stats.unresolved_groups,
                "no_bolt_groups": c.stats.no_bolt,
                "bolt_clamps_nothing": c.stats.bolt_clamps_nothing,
                "unterminated_stacks": c.stats.unterminated,
            },
            "L3": {
                "assembly_roots": roots,
                "max_depth": max_depth,
                "screw_operations": ops.screws.len(),
                "place_operations": ops.places.len(),
                "precedence_edges": precedence,
            },
            "L4_identity": {
                "identified_parts": c.identity.len(),
                "bolts": bolts, "nuts": nuts, "washers": washers, "bearings": bearings,
            },
        },
    });
    finish(envelope("worldir.compile.v1", c, cat), payload, abst)
}

fn part_json(c: &Compiled, p: &eir::Part) -> Value {
    let id = c.identity.get(&p.id);
    let instances: Vec<String> =
        c.l0.instances
            .iter()
            .filter(|i| i.part.id == p.id)
            .map(|i| hex(i.id))
            .collect();
    let m = c.measured.get(&p.id);
    json!({
        "id": hex(p.id),
        "shape_hash": p.shape_hash.to_string(),
        "label": c.part_label(p.id),
        "bbox_mm": p.bbox.iter().map(|v| r6(*v)).collect::<Vec<_>>(),
        "faces": p.n_faces,
        "instances": instances,
        "holes": c.holes.get(&p.id).map_or(0, Vec::len),
        "shafts": c.shafts.get(&p.id).map_or(0, Vec::len),
        "measured": m.map(|m| json!({
            "overall_length_mm": m.overall_length.map(r6),
            "cross_extent_mm": m.cross_extent.map(r6),
            "min_extent_mm": m.min_extent.map(r6),
            "shaft_diameters_mm": m.shaft_diameters.iter().map(|v| r6(*v)).collect::<Vec<_>>(),
            "bore_diameters_mm": m.bore_diameters.iter().map(|v| r6(*v)).collect::<Vec<_>>(),
            "head_height_mm": m.head_height.map(r6),
        })),
        "identity": id.map(|i| json!({
            "id": i.id,
            "role": ops::role_name(i.role),
            "provider": i.provider,
            "score": i.score.map(r6),
            "length_mm": i.length_mm.map(r6),
            "thread_mm": i.thread_mm.map(r6),
        })),
    })
}

/// MCP `parts`.
pub fn parts(c: &Compiled, cat: &CatalogStatus, offset: usize, limit: usize) -> Value {
    let rows: Vec<Value> =
        c.l0.parts
            .iter()
            .skip(offset)
            .take(limit)
            .map(|p| part_json(c, p))
            .collect();
    let payload = json!({"total": c.l0.parts.len(), "offset": offset, "parts": rows});
    finish(envelope("worldir.parts.v1", c, cat), payload, vec![])
}

fn hole_json(h: &eir::Hole, kind: &str) -> Value {
    let entry = match h.entry {
        Some(HoleEntry::Counterbore { diameter, depth }) => {
            json!({"kind": "counterbore", "diameter_mm": r6(diameter), "depth_mm": r6(depth)})
        }
        Some(HoleEntry::Countersink { diameter, angle }) => {
            json!({"kind": "countersink", "diameter_mm": r6(diameter), "angle_rad": r6(angle)})
        }
        None => Value::Null,
    };
    let thread = match h.thread {
        ThreadHint::None => Value::Null,
        ThreadHint::Helical => json!({"kind": "helical"}),
        ThreadHint::NominalFit { nominal_mm } => {
            json!({"kind": "tap_drill", "nominal_mm": r6(nominal_mm)})
        }
    };
    let calls = |p: passes::hardware::Process| -> Vec<String> {
        passes::hardware::calls(h.diameter, p)
            .iter()
            .map(|c| c.describe())
            .collect()
    };
    json!({
        "id": hex(h.id),
        "kind": kind,
        "part": hex(h.part.id),
        "axis_part_frame": {
            "point": v3([h.axis[0], h.axis[1], h.axis[2]]),
            "direction": v3([h.axis[3], h.axis[4], h.axis[5]]),
        },
        "diameter_mm": r6(h.diameter),
        "depth_mm": r6(h.depth),
        "through": det_bool(h.through),
        "entry": entry,
        "thread": thread,
        // What fastener a bore of this size is drilled for. A shaft is not a hole, so it gets none.
        "fastener_calls": if kind == "hole" {
            json!({"machined": calls(passes::hardware::Process::Machined),
                   "printed": calls(passes::hardware::Process::Printed)})
        } else {
            Value::Null
        },
        "faces": h.faces.len(),
        "confidence": r6(h.confidence as f64),
    })
}

/// `worldir features` / MCP `features`.
pub fn features(c: &Compiled, cat: &CatalogStatus, part: Option<EntityId>, limit: usize) -> Value {
    let mut rows = Vec::new();
    let mut total = 0usize;
    for (pid, hs) in &c.holes {
        if part.is_some_and(|p| p != *pid) {
            continue;
        }
        for h in hs {
            total += 1;
            if rows.len() < limit {
                rows.push(hole_json(h, "hole"));
            }
        }
        for h in c.shafts.get(pid).into_iter().flatten() {
            total += 1;
            if rows.len() < limit {
                rows.push(hole_json(h, "shaft"));
            }
        }
    }
    let abst = vec![
        abstain(
            "pockets, slots, bosses, ribs, fillets and wall thickness",
            "not implemented: L1 recovers holes and shafts only; wall thickness needs a solid kernel",
        ),
        abstain(
            "process (printed or machined)",
            "STEP carries no process, so fastener calls are given for both readings",
        ),
    ];
    let payload = json!({"total": total, "returned": rows.len(), "features": rows});
    finish(envelope("worldir.features.v1", c, cat), payload, abst)
}

/// `worldir interfaces` / MCP `interfaces`.
pub fn interfaces(c: &Compiled, cat: &CatalogStatus, limit: usize) -> Value {
    let coax: Vec<Value> =
        c.l2.coaxial
            .iter()
            .take(limit)
            .map(|x| {
                json!({
                    "id": hex(x.id), "a": hex(x.a.id), "b": hex(x.b.id),
                    "d_a_mm": r6(x.d_a), "d_b_mm": r6(x.d_b), "fit": fit(x.fit),
                    "axis": {"point": v3([x.axis[0], x.axis[1], x.axis[2]]),
                             "direction": v3([x.axis[3], x.axis[4], x.axis[5]])},
                })
            })
            .collect();
    let stacks: Vec<Value> =
        c.l2.stacks
            .iter()
            .map(|s| {
                json!({
                    "id": hex(s.id), "bolt": hex(s.bolt.id), "bolt_id": s.bolt_id,
                    "clamped": ids(&s.clamped), "washers": ids(&s.washers), "end": end(&s.end),
                    "grip_mm": r6(s.grip_length), "engagement_mm": det(s.engagement),
                    "axis": {"point": v3([s.axis[0], s.axis[1], s.axis[2]]),
                             "direction": v3([s.axis[3], s.axis[4], s.axis[5]])},
                })
            })
            .collect();
    let seats: Vec<Value> =
        c.l2.seats
            .iter()
            .map(|s| {
                json!({
                    "id": hex(s.id), "bearing": hex(s.bearing.id), "bearing_id": s.bearing_id,
                    "housing": hex(s.housing.id), "d_outer_mm": r6(s.d_outer),
                    "d_housing_mm": r6(s.d_housing), "fit_outer": fit(s.fit_outer),
                })
            })
            .collect();
    let mut abst = vec![abstain(
        "planar and cylindrical contacts",
        "not implemented: L2 recovers coaxial relations, fastener stacks and bearing seats only",
    )];
    if c.stats.unresolved_groups > 0 {
        abst.push(abstain(
            "unresolved axis groups",
            &format!(
                "{} axis group(s) with two or more instances were not resolved into a stack: \
                 {} had no identified bolt, {} had a bolt that clamps nothing",
                c.stats.unresolved_groups, c.stats.no_bolt, c.stats.bolt_clamps_nothing
            ),
        ));
    }
    let payload = json!({
        "coaxial_total": c.l2.coaxial.len(),
        "coaxial": coax,
        "fastener_stacks": stacks,
        "bearing_seats": seats,
        "stats": {
            "world_holes": c.stats.world_holes, "axis_groups": c.stats.axis_groups,
            "unresolved_groups": c.stats.unresolved_groups, "no_bolt": c.stats.no_bolt,
            "bolt_clamps_nothing": c.stats.bolt_clamps_nothing,
            "unterminated": c.stats.unterminated,
        },
    });
    finish(envelope("worldir.interfaces.v1", c, cat), payload, abst)
}

/// `worldir ops` / MCP `fastener_operations`.
pub fn ops(c: &Compiled, cat: &CatalogStatus) -> Value {
    let o: Ops = ops::derive(c);
    let screws: Vec<Value> = o
        .screws
        .iter()
        .map(|s| {
            json!({
                "op": "drive_screw",
                "stack": hex(s.stack),
                "bolt_instance": hex(s.bolt_instance),
                "bolt_part": hex(s.bolt_part),
                "bolt_id": s.bolt_id,
                "tool": s.tool,
                "axis": {"point": v3([s.axis[0], s.axis[1], s.axis[2]]),
                         "direction_unsigned": v3([s.axis[3], s.axis[4], s.axis[5]])},
                "drive": s.drive.as_ref().map(|d| json!({
                    "direction": v3(d.direction), "seat_point": v3(d.seat), "tip_point": v3(d.tip),
                })),
                "depth_mm": s.depth_mm.map(r6),
                "depth_basis": s.depth_basis,
                "grip_mm": r6(s.grip_mm),
                "engagement_mm": det(s.engagement_mm),
                "clamped": s.clamped.iter().map(|i| hex(*i)).collect::<Vec<_>>(),
                "washers": s.washers.iter().map(|i| hex(*i)).collect::<Vec<_>>(),
                "end": end(&s.end),
                "after": s.after.iter().map(|i| hex(*i)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let places: Vec<Value> = o
        .places
        .iter()
        .map(|p| {
            json!({
                "op": "place",
                "instance": hex(p.instance),
                "part": hex(p.part),
                "identity": p.identity,
                "label": p.label,
                "position": v3(p.position),
                "before": p.before.iter().map(|i| hex(*i)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut abst = vec![abstain(
        "assembly sequence",
        "only 'place clamped members before driving the screw' is claimed; a full order is not \
         derivable from parts alone",
    )];
    if o.screws.is_empty() {
        abst.push(abstain(
            "screw operations",
            if c.identity
                .values()
                .any(|i| i.role == passes::interfaces::PartRole::Bolt)
            {
                "bolts were identified but none resolved into a fastener stack"
            } else {
                "no bolt was identified, so no fastener stack and no screw operation can be stated"
            },
        ));
    }
    let undirected = o.screws.iter().filter(|s| s.drive.is_none()).count();
    if undirected > 0 {
        abst.push(abstain(
            "drive direction",
            &format!(
                "{undirected} screw operation(s) have a known axis but no head/shank pair on it, \
                 so which way the screw advances is not stated"
            ),
        ));
    }
    let untooled = o.screws.iter().filter(|s| s.tool.is_none()).count();
    if untooled > 0 {
        abst.push(abstain(
            "driver",
            &format!(
                "{untooled} screw operation(s) have no identified family, so no tool is named"
            ),
        ));
    }
    abst.push(abstain(
        "collision, reachability and grasp",
        "not checked: these need swept volumes and a robot model",
    ));
    let payload = json!({
        "screw_operations": screws,
        "place_operations": places,
    });
    finish(envelope("worldir.ops.v1", c, cat), payload, abst)
}

/// `worldir cell` / MCP `cell_requirements`.
pub fn cell(c: &Compiled, cat: &CatalogStatus, robots: &[crate::robots::Arm]) -> Value {
    let parts: std::collections::BTreeMap<EntityId, eir::Part> =
        c.parts.iter().map(|(k, v)| (*k, v.clone())).collect();
    let idmap: std::collections::BTreeMap<EntityId, String> =
        c.identity.iter().map(|(k, v)| (*k, v.id.clone())).collect();
    let inst_part: std::collections::BTreeMap<Ref, EntityId> =
        c.l0.instances
            .iter()
            .map(|i| (Ref::new(Kind::Instance, i.id), i.part.id))
            .collect();
    let mut cell = robot::plan(&robot::Input {
        source: c.source.clone(),
        instances: &c.l0.instances,
        parts: &parts,
        stacks: &c.l2.stacks,
        coaxial: &c.l2.coaxial,
        ids: &idmap,
        inst_part: &inst_part,
    });
    let classes: Vec<Value> = robot::matches(&cell)
        .into_iter()
        .map(|(name, ok, why)| json!({"class": name, "suitable": ok, "why_not": (!ok).then_some(why)}))
        .collect();
    let mut abst = Vec::new();
    if cell.payload_g.is_none() {
        abst.push(abstain(
            "payload",
            "no part carries a computed volume (STEP does not record one); a bounding-box \
             substitute is refused because it overstates mass by orders of magnitude",
        ));
    }
    if cell.repeatability_mm.is_none() {
        abst.push(abstain(
            "repeatability",
            "no clearance insertion at an identified fastener's own diameter was resolved",
        ));
    }
    if cell.approaches.is_empty() {
        abst.push(abstain(
            "degrees of freedom",
            "no fastener stack resolved, so no approach direction is known; the dof value is the \
             floor, not a finding",
        ));
    }
    let has_urdf = robots.iter().any(|arm| arm.urdf.is_some());
    if has_urdf {
        cell.notes.push(
            "URDF reach is an upper bound. It ignores rotational joint limits and \
            self-collision. A slide contributes its maximum absolute travel."
                .to_owned(),
        );
    }
    abst.push(abstain(
        "collision, reachability and grasp",
        if has_urdf {
            "capability only: no inverse kinematics, swept volume or grasp is checked"
        } else {
            "capability only: no robot model, swept volume or grasp is checked"
        },
    ));
    let mut payload = json!({
        "envelope_mm": v3(cell.envelope_mm),
        "reach_mm": r6(cell.reach_mm),
        "payload_g": cell.payload_g.map(r6),
        "heaviest_part": cell.heaviest_part.map(hex),
        "repeatability_mm": cell.repeatability_mm.map(r6),
        "tightest_fit": cell.tightest_fit,
        "tightest_fit_coaxial": cell.tightest_fit_id.map(hex),
        "median_clearance_mm": cell.median_clearance_mm.map(r6),
        "insertions": cell.insertions,
        "dof": cell.dof,
        "approaches": cell.approaches.iter().map(|a| json!({
            "direction": v3(a.direction), "operations": a.operations,
            "stacks": a.stacks.iter().map(|s| hex(*s)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "drivers": cell.drivers.iter().map(|d| json!({"tool": d.tool, "operations": d.operations})).collect::<Vec<_>>(),
        "screw_ops": cell.screw_ops,
        "place_ops": cell.place_ops,
        "unknown_driver_ops": cell.unknown_driver_ops,
        "robot_classes": classes,
        "only_repeatability_blocks": robot::only_repeatability_blocks(&cell),
        "notes": cell.notes,
    });
    if !robots.is_empty() {
        let rows: Vec<_> = robots.iter().map(|arm| {
            let why = robot::why_not(&cell, arm.dof, arm.max_reach_mm, arm.max_payload_g, arm.repeatability_mm);
            json!({
                "name": arm.name, "dof": arm.dof, "max_reach_mm": r6(arm.max_reach_mm),
                "max_payload_g": r6(arm.max_payload_g), "repeatability_mm": r6(arm.repeatability_mm),
                "urdf": arm.urdf.as_ref().map(|(base, tool)| json!({"base": base, "tool": tool})),
                "suitable": why.is_empty(), "why_not": (!why.is_empty()).then_some(why),
            })
        }).collect();
        payload["robots"] = Value::Array(rows);
    }
    finish(envelope("worldir.cell.v1", c, cat), payload, abst)
}

/// `worldir dfm` / MCP `dfm_findings`.
pub fn dfm(c: &Compiled, cat: &CatalogStatus, limit: usize) -> Value {
    // DFM applies to parts you make, not parts you buy: an identified part is purchased.
    let mut findings = Vec::new();
    let mut skipped = Vec::new();
    for p in &c.l0.parts {
        if c.identity.contains_key(&p.id) {
            skipped.push(hex(p.id));
            continue;
        }
        if let Some(hs) = c.holes.get(&p.id) {
            for f in dfm::check(p, hs) {
                findings.push((p.id, f));
            }
        }
    }
    findings.sort_by(|a, b| {
        a.1.severity
            .cmp(&b.1.severity)
            .then_with(|| a.1.rule.cmp(b.1.rule))
            .then_with(|| a.0.cmp(&b.0))
    });
    let blocking = findings
        .iter()
        .filter(|(_, f)| f.severity == dfm::Severity::Blocking)
        .count();
    let rows: Vec<Value> = findings
        .iter()
        .take(limit)
        .map(|(pid, f)| {
            json!({
                "rule": f.rule,
                "severity": match f.severity { dfm::Severity::Blocking => "blocking", dfm::Severity::Advisory => "advisory" },
                "part": hex(*pid),
                "label": c.part_label(*pid),
                "holes": f.holes.iter().map(|h| hex(*h)).collect::<Vec<_>>(),
                "detail": f.detail,
                "basis": f.basis,
            })
        })
        .collect();
    let abst = vec![
        abstain(
            "wall thickness, draft and undercuts",
            "need a solid model; L0 carries a face inventory, not a solid",
        ),
        abstain(
            "material",
            "STEP AP214 carries no material, so thresholds use the most permissive convention",
        ),
    ];
    let payload = json!({
        "total": findings.len(),
        "blocking": blocking,
        "advisory": findings.len() - blocking,
        "skipped_identified_parts": skipped,
        "findings": rows,
    });
    finish(envelope("worldir.dfm.v1", c, cat), payload, abst)
}

/// Resolve a full id or a unique prefix of at least 8 hex digits.
pub fn resolve(c: &Compiled, q: &str) -> Result<EntityId> {
    let q = q.trim().to_ascii_lowercase();
    anyhow::ensure!(
        q.len() >= 8 && q.chars().all(|ch| ch.is_ascii_hexdigit()),
        "an entity id is 32 hex digits (a unique prefix of 8 or more also works)"
    );
    let mut all: Vec<EntityId> = Vec::new();
    all.extend(c.l0.parts.iter().map(|p| p.id));
    all.extend(c.l0.instances.iter().map(|i| i.id));
    all.extend(c.l0.faces.iter().map(|f| f.id));
    all.extend(c.holes.values().flatten().map(|h| h.id));
    all.extend(c.shafts.values().flatten().map(|h| h.id));
    all.extend(c.l2.coaxial.iter().map(|x| x.id));
    all.extend(c.l2.stacks.iter().map(|x| x.id));
    all.extend(c.l2.seats.iter().map(|x| x.id));
    if let Some(d) = &c.l0.document {
        all.push(d.id);
    }
    let hits: Vec<EntityId> = all
        .into_iter()
        .filter(|id| hex(*id).starts_with(&q))
        .collect();
    match hits.as_slice() {
        [one] => Ok(*one),
        [] => anyhow::bail!("no entity {q} in this assembly"),
        many => anyhow::bail!(
            "{q} is ambiguous: {} entities share that prefix",
            many.len()
        ),
    }
}

/// `worldir explain` / MCP `explain`.
pub fn explain(c: &Compiled, cat: &CatalogStatus, q: &str) -> Result<Value> {
    let id = resolve(c, q)?;
    let kind = kind_of(id);
    let inst_ref = Ref::new(Kind::Instance, id);
    let body = match kind {
        Some(Kind::Part) => {
            let p = c.parts.get(&id).expect("resolved");
            let mut v = part_json(c, p);
            v["hole_ids"] = json!(c
                .holes
                .get(&id)
                .into_iter()
                .flatten()
                .map(|h| hex(h.id))
                .collect::<Vec<_>>());
            v["shaft_ids"] = json!(c
                .shafts
                .get(&id)
                .into_iter()
                .flatten()
                .map(|h| hex(h.id))
                .collect::<Vec<_>>());
            json!({"layer": "L0", "kind": "part", "entity": v})
        }
        Some(Kind::Instance) => {
            let i = c.instances.get(&id).expect("resolved");
            let children: Vec<String> =
                c.l0.instances
                    .iter()
                    .filter(|x| x.parent.map(|p| p.id) == Some(id))
                    .map(|x| hex(x.id))
                    .collect();
            let stacks: Vec<Value> = c
                .l2
                .stacks
                .iter()
                .filter_map(|s| {
                    let role = if s.bolt.id == id {
                        "bolt"
                    } else if s.clamped.contains(&inst_ref) {
                        "clamped"
                    } else if s.washers.contains(&inst_ref) {
                        "washer"
                    } else if matches!(s.end, StackEnd::Nut(r) if r.id == id) {
                        "nut"
                    } else if matches!(s.end, StackEnd::TappedHole { part, .. } if part.id == id) {
                        "tapped_member"
                    } else {
                        return None;
                    };
                    Some(json!({"stack": hex(s.id), "role": role}))
                })
                .collect();
            let coax =
                c.l2.coaxial
                    .iter()
                    .filter(|x| x.a.id == id || x.b.id == id)
                    .count();
            json!({"layer": "L0", "kind": "instance", "entity": {
                "id": hex(id),
                "part": hex(i.part.id),
                "label": i.name.as_deref().map(eir::label::strip_occurrence_suffix),
                "assembly_label": i.assembly_label,
                "parent": i.parent.map(|p| hex(p.id)),
                "children": children,
                "depth": i.depth,
                "transform_row_major_3x4": i.transform.iter().map(|v| r6(*v)).collect::<Vec<_>>(),
                "identity": c.identity.get(&i.part.id).map(|x| x.id.clone()),
                "fastener_stacks": stacks,
                "coaxial_relations": coax,
                "is_screw_operation": ops::is_bolt(c, &inst_ref),
            }})
        }
        Some(Kind::Face) => {
            let f = c.l0.faces.iter().find(|f| f.id == id).expect("resolved");
            json!({"layer": "L0", "kind": "face", "entity": {
                "id": hex(id), "part": hex(f.part.id), "surface": f.kind.as_str(),
                "radius_mm": f.radius().map(r6),
                "axis_part_frame": {"point": v3(f.position()), "direction": v3(f.direction())},
                "material_inside": f.orientation, "loops": f.n_loops,
            }})
        }
        Some(Kind::Hole) => {
            let (h, k) = c
                .holes
                .values()
                .flatten()
                .map(|h| (h, "hole"))
                .chain(c.shafts.values().flatten().map(|h| (h, "shaft")))
                .find(|(h, _)| h.id == id)
                .expect("resolved");
            let mut v = hole_json(h, k);
            v["face_ids"] = json!(h.faces.iter().map(|f| hex(f.id)).collect::<Vec<_>>());
            v["why"] = json!(if k == "hole" {
                "cylindrical faces of one part sharing an axis, with material outside the cylinder; \
                 diameter is the radius stored in the file, depth the axial extent of their vertices"
            } else {
                "cylindrical faces of one part sharing an axis, with material inside the cylinder; \
                 diameter is the radius stored in the file, length the axial extent of their vertices"
            });
            json!({"layer": "L1", "kind": k, "entity": v})
        }
        Some(Kind::Coaxial) => {
            let x = c.l2.coaxial.iter().find(|x| x.id == id).expect("resolved");
            json!({"layer": "L2", "kind": "coaxial", "entity": {
                "id": hex(id), "a": hex(x.a.id), "b": hex(x.b.id),
                "d_a_mm": r6(x.d_a), "d_b_mm": r6(x.d_b), "fit": fit(x.fit),
                "axis": {"point": v3([x.axis[0], x.axis[1], x.axis[2]]),
                         "direction": v3([x.axis[3], x.axis[4], x.axis[5]])},
                "why": "two instances whose cylinders share one world axis; fit classified from the \
                        measured diametral difference, not from a drawing tolerance",
            }})
        }
        Some(Kind::FastenerStack) => {
            let o = ops::derive(c);
            let op = o.screws.iter().find(|s| s.stack == id);
            let s = c.l2.stacks.iter().find(|x| x.id == id).expect("resolved");
            json!({"layer": "L2", "kind": "fastener_stack", "entity": {
                "id": hex(id), "bolt": hex(s.bolt.id), "bolt_id": s.bolt_id,
                "clamped": ids(&s.clamped), "washers": ids(&s.washers), "end": end(&s.end),
                "grip_mm": r6(s.grip_length), "engagement_mm": det(s.engagement),
                "drive_direction": op.and_then(|o| o.drive.as_ref()).map(|d| v3(d.direction)),
                "depth_mm": op.and_then(|o| o.depth_mm).map(r6),
                "tool": op.and_then(|o| o.tool.clone()),
                "why": "the bolt was identified; every instance on its axis within its reach was \
                        classified by identity and hole type: clearance holes are clamped, a \
                        tapped hole or nut terminates, a blind untapped hole is excluded",
            }})
        }
        Some(Kind::BearingSeat) => {
            let s = c.l2.seats.iter().find(|x| x.id == id).expect("resolved");
            json!({"layer": "L2", "kind": "bearing_seat", "entity": {
                "id": hex(id), "bearing": hex(s.bearing.id), "bearing_id": s.bearing_id,
                "housing": hex(s.housing.id), "d_outer_mm": r6(s.d_outer),
                "d_housing_mm": r6(s.d_housing), "fit_outer": fit(s.fit_outer),
                "why": "the bearing was identified from its bore, outer diameter and width; the \
                        instance whose bore is coaxial with its outer ring houses it, and the fit is \
                        classified from the measured diametral difference",
            }})
        }
        Some(Kind::Document) => {
            json!({"layer": "L0", "kind": "document", "entity": {"id": hex(id), "file": c.source}})
        }
        _ => anyhow::bail!("entity {} has a kind this build cannot explain", hex(id)),
    };
    Ok(finish(envelope("worldir.explain.v1", c, cat), body, vec![]))
}

/// `worldir advise` / MCP `fastener_advice`: screw-length recommendations from measured grip.
///
/// A stack becomes a length decision only when its bolt resolves to a catalogue entry: the
/// catalogue supplies the thread diameter and the lengths that exist to choose between.
pub fn advise(
    c: &Compiled,
    cat: &CatalogStatus,
    catalog: &catalog::Catalog,
    limit: usize,
) -> Value {
    let mut joints = Vec::new();
    let (mut unidentified, mut no_grip) = (0usize, 0usize);
    for s in &c.l2.stacks {
        let Some(e) = s.bolt_id.as_deref().and_then(|id| catalog.get(id)) else {
            unidentified += 1;
            continue;
        };
        let (Some(len), true) = (e.length, s.grip_length > 0.0) else {
            no_grip += 1;
            continue;
        };
        joints.push((
            s.id,
            advise::Joint {
                bolt_id: e.id.clone(),
                family: e.id.split(':').next().unwrap_or("").to_owned(),
                thread_mm: e.thread_d,
                length_mm: len,
                grip_mm: s.grip_length,
            },
        ));
    }
    let lengths_for = |family: &str, thread: f64| -> Vec<f64> {
        let mut v: Vec<f64> = catalog
            .entries
            .iter()
            .filter(|e| {
                e.id.split(':').next() == Some(family) && (e.thread_d - thread).abs() < 1e-6
            })
            .filter_map(|e| e.length)
            .collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    };
    let plain: Vec<advise::Joint> = joints.iter().map(|(_, j)| j.clone()).collect();
    let advice = advise::from_joints(&plain, &lengths_for);
    let rows: Vec<Value> = advice
        .iter()
        .take(limit)
        .map(|a| {
            // The stacks a recommendation is about: those whose bolt it names, or, for a
            // family-wide recommendation, every stack of that family and thread size.
            let stacks: Vec<String> = joints
                .iter()
                .filter(|(_, j)| {
                    a.subject == j.bolt_id
                        || a.subject
                            == format!("{} M{:.0}", advise::family_name(&j.family), j.thread_mm)
                })
                .map(|(id, _)| hex(*id))
                .collect();
            json!({
                "kind": a.kind,
                "severity": match a.severity { advise::Severity::Blocking => "blocking", advise::Severity::Advisory => "advisory" },
                "subject": a.subject,
                "action": a.action,
                "evidence": a.evidence,
                "effect": a.effect,
                "stacks": stacks,
            })
        })
        .collect();
    let mut abst = Vec::new();
    if unidentified > 0 {
        abst.push(abstain(
            "stacks whose bolt has no catalogue entry",
            &format!("{unidentified} stack(s): no thread diameter or length table to decide from"),
        ));
    }
    if no_grip > 0 {
        abst.push(abstain(
            "stacks with no measured grip or no catalogue length",
            &format!("{no_grip} stack(s) left out rather than guessed"),
        ));
    }
    let payload = json!({
        "joints_considered": joints.len(),
        "of_stacks": c.l2.stacks.len(),
        "total": advice.len(),
        "recommendations": rows,
        "basis": "measured grip length (the thickness a bolt clamps) plus 1 to 3 thread diameters of engagement; lengths chosen by an optimal minimum cover over the catalogue lengths",
    });
    finish(envelope("worldir.advise.v1", c, cat), payload, abst)
}
