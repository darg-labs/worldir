//! Benchmark gates: determinism, T1 (standard-part identity), T2 (BOM lines), T3 (fastener stacks).
//!
//! The protocol is ADR-0007 (`docs/adr/0007-name-stripped-eval.md`): ground truth is harvested
//! from the labels the engineer wrote, the prediction is made on a second compile with every name
//! stripped at the parser, and the two are joined on the shape hash, which is independent of names.
//! The matcher therefore never sees the answer, structurally rather than by convention.

use crate::compile::{compile_bytes, Options};
use crate::identity::{CatalogMatcher, Evidence, Identity, IdentityProvider};
use anyhow::Result;
use catalog::Catalog;
use eir::ShapeHash;
use passes::geom::CompileOpts;
use rustc_hash::FxHashMap;
use serde_json::{json, Value};
use std::collections::BTreeMap;

static NO_VERTS: Vec<Vec<[f64; 3]>> = Vec::new();

fn pct(n: usize, d: usize) -> f64 {
    if d == 0 {
        0.0
    } else {
        (n as f64 / d as f64 * 1000.0).round() / 10.0
    }
}

/// Two compiles of the same bytes must produce identical shape hashes.
pub fn determinism(bytes: &[u8]) -> Result<Value> {
    let run = || -> Result<(Vec<(ShapeHash, u32)>, String)> {
        let (header, table, _) = step::parse(bytes)?;
        let l0 = passes::compile_l0(&header, &table, &CompileOpts::default());
        Ok((
            l0.parts.iter().map(|p| (p.shape_hash, p.n_faces)).collect(),
            crate::compile::aggregate(&l0),
        ))
    };
    let (a, agg_a) = run()?;
    let (b, agg_b) = run()?;
    let diff = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    Ok(json!({
        "schema": "worldir.determinism.v1",
        "parts": a.len(),
        "aggregate": agg_a,
        "aggregate_second_run": agg_b,
        "pass": a == b && agg_a == agg_b,
        "parts_differing": diff,
    }))
}

/// Ground truth per shape: the label's catalogue id, the label, and how many parts carried it.
fn harvest_truth(
    header: &step::Header,
    table: &step::EntityTable,
    cat: &Catalog,
) -> (FxHashMap<ShapeHash, (String, String, usize)>, usize) {
    let labelled = passes::compile_l0(header, table, &CompileOpts::default());
    let mut truth: FxHashMap<ShapeHash, (String, String, usize)> = FxHashMap::default();
    let mut unresolvable = 0usize;
    for p in &labelled.parts {
        let Some(raw) = p.labels.first().map(|l| l.text.clone()) else {
            continue;
        };
        let label = eir::label::strip_occurrence_suffix(&raw);
        match catalog::matcher::parse_label(&label) {
            Some(id) if cat.get(&id).is_some() => {
                truth.entry(p.shape_hash).or_insert((id, label, 0)).2 += 1;
            }
            Some(_) => unresolvable += 1,
            None => {}
        }
    }
    (truth, unresolvable)
}

/// T1 — std-part-id, deterministic-only arm.
pub fn t1(bytes: &[u8], cat: &Catalog, show: usize) -> Result<Value> {
    let (header, table, _) = step::parse(bytes)?;
    let (truth, unresolvable) = harvest_truth(&header, &table, cat);
    let stripped = passes::compile_l0(
        &header,
        &table,
        &CompileOpts {
            strip_names: true,
            ..Default::default()
        },
    );
    anyhow::ensure!(
        stripped.parts.iter().all(|p| p.labels.is_empty()),
        "benchmark mode leaked labels"
    );
    let vp = passes::verts_by_part(&table, &stripped);
    let mut faces_by_part: FxHashMap<eir::EntityId, Vec<eir::Face>> = FxHashMap::default();
    for f in &stripped.faces {
        faces_by_part.entry(f.part.id).or_default().push(f.clone());
    }
    let mut parts: Vec<&eir::Part> = stripped.parts.iter().collect();
    parts.sort_by_key(|p| p.shape_hash);

    let (mut scored, mut class_ok, mut exact, mut abst, mut wrong) = (0, 0, 0, 0, 0);
    let mut fails = Vec::new();
    let empty = Vec::new();
    for p in parts {
        let Some((truth_id, label, copies)) = truth.get(&p.shape_hash) else {
            continue;
        };
        scored += 1;
        let faces = faces_by_part.get(&p.id).unwrap_or(&empty);
        let m: catalog::Measured =
            passes::measure(p, faces, vp.get(&p.id).unwrap_or(&NO_VERTS)).into();
        let pred = catalog::matcher::best(cat, &m);
        match &pred {
            None => abst += 1,
            Some(c) => {
                if catalog::matcher::same_family(&c.id, truth_id) {
                    class_ok += 1;
                }
                if c.id == *truth_id {
                    exact += 1;
                } else {
                    wrong += 1;
                }
            }
        }
        if pred.as_ref().map(|c| c.id.as_str()) != Some(truth_id.as_str()) {
            fails.push(json!({
                "truth": truth_id, "predicted": pred.map(|c| c.id), "label": label,
                "copies": copies, "overall_length_mm": m.overall_length,
            }));
        }
    }
    fails.sort_by(|a, b| {
        b["copies"]
            .as_u64()
            .cmp(&a["copies"].as_u64())
            .then_with(|| a["truth"].as_str().cmp(&b["truth"].as_str()))
    });
    fails.truncate(show);
    Ok(json!({
        "schema": "worldir.bench.t1.v1",
        "scored": scored,
        "class_correct": class_ok,
        "size_exact": exact,
        "abstained": abst,
        "wrong": wrong,
        "class_accuracy_pct": pct(class_ok, scored),
        "size_exact_pct": pct(exact, scored),
        "abstention_pct": pct(abst, scored),
        "precision_answered_pct": pct(exact, scored - abst),
        "excluded_unresolvable_labels": unresolvable,
        "failures": fails,
    }))
}

