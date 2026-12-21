//! Extract catalogue-comparable measurements from L0.
//!
//! Pure geometry in, dimensions out. This pass never sees a label — it is the input to the
//! dimensional matcher, and keeping it label-blind is what makes the T1 benchmark honest.

use eir::{Face, Part, SurfaceKind};

/// Dimensions the matcher compares against published tables, in mm.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Measured {
    /// Distinct cylindrical-face diameters, ascending, deduplicated at 1 µm. Union of the two below.
    pub cylinder_diameters: Vec<f64>,
    /// External cylinders — material on the inside. A screw's shank is one of these.
    pub shaft_diameters: Vec<f64>,
    /// Internal cylinders — material on the outside. A bore is one of these.
    pub bore_diameters: Vec<f64>,
    /// Longest bounding-box extent — head-to-tip for a screw.
    pub overall_length: Option<f64>,
    /// Second-longest extent. Weak head-diameter proxy.
    pub cross_extent: Option<f64>,
    /// Smallest extent. For a plate-like part (nut, washer) this is its thickness.
    pub min_extent: Option<f64>,
    /// Largest conical-face radius, mm. A countersunk head is a cone reaching most of the head
    /// radius; a chamfer is a cone reaching barely past the shank. This distinguishes them.
    pub max_cone_radius: Option<f64>,
    /// Axial height of the head, mm. See the derivation above `measure`.
    pub head_height: Option<f64>,
    pub n_faces: u32,
}

/// Measure one part from its L0 rows.
///
/// # Why the bounding box is used this way
///
/// `Part.bbox` is accumulated from the vertices reachable through the face-loop chain, so it is
/// not a true tight bound: a full circular edge may carry one vertex or none (the seam), leaving
/// some extents short. Measured on the Voron `M3x8 SHCS` the box came out
/// 5.50 × 2.89 × 11.00 — the 11.00 (overall length) and 5.50 (head diameter) are right, while
/// the 2.89 is a vertex-coverage artefact rather than a real dimension.
///
/// All three extents are returned, sorted descending, and the matcher picks per part kind: an
/// elongated part (screw) is matched on the largest extent as its length, a plate-like part (nut,
/// washer) on the largest as its outer dimension and the smallest as its thickness. The middle
/// extent is the least trustworthy and is used only as a weak head-diameter hint.
/// Bounding vertices of each face, in the part's frame, parallel to `faces`.
///
/// Empty is accepted and means "not supplied": dimensions that need it are withheld rather than
/// guessed, so a caller without the STEP table loses discrimination but never gains a wrong answer.
pub type FaceVerts<'a> = &'a [Vec<[f64; 3]>];

/// Axial height of the head: the largest-radius **external** cylinder's extent along its own axis.
///
/// This is the dimension the matcher has been missing. Overall length and cross extent cannot
/// separate an ISO 4762 M3×8 (8 + 3.0 head) from an ISO 1207 M3×9 (9 + 2.0 head): both are
/// 11.00 mm long and 5.5 across. Their head heights are 3.0 and 2.0.
///
/// Measured the way hole depth already is — project the face's bounding vertices onto its axis and
/// take the span — which is proven on 57,354 holes rather than newly invented here. `area/(2πrh)`
/// would be neater but L0 leaves face area `NotComputed`, so there is nothing to divide.
///
/// Deliberately **not** the cone discriminator that failed before (see `Measured::max_cone_radius`):
/// that asked whether a cone existed anywhere and caught every cap screw's head chamfer and hex
/// socket. This asks how tall one specific cylinder is.
///
/// `None` when the head is not a cylinder at all — a countersunk head is a cone — or when vertices
/// were not supplied. Both are withheld rather than guessed.
fn head_cylinder_height(faces: &[Face], verts: FaceVerts<'_>) -> Option<f64> {
    if verts.len() != faces.len() {
        return None;
    }
    let mut best_r = 0.0f64;
    for f in faces
        .iter()
        .filter(|f| f.kind == SurfaceKind::Cylinder && f.orientation)
    {
        if let Some(r) = f.radius().filter(|r| r.is_finite() && *r > 0.0) {
            best_r = best_r.max(r);
        }
    }
    if best_r <= 1e-6 {
        return None;
    }
    // Every face at that radius, because an exporter may split one head into several cylindrical
    // patches; taking one would report a fraction of the true height.
    let (mut lo, mut hi, mut n) = (f64::INFINITY, f64::NEG_INFINITY, 0usize);
    for (f, vs) in faces.iter().zip(verts.iter()) {
        if f.kind != SurfaceKind::Cylinder || !f.orientation {
            continue;
        }
        if f.radius().is_none_or(|r| (r - best_r).abs() > 1e-3) {
            continue;
        }
        let d = f.direction();
        for v in vs {
            let t = v[0] * d[0] + v[1] * d[1] + v[2] * d[2];
            lo = lo.min(t);
            hi = hi.max(t);
            n += 1;
        }
    }
    (n >= 2 && hi > lo).then_some(hi - lo)
}

