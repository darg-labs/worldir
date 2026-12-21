//! Topology traversal over the STEP entity graph.
//!
//! Everything here is pointer-chasing through the parsed entity table. No geometry is evaluated
//! and no kernel is involved — this is what ADR-0003 means in practice.

use rustc_hash::FxHashSet;
use step::EntityTable;

/// Collect the `ADVANCED_FACE` ids reachable from a shape-representation item.
///
/// Handles the solid and shell forms that account for essentially all mechanical B-Rep:
/// `MANIFOLD_SOLID_BREP`, `BREP_WITH_VOIDS`, `SHELL_BASED_SURFACE_MODEL`,
/// `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`, and bare `CLOSED_SHELL`/`OPEN_SHELL`.
pub fn faces_of_item(t: &EntityTable, item: u32, out: &mut Vec<u32>, seen: &mut FxHashSet<u32>) {
    if !seen.insert(item) {
        return;
    }
    let Some(e) = t.get(item) else { return };
    match t.type_name(e.type_id) {
        "ADVANCED_FACE" | "FACE_SURFACE" => out.push(item),
        "CLOSED_SHELL" | "OPEN_SHELL" | "CONNECTED_FACE_SET" => {
            if let Some(fs) = e.arg(1).and_then(|v| v.ref_list()) {
                for f in fs {
                    faces_of_item(t, f, out, seen);
                }
            }
        }
        "MANIFOLD_SOLID_BREP" => {
            if let Some(s) = e.arg_ref(1) {
                faces_of_item(t, s, out, seen);
            }
        }
        "BREP_WITH_VOIDS" => {
            if let Some(s) = e.arg_ref(1) {
                faces_of_item(t, s, out, seen);
            }
            if let Some(voids) = e.arg(2).and_then(|v| v.ref_list()) {
                for v in voids {
                    faces_of_item(t, v, out, seen);
                }
            }
        }
        "SHELL_BASED_SURFACE_MODEL" | "SHELL_BASED_WIREFRAME_MODEL" => {
            if let Some(shells) = e.arg(1).and_then(|v| v.ref_list()) {
                for s in shells {
                    faces_of_item(t, s, out, seen);
                }
            }
        }
        "ORIENTED_CLOSED_SHELL" | "ORIENTED_OPEN_SHELL" => {
            if let Some(s) = e.arg_ref(2).or_else(|| e.arg_ref(1)) {
                faces_of_item(t, s, out, seen);
            }
        }
        // Anything else at item level (placements, styled items, curves) carries no faces.
        _ => {}
    }
}

/// Exact axis-aligned bounds of a circular edge.
///
/// A circle of radius `r` about unit normal `n` has half-extent `r·√(1−nᵢ²)` along axis `i`.
/// This is exact for any orientation, not a conservative box.
///
/// This matters more than it looks. Voron 2.4 contains **75,192 `CIRCLE` entities**, and a full
/// circular edge often carries one vertex or none — the seam. A bounds computed from vertices
/// alone therefore misses most of a rotationally-symmetric part: an M3 washer (7.0 mm outside
/// diameter) measured **1.90 mm** across, and every fastener's middle extent was short
/// (the `M3x8 SHCS` read 5.50 × 2.89 × 11.00, where the 2.89 should be 5.50).
fn circle_bounds(t: &EntityTable, curve: u32, bbox: &mut [f64; 6]) -> bool {
    let Some(e) = t.get(curve) else { return false };
    if t.type_name(e.type_id) != "CIRCLE" {
        return false;
    }
    // CIRCLE(name, position, radius)
    let (Some(pl), Some(r)) = (
        e.arg_ref(1).and_then(|p| step::placement(t, p)),
        e.arg_f64(2),
    ) else {
        return false;
    };
    let n = pl.axis;
    let c = pl.origin;
    for i in 0..3 {
        let half = r * (1.0 - n[i] * n[i]).max(0.0).sqrt();
        if c[i] - half < bbox[i] {
            bbox[i] = c[i] - half;
        }
        if c[i] + half > bbox[3 + i] {
            bbox[3 + i] = c[i] + half;
        }
    }
    true
}