/// T2 — bom-extract: standard-part BOM lines and quantities over instances.
pub fn t2(bytes: &[u8], cat: &Catalog) -> Result<Value> {
    let (header, table, _) = step::parse(bytes)?;
    let (truth, _) = harvest_truth(&header, &table, cat);
    let stripped = passes::compile_l0(
        &header,
        &table,
        &CompileOpts {
            strip_names: true,
            ..Default::default()
        },
    );
    let vp = passes::verts_by_part(&table, &stripped);
    let mut faces_by_part: FxHashMap<eir::EntityId, Vec<eir::Face>> = FxHashMap::default();
    for f in &stripped.faces {
        faces_by_part.entry(f.part.id).or_default().push(f.clone());
    }
    let empty = Vec::new();
    let mut pred_of: FxHashMap<ShapeHash, String> = FxHashMap::default();
    let mut shape_of: FxHashMap<eir::EntityId, ShapeHash> = FxHashMap::default();
    for p in &stripped.parts {
        shape_of.insert(p.id, p.shape_hash);
        // Only shapes that are scored, so T2 measures BOM assembly and not the matcher's
        // behaviour on unlabelled structural parts.
        if !truth.contains_key(&p.shape_hash) {
            continue;
        }
        let faces = faces_by_part.get(&p.id).unwrap_or(&empty);
        let m: catalog::Measured =
            passes::measure(p, faces, vp.get(&p.id).unwrap_or(&NO_VERTS)).into();
        if let Some(c) = catalog::matcher::best(cat, &m) {
            pred_of.insert(p.shape_hash, c.id);
        }
    }
    let mut tq: BTreeMap<String, usize> = BTreeMap::new();
    let mut pq: BTreeMap<String, usize> = BTreeMap::new();
    for inst in &stripped.instances {
        let Some(sh) = shape_of.get(&inst.part.id) else {
            continue;
        };
        if let Some((id, _, _)) = truth.get(sh) {
            *tq.entry(id.clone()).or_default() += 1;
            if let Some(pid) = pred_of.get(sh) {
                *pq.entry(pid.clone()).or_default() += 1;
            }
        }
    }
    let (mut tp, mut fnn, mut abs_err, mut qty_exact) = (0usize, 0usize, 0usize, 0usize);
    for (id, t) in &tq {
        match pq.get(id) {
            Some(p) => {
                tp += 1;
                abs_err += t.abs_diff(*p);
                if t == p {
                    qty_exact += 1;
                }
            }
            None => {
                fnn += 1;
                abs_err += t;
            }
        }
    }
    let fp = pq.keys().filter(|k| !tq.contains_key(*k)).count();
    let p = pct(tp, tp + fp);
    let r = pct(tp, tp + fnn);
    let f1 = f1_pct(tp, fp, fnn);
    Ok(json!({
        "schema": "worldir.bench.t2.v1",
        "truth_lines": tq.len(),
        "predicted_lines": pq.len(),
        "line_tp": tp, "line_fp": fp, "line_fn": fnn,
        "line_precision_pct": p, "line_recall_pct": r, "line_f1_pct": f1,
        "qty_exact_lines": qty_exact,
        "qty_mae": if tq.is_empty() { 0.0 } else { ((abs_err as f64 / tq.len() as f64) * 100.0).round() / 100.0 },
        "truth_instances": tq.values().sum::<usize>(),
    }))
}

/// Identity from the engineer's own labels: T3's truth side only. Reading labels is reading the
/// answer key, which is exactly what ground truth is and exactly what a prediction must never do.
struct LabelIdentity<'a> {
    cat: &'a Catalog,
}