pub fn measure(part: &Part, faces: &[Face], verts: FaceVerts<'_>) -> Measured {
    // A cylinder's face sense says which side the material is on, and STEP records it:
    // `ADVANCED_FACE.same_sense`. A cylinder's natural normal points radially outward, so a face
    // agreeing with it has material inside — a SHAFT. One opposing it has material outside — a
    // BORE.
    //
    // The distinction is load-bearing. Without it a GT2 idler pulley with a Ø8 bore and an 18mm
    // height matched `iso10642:M8x18` at score 0.001, because a screw's Ø8 thread and an idler's
    // Ø8 bore are the same number. A thread is an external feature; a bore can never be one.
    let mut shafts: Vec<f64> = Vec::new();
    let mut bores: Vec<f64> = Vec::new();
    for f in faces.iter().filter(|f| f.kind == SurfaceKind::Cylinder) {
        let Some(r) = f.radius() else { continue };
        if !r.is_finite() || r <= 0.0 {
            continue;
        }
        if f.orientation {
            shafts.push(r * 2.0)
        } else {
            bores.push(r * 2.0)
        }
    }
    let tidy = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    };
    tidy(&mut shafts);
    tidy(&mut bores);
    let mut diameters: Vec<f64> = shafts.iter().chain(bores.iter()).copied().collect();
    tidy(&mut diameters);

    let head_height = head_cylinder_height(faces, verts);

    let max_cone_radius = faces
        .iter()
        .filter(|f| f.kind == SurfaceKind::Cone)
        .filter_map(|f| f.radius())
        .filter(|r| r.is_finite() && *r > 0.0)
        .fold(None, |acc: Option<f64>, r| {
            Some(acc.map_or(r, |a| a.max(r)))
        });

    let mut extents = [
        part.bbox[3] - part.bbox[0],
        part.bbox[4] - part.bbox[1],
        part.bbox[5] - part.bbox[2],
    ];
    extents.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let valid = |v: f64| (v.is_finite() && v > 1e-6).then_some(v);

    Measured {
        cylinder_diameters: diameters,
        shaft_diameters: shafts,
        bore_diameters: bores,
        overall_length: valid(extents[0]),
        cross_extent: valid(extents[1]),
        min_extent: valid(extents[2]),
        max_cone_radius,
        head_height,
        n_faces: part.n_faces,
    }
}

impl From<Measured> for catalog::Measured {
    fn from(m: Measured) -> Self {
        catalog::Measured {
            cylinder_diameters: m.cylinder_diameters,
            shaft_diameters: m.shaft_diameters,
            bore_diameters: m.bore_diameters,
            overall_length: m.overall_length,
            cross_extent: m.cross_extent,
            min_extent: m.min_extent,
            max_cone_radius: m.max_cone_radius,
            head_height: m.head_height,
            n_faces: m.n_faces,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eir::{Determined, EntityId, FrameKind, Kind, Ref, ShapeHash, SurfaceParams};

    fn face(id: u128, kind: SurfaceKind, radius: f64) -> Face {
        Face {
            id: EntityId::new(0, Kind::Face, id),
            part: Ref::new(Kind::Part, EntityId::new(0, Kind::Part, 0)),
            kind,
            params: match kind {
                SurfaceKind::Cylinder => SurfaceParams::Cylinder { radius },
                SurfaceKind::Plane => SurfaceParams::Plane,
                _ => SurfaceParams::Freeform,
            },
            axis: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            area: Determined::NotComputed,
            orientation: true,
            n_loops: 1,
        }
    }

    /// A cylindrical face at `radius`, `orientation` true meaning material inside (a shaft).
    fn cyl(radius: f64, axis: [f64; 6], orientation: bool) -> Face {
        let mut f = face(0, SurfaceKind::Cylinder, radius);
        f.axis = axis;
        f.orientation = orientation;
        f
    }

    fn part(bbox: [f64; 6], n_faces: u32) -> Part {
        Part {
            id: EntityId::new(0, Kind::Part, 1),
            shape_hash: ShapeHash([0; 16]),
            frame: FrameKind::Degenerate,
            volume: Determined::NotComputed,
            area: 0.0,
            centroid: [0.0; 3],
            bbox,
            n_solids: 0,
            n_shells: 0,
            n_faces,
            n_edges: 0,
            n_verts: 0,
            face_kind_hist: [0; 8],
            labels: vec![],
        }
    }

    #[test]
    fn measures_the_real_voron_m3x8_shcs() {
        // Radii and bbox exactly as the compiler reported them on Voron 2.4.
        let faces = vec![
            face(0, SurfaceKind::Cylinder, 0.921),
            face(1, SurfaceKind::Cylinder, 1.443),
            face(2, SurfaceKind::Cylinder, 1.500),
            face(3, SurfaceKind::Cylinder, 2.585),
            face(4, SurfaceKind::Plane, 0.0),
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 5.50, 2.89, 11.00], 21), &faces, &[]);
        assert_eq!(m.overall_length, Some(11.00));
        assert_eq!(m.min_extent, Some(2.89));
        assert_eq!(
            m.cross_extent,
            Some(5.50),
            "the 2.89 vertex artefact must be discarded"
        );
        assert_eq!(m.cylinder_diameters, vec![1.842, 2.886, 3.000, 5.170]);
        // The whole point: 3.000 is present, so M3 is a thread candidate.
        assert!(catalog::Measured::from(m)
            .thread_candidates()
            .contains(&3.0));
    }