/// Expand a bounding box to cover a face's bounding edges.
///
/// Uses vertices **and** exact circular-edge bounds. See [`circle_bounds`] for why vertices alone
/// are badly insufficient on rotationally-symmetric geometry.
pub fn face_bbox(t: &EntityTable, face: u32, bbox: &mut [f64; 6]) {
    let Some(e) = t.get(face) else { return };
    let Some(bounds) = e.arg(1).and_then(|v| v.ref_list()) else {
        return;
    };
    for b in bounds {
        let Some(be) = t.get(b) else { continue };
        let Some(lp) = be.arg_ref(1) else { continue };
        let Some(le) = t.get(lp) else { continue };
        if t.type_name(le.type_id) != "EDGE_LOOP" {
            // Vertex and poly loops carry only points; the vertex path covers them.
            let mut pts = Vec::new();
            loop_vertices(t, lp, &mut pts);
            for p in pts {
                expand_bbox(bbox, p);
            }
            continue;
        }
        let Some(edges) = le.arg(1).and_then(|v| v.ref_list()) else {
            continue;
        };
        for oe in edges {
            let Some(oee) = t.get(oe) else { continue };
            let Some(ec) = oee.arg_ref(3) else { continue };
            let Some(ece) = t.get(ec) else { continue };
            // EDGE_CURVE(name, start_vertex, end_vertex, curve, same_sense)
            if let Some(curve) = ece.arg_ref(3) {
                circle_bounds(t, curve, bbox);
            }
            for i in [1usize, 2] {
                if let Some(v) = ece.arg_ref(i) {
                    if let Some(p) = vertex_point(t, v) {
                        expand_bbox(bbox, p);
                    }
                }
            }
        }
    }
}

/// Collect the distinct vertex coordinates bounding a face.
///
/// Walks `FACE_*_BOUND → EDGE_LOOP → ORIENTED_EDGE → EDGE_CURVE → VERTEX_POINT →
/// CARTESIAN_POINT`. These points are what give faces their extent without evaluating any
/// surface — the axial spread of a cylinder's vertices *is* its depth.
pub fn face_vertices(t: &EntityTable, face: u32, out: &mut Vec<[f64; 3]>) {
    let Some(e) = t.get(face) else { return };
    let Some(bounds) = e.arg(1).and_then(|v| v.ref_list()) else {
        return;
    };
    for b in bounds {
        let Some(be) = t.get(b) else { continue };
        // FACE_OUTER_BOUND / FACE_BOUND(name, loop, orientation)
        let Some(lp) = be.arg_ref(1) else { continue };
        loop_vertices(t, lp, out);
    }
}