impl IdentityProvider for LabelIdentity<'_> {
    fn name(&self) -> &'static str {
        "labels"
    }
    fn identify(&self, ev: &Evidence<'_>) -> Option<Identity> {
        let l = ev.part.labels.first()?;
        let id = catalog::matcher::parse_label(&eir::label::strip_occurrence_suffix(&l.text))?;
        let e = self.cat.get(&id)?;
        Some(CatalogMatcher::from_entry(e, "labels", None))
    }
}

/// T3 — fastener-stack: what identification error costs at the assembly level.
///
/// Truth is L2 projected with roles from the labels; the prediction is L2 with roles from the
/// matcher on name-stripped geometry. Both run the same projector, so this does NOT check that the
/// stacks are physically real: a systematic error in the projector appears on both sides.
pub fn t3(bytes: &[u8], cat: &Catalog) -> Result<Value> {
    let truth = compile_bytes(
        bytes,
        "t3",
        &LabelIdentity { cat },
        vec!["labels"],
        &Options { strip_names: false },
    )?;
    let matcher = CatalogMatcher {
        catalog: cat.clone(),
    };
    let pred = compile_bytes(
        bytes,
        "t3",
        &matcher,
        vec!["catalog"],
        &Options { strip_names: true },
    )?;
    let key = |s: &eir::FastenerStack| {
        let mut cl: Vec<String> = s.clamped.iter().map(|c| c.to_string()).collect();
        cl.sort();
        let end = match s.end {
            eir::StackEnd::Nut(_) => "nut",
            eir::StackEnd::TappedHole { .. } => "tapped",
            eir::StackEnd::Unterminated => "unterminated",
        };
        (s.bolt.to_string(), cl, end)
    };
    let by_bolt: std::collections::HashMap<String, &eir::FastenerStack> = truth
        .l2
        .stacks
        .iter()
        .map(|s| (s.bolt.to_string(), s))
        .collect();
    let (mut exact, mut bolt_only, mut spurious) = (0usize, 0usize, 0usize);
    let (mut grip_err, mut grip_n) = (0.0f64, 0usize);
    let mut hit: std::collections::HashSet<String> = Default::default();
    for p in &pred.l2.stacks {
        let k = key(p);
        match by_bolt.get(&k.0) {
            None => spurious += 1,
            Some(t) => {
                hit.insert(k.0.clone());
                if key(t) == k {
                    exact += 1;
                } else {
                    bolt_only += 1;
                }
                grip_err += (p.grip_length - t.grip_length).abs();
                grip_n += 1;
            }
        }
    }
    let (nt, np) = (truth.l2.stacks.len(), pred.l2.stacks.len());
    let (p, r) = (pct(exact, np), pct(exact, nt));
    let f1 = f1_pct(exact, np.saturating_sub(exact), nt.saturating_sub(exact));
    Ok(json!({
        "schema": "worldir.bench.t3.v1",
        "truth_stacks": nt,
        "predicted_stacks": np,
        "exact": exact,
        "bolt_only": bolt_only,
        "missed": nt - hit.len(),
        "spurious": spurious,
        "precision_pct": p,
        "recall_pct": r,
        "stack_f1_pct": f1,
        "grip_mae_mm": if grip_n == 0 { 0.0 } else { (grip_err / grip_n as f64 * 100.0).round() / 100.0 },
        "grip_pairs": grip_n,
        "truth_roles": {"bolts": truth.role_counts()[0], "nuts": truth.role_counts()[1],
                        "washers": truth.role_counts()[2], "bearings": truth.role_counts()[3]},
        "predicted_roles": {"bolts": pred.role_counts()[0], "nuts": pred.role_counts()[1],
                            "washers": pred.role_counts()[2], "bearings": pred.role_counts()[3]},
        "truth_unresolved_axis_groups": truth.stats.unresolved_groups,
        "caveat": "truth is L2 from the engineer's labels, prediction is L2 from the matcher on \
                   stripped geometry; both use the same projector, so this measures what \
                   identification error costs, not whether the stacks are physically real",
    }))
}

/// F1 as a percentage to one decimal, from the counts rather than from the already-rounded
/// precision and recall (rounding those first can move the last digit).
fn f1_pct(tp: usize, fp: usize, fnn: usize) -> f64 {
    let d = 2 * tp + fp + fnn;
    if d == 0 {
        0.0
    } else {
        (200.0 * tp as f64 / d as f64 * 10.0).round() / 10.0
    }
}

#[cfg(test)]
mod tests {
    use super::f1_pct;

    #[test]
    fn f1_comes_from_counts_not_rounded_percentages() {
        // 166 exact of 186 predicted and 177 true: 2·166/363 = 91.46%, which rounds to 91.5.
        // Rounding precision (89.2) and recall (93.8) first gives 91.4.
        assert_eq!(f1_pct(166, 20, 11), 91.5);
        assert_eq!(f1_pct(0, 0, 0), 0.0);
        assert_eq!(f1_pct(16, 0, 0), 100.0);
    }
}