    #[test]
    fn ignores_non_cylindrical_faces() {
        let faces = vec![
            face(0, SurfaceKind::Plane, 0.0),
            face(1, SurfaceKind::BSpline, 0.0),
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 2), &faces, &[]);
        assert!(m.cylinder_diameters.is_empty());
    }

    #[test]
    fn deduplicates_coincident_diameters() {
        // A hole modelled as several coaxial faces of the same radius is one diameter.
        let faces = vec![
            face(0, SurfaceKind::Cylinder, 1.5),
            face(1, SurfaceKind::Cylinder, 1.5000004),
            face(2, SurfaceKind::Cylinder, 2.75),
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 3), &faces, &[]);
        assert_eq!(m.cylinder_diameters.len(), 2);
    }

    #[test]
    fn head_height_is_the_largest_external_cylinder_span() {
        // An M3 cap screw: a Ø5.5 head cylinder and a Ø3.0 shank, coaxial on Z. The head spans
        // 8.0..11.0, so 3.0 -- and the shank must not be mistaken for it despite being longer.
        let faces = vec![
            cyl(2.75, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true),
            cyl(1.50, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true),
        ];
        let verts = vec![
            vec![[0.0, 0.0, 8.0], [0.0, 0.0, 11.0]],
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 8.0]],
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 5.5, 5.5, 11.0], 2), &faces, &verts);
        assert_eq!(m.head_height, Some(3.0));
    }

    #[test]
    fn a_bore_is_never_read_as_a_head() {
        // A wide BORE is material-outside and cannot be a head, however large. Without the
        // orientation check an idler pulley's bore would report as a very tall head.
        let faces = vec![
            cyl(6.0, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], false),
            cyl(2.75, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true),
        ];
        let verts = vec![
            vec![[0.0, 0.0, 0.0], [0.0, 0.0, 18.0]],
            vec![[0.0, 0.0, 8.0], [0.0, 0.0, 11.0]],
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 12.0, 12.0, 18.0], 2), &faces, &verts);
        assert_eq!(
            m.head_height,
            Some(3.0),
            "the Ø2.75 shaft is the head, not the Ø6 bore"
        );
    }

    #[test]
    fn a_head_split_into_patches_is_summed_not_sampled() {
        // Exporters split one cylindrical head into several patches. Taking one would report a
        // fraction of the true height.
        let faces = vec![
            cyl(2.75, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true),
            cyl(2.75, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true),
        ];
        let verts = vec![
            vec![[0.0, 0.0, 8.0], [0.0, 0.0, 9.5]],
            vec![[0.0, 0.0, 9.5], [0.0, 0.0, 11.0]],
        ];
        let m = measure(&part([0.0, 0.0, 0.0, 5.5, 5.5, 11.0], 2), &faces, &verts);
        assert_eq!(m.head_height, Some(3.0));
    }

    #[test]
    fn without_vertices_the_dimension_is_withheld_not_guessed() {
        let faces = vec![cyl(2.75, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0], true)];
        assert_eq!(measure(&part([0.0; 6], 1), &faces, &[]).head_height, None);
    }

    #[test]
    fn an_empty_bbox_yields_no_extents_rather_than_zeros() {
        let m = measure(&part([0.0; 6], 0), &[], &[]);
        assert_eq!(m.overall_length, None);
        assert_eq!(m.cross_extent, None);
    }

    #[test]
    fn extents_are_returned_largest_first_regardless_of_axis_order() {
        let a = measure(&part([0.0, 0.0, 0.0, 11.0, 5.5, 2.89], 1), &[], &[]);
        let b = measure(&part([0.0, 0.0, 0.0, 2.89, 11.0, 5.5], 1), &[], &[]);
        assert_eq!(a.overall_length, b.overall_length);
        assert_eq!(a.cross_extent, b.cross_extent);
    }

    #[test]
    fn measurement_is_deterministic() {
        let faces = vec![
            face(0, SurfaceKind::Cylinder, 1.5),
            face(1, SurfaceKind::Cylinder, 2.75),
        ];
        let p = part([0.0, 0.0, 0.0, 5.5, 2.9, 11.0], 21);
        assert_eq!(measure(&p, &faces, &[]), measure(&p, &faces, &[]));
    }
}