fn loop_vertices(t: &EntityTable, lp: u32, out: &mut Vec<[f64; 3]>) {
    let Some(le) = t.get(lp) else { return };
    match t.type_name(le.type_id) {
        "EDGE_LOOP" => {
            let Some(edges) = le.arg(1).and_then(|v| v.ref_list()) else {
                return;
            };
            for oe in edges {
                let Some(oee) = t.get(oe) else { continue };
                // ORIENTED_EDGE(name, *, *, edge_element, orientation)
                let Some(ec) = oee.arg_ref(3) else { continue };
                let Some(ece) = t.get(ec) else { continue };
                // EDGE_CURVE(name, start_vertex, end_vertex, curve, same_sense)
                for i in [1usize, 2] {
                    if let Some(v) = ece.arg_ref(i) {
                        if let Some(p) = vertex_point(t, v) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        "VERTEX_LOOP" => {
            if let Some(v) = le.arg_ref(1) {
                if let Some(p) = vertex_point(t, v) {
                    out.push(p);
                }
            }
        }
        "POLY_LOOP" => {
            if let Some(pts) = le.arg(1).and_then(|v| v.ref_list()) {
                for p in pts {
                    if let Some(c) = step::point(t, p) {
                        out.push(c);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Radii of the CIRCLE curves bounding a face.
///
/// The entity-graph answer to "is this a hole or a fillet", and the only one that works on a B-Rep.
/// A bore's cylindrical face is closed by circular edges of its own radius — the mouths. An edge
/// fillet is bounded by lines and by the two tangent curves it blends, and never by a circle of its
/// own radius. Sense cannot tell them apart because an INTERNAL round is concave exactly like a
/// hole, and arc coverage cannot either because a B-Rep carries vertices only at edges.
///
/// Pure entity-graph reading in the spirit of ADR-0003: `EDGE_CURVE.curve` is already walked here
/// for vertices, and a `CIRCLE` carries its radius as file data.
/// Radii are POSITIVE for a closed circle and NEGATIVE for an open arc of the same radius.
/// Sign is the discriminator; magnitude alone is shared by bores and fillets alike.
pub fn face_circle_radii(t: &EntityTable, face: u32, out: &mut Vec<f64>) {
    let Some(e) = t.get(face) else { return };
    let Some(bounds) = e.arg(1).and_then(|v| v.ref_list()) else {
        return;
    };
    for b in bounds {
        let Some(be) = t.get(b) else { continue };
        let Some(lp) = be.arg_ref(1) else { continue };
        let Some(le) = t.get(lp) else { continue };
        if t.type_name(le.type_id) != "EDGE_LOOP" {
            continue;
        }
        let Some(edges) = le.arg(1).and_then(|v| v.ref_list()) else {
            continue;
        };
        for oe in edges {
            let Some(oee) = t.get(oe) else { continue };
            // ORIENTED_EDGE(name, *, *, edge_element, orientation)
            let Some(ec) = oee.arg_ref(3) else { continue };
            let Some(ece) = t.get(ec) else { continue };
            // EDGE_CURVE(name, start_vertex, end_vertex, curve, same_sense)
            let Some(cv) = ece.arg_ref(3) else { continue };
            let Some(cve) = t.get(cv) else { continue };
            // CIRCLE(name, position, radius)
            if t.type_name(cve.type_id) == "CIRCLE" {
                if let Some(r) = cve.arg_f64(2) {
                    // A CLOSED circle — start and end vertex are the same point — is a bore's
                    // mouth. An arc with distinct endpoints is a fillet's end cap, which carries
                    // exactly the same radius and is the reason radius alone proves nothing.
                    let ends: Vec<[f64; 3]> = [1usize, 2]
                        .iter()
                        .filter_map(|&i| ece.arg_ref(i).and_then(|v| vertex_point(t, v)))
                        .collect();
                    let closed = match ends.as_slice() {
                        [a, b] => (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6),
                        _ => true,
                    };
                    out.push(if closed { r } else { -r });
                }
            }
        }
    }
}

/// `VERTEX_POINT(name, point)` → coordinates.
pub fn vertex_point(t: &EntityTable, v: u32) -> Option<[f64; 3]> {
    let e = t.get(v)?;
    step::point(t, e.arg_ref(1)?)
}

/// Expand an axis-aligned bounding box to include a point. `bbox` is
/// `[min_x, min_y, min_z, max_x, max_y, max_z]`.
#[inline]
pub fn expand_bbox(bbox: &mut [f64; 6], p: [f64; 3]) {
    for i in 0..3 {
        if p[i] < bbox[i] {
            bbox[i] = p[i];
        }
        if p[i] > bbox[3 + i] {
            bbox[3 + i] = p[i];
        }
    }
}

pub const EMPTY_BBOX: [f64; 6] = [
    f64::INFINITY,
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
];

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashSet;

    const SOLID: &str = r#"ISO-10303-21;
HEADER;
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(0.,0.,10.));
#3=VERTEX_POINT('',#1);
#4=VERTEX_POINT('',#2);
#5=LINE('',#1,#20);
#6=EDGE_CURVE('',#3,#4,#5,.T.);
#7=ORIENTED_EDGE('',*,*,#6,.T.);
#8=EDGE_LOOP('',(#7));
#9=FACE_OUTER_BOUND('',#8,.T.);
#10=DIRECTION('',(0.,0.,1.));
#11=DIRECTION('',(1.,0.,0.));
#12=AXIS2_PLACEMENT_3D('',#1,#10,#11);
#13=CYLINDRICAL_SURFACE('',#12,1.5);
#14=ADVANCED_FACE('',(#9),#13,.T.);
#15=CLOSED_SHELL('',(#14));
#16=MANIFOLD_SOLID_BREP('body',#15);
#20=VECTOR('',#10,1.);
ENDSEC;
"#;

    fn table() -> EntityTable {
        step::parse(SOLID.as_bytes()).unwrap().1
    }

    #[test]
    fn walks_solid_to_faces() {
        let t = table();
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        faces_of_item(&t, 16, &mut out, &mut seen);
        assert_eq!(out, vec![14]);
    }

    #[test]
    fn walks_a_bare_shell_too() {
        let t = table();
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        faces_of_item(&t, 15, &mut out, &mut seen);
        assert_eq!(out, vec![14]);
    }

    #[test]
    fn traversal_terminates_on_cycles() {
        // Malformed files with a shell referencing itself must not hang the compiler.
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=CLOSED_SHELL('',(#1));\nENDSEC;\n";
        let t = step::parse(src.as_bytes()).unwrap().1;
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        faces_of_item(&t, 1, &mut out, &mut seen);
        assert!(out.is_empty());
    }

    #[test]
    fn collects_face_vertices_through_the_loop_chain() {
        let t = table();
        let mut v = Vec::new();
        face_vertices(&t, 14, &mut v);
        assert!(v.contains(&[0.0, 0.0, 0.0]));
        assert!(v.contains(&[0.0, 0.0, 10.0]));
    }

    #[test]
    fn bbox_expands_over_points() {
        let mut b = EMPTY_BBOX;
        expand_bbox(&mut b, [1.0, -2.0, 3.0]);
        expand_bbox(&mut b, [-1.0, 5.0, 0.0]);
        assert_eq!(b, [-1.0, -2.0, 0.0, 1.0, 5.0, 3.0]);
    }

    #[test]
    fn missing_entities_do_not_panic() {
        let t = table();
        let mut v = Vec::new();
        face_vertices(&t, 9999, &mut v);
        assert!(v.is_empty());
        assert_eq!(vertex_point(&t, 9999), None);
    }
}
