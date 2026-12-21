//! Thin typed views over the ~15 entity types L0 needs.
//!
//! These are shared across AP203, AP214 and AP242 with the same names and argument orders,
//! which is what lets one set of views serve every schema in the corpus.

use crate::entity::{EntityTable, Value};
use eir::{LengthUnit, SurfaceKind, SurfaceParams};

/// `CARTESIAN_POINT('', (x, y, z))` — in the file's declared units.
pub fn point(t: &EntityTable, id: u32) -> Option<[f64; 3]> {
    let e = t.get(id)?;
    let c = e.arg(1)?.real_list()?;
    Some([
        *c.first()?,
        c.get(1).copied().unwrap_or(0.0),
        c.get(2).copied().unwrap_or(0.0),
    ])
}

/// `DIRECTION('', (x, y, z))`, normalised. `None` if the vector is degenerate.
pub fn direction(t: &EntityTable, id: u32) -> Option<[f64; 3]> {
    let e = t.get(id)?;
    let c = e.arg(1)?.real_list()?;
    let v = [
        *c.first()?,
        c.get(1).copied().unwrap_or(0.0),
        c.get(2).copied().unwrap_or(0.0),
    ];
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n <= f64::EPSILON {
        return None;
    }
    Some([v[0] / n, v[1] / n, v[2] / n])
}

/// A coordinate frame: origin, primary axis, reference direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub origin: [f64; 3],
    /// The Z axis. Defaults to +Z when the file omits it, per Part 21.
    pub axis: [f64; 3],
    /// The X reference direction. Defaults to +X.
    pub ref_dir: [f64; 3],
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            ref_dir: [1.0, 0.0, 0.0],
        }
    }
}

impl Placement {
    /// Row-major 3×4 affine `[r00 r01 r02 tx r10 .. tz]`, with the frame orthonormalised by
    /// Gram-Schmidt. Exporters routinely emit a `ref_dir` that is not exactly perpendicular to
    /// `axis`; taking it as-is accumulates skew down a deep assembly tree.
    pub fn to_matrix(self) -> [f64; 12] {
        let z = self.axis;
        let d = self.ref_dir;
        let dot = d[0] * z[0] + d[1] * z[1] + d[2] * z[2];
        let mut x = [d[0] - dot * z[0], d[1] - dot * z[1], d[2] - dot * z[2]];
        let n = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        if n <= 1e-12 {
            // ref_dir was parallel to axis: pick any perpendicular deterministically.
            x = if z[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let dot = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
            x = [x[0] - dot * z[0], x[1] - dot * z[1], x[2] - dot * z[2]];
            let n = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
            x = [x[0] / n, x[1] / n, x[2] / n];
        } else {
            x = [x[0] / n, x[1] / n, x[2] / n];
        }
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        [
            x[0],
            y[0],
            z[0],
            self.origin[0],
            x[1],
            y[1],
            z[1],
            self.origin[1],
            x[2],
            y[2],
            z[2],
            self.origin[2],
        ]
    }
}

/// `AXIS2_PLACEMENT_3D('', point, axis, ref_direction)`.
pub fn placement(t: &EntityTable, id: u32) -> Option<Placement> {
    let e = t.get(id)?;
    let origin = e.arg_ref(1).and_then(|p| point(t, p))?;
    let axis = e
        .arg_ref(2)
        .and_then(|d| direction(t, d))
        .unwrap_or([0.0, 0.0, 1.0]);
    let ref_dir = e
        .arg_ref(3)
        .and_then(|d| direction(t, d))
        .unwrap_or([1.0, 0.0, 0.0]);
    Some(Placement {
        origin,
        axis,
        ref_dir,
    })
}

/// Compose two row-major 3×4 affines: `a ∘ b` (apply `b`, then `a`).
pub fn compose(a: &[f64; 12], b: &[f64; 12]) -> [f64; 12] {
    let mut out = [0.0; 12];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 4 + c] = a[r * 4] * b[c] + a[r * 4 + 1] * b[4 + c] + a[r * 4 + 2] * b[8 + c];
        }
        out[r * 4 + 3] =
            a[r * 4] * b[3] + a[r * 4 + 1] * b[7] + a[r * 4 + 2] * b[11] + a[r * 4 + 3];
    }
    out
}

pub const IDENTITY: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// A surface, read directly from its entity.
///
/// **This function is ADR-0003.** For the 88.4% analytic case every parameter is a field in the
/// record; no evaluation, no kernel, no tessellation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub kind: SurfaceKind,
    pub params: SurfaceParams,
    pub placement: Placement,
}

pub fn surface(t: &EntityTable, id: u32) -> Option<Surface> {
    let e = t.get(id)?;
    let ty = t.type_name(e.type_id);
    // Arg 1 is the placement for every analytic surface type in AP203/214/242.
    let pl = e
        .arg_ref(1)
        .and_then(|p| placement(t, p))
        .unwrap_or_default();
    let (kind, params) = match ty {
        "PLANE" => (SurfaceKind::Plane, SurfaceParams::Plane),
        "CYLINDRICAL_SURFACE" => (
            SurfaceKind::Cylinder,
            SurfaceParams::Cylinder {
                radius: e.arg_f64(2)?,
            },
        ),
        "CONICAL_SURFACE" => (
            SurfaceKind::Cone,
            SurfaceParams::Cone {
                radius: e.arg_f64(2)?,
                half_angle: e.arg_f64(3)?,
            },
        ),
        "SPHERICAL_SURFACE" => (
            SurfaceKind::Sphere,
            SurfaceParams::Sphere {
                radius: e.arg_f64(2)?,
            },
        ),
        "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => (
            SurfaceKind::Torus,
            SurfaceParams::Torus {
                major: e.arg_f64(2)?,
                minor: e.arg_f64(3)?,
            },
        ),
        "B_SPLINE_SURFACE_WITH_KNOTS"
        | "B_SPLINE_SURFACE"
        | "RATIONAL_B_SPLINE_SURFACE"
        | "BEZIER_SURFACE"
        | "UNIFORM_SURFACE"
        | "QUASI_UNIFORM_SURFACE" => (SurfaceKind::BSpline, SurfaceParams::Freeform),
        "SURFACE_OF_REVOLUTION" => (SurfaceKind::Revolution, SurfaceParams::Freeform),
        "SURFACE_OF_LINEAR_EXTRUSION" => (SurfaceKind::Extrusion, SurfaceParams::Freeform),
        _ => return None,
    };
    Some(Surface {
        kind,
        params,
        placement: pl,
    })
}

/// `ADVANCED_FACE(name, bounds[], surface, same_sense)`.
#[derive(Debug, Clone)]
pub struct AdvancedFace {
    pub surface_ref: u32,
    pub bounds: Vec<u32>,
    pub same_sense: bool,
}

pub fn advanced_face(t: &EntityTable, id: u32) -> Option<AdvancedFace> {
    let e = t.get(id)?;
    Some(AdvancedFace {
        bounds: e.arg(1)?.ref_list().unwrap_or_default(),
        surface_ref: e.arg_ref(2)?,
        same_sense: e
            .arg(3)
            .and_then(Value::as_enum)
            .is_none_or(|s| s.eq_ignore_ascii_case("T")),
    })
}

/// `PRODUCT(id, name, description, frame_of_reference[])`.
///
/// Argument 0 is the identifier and argument 1 the display name. Exporters differ over which
/// carries the human label, so callers should prefer the first non-empty of the two — that is
/// what [`product_label`] does.
pub fn product_label(t: &EntityTable, id: u32) -> Option<String> {
    let e = t.get(id)?;
    let a = e.arg_str(0).unwrap_or("");
    let b = e.arg_str(1).unwrap_or("");
    let s = if !a.is_empty() { a } else { b };
    if s.is_empty() {
        None
    } else {
        Some(s.to_owned())
    }
}

/// Length unit from a `SI_UNIT` / `CONVERSION_BASED_UNIT` declaration.
///
/// STEP declares units as complex instances (`(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)
/// LENGTH_UNIT())`), which the parser flattens — so the prefix and name land as plain enum
/// arguments here.
pub fn length_unit(t: &EntityTable) -> LengthUnit {
    for e in t.iter() {
        if !e.complex && t.type_name(e.type_id) != "SI_UNIT" {
            continue;
        }
        let mut prefix = None;
        let mut name = None;
        for a in e.args.iter() {
            if let Some(s) = a.as_enum() {
                match s.to_ascii_uppercase().as_str() {
                    "METRE" => name = Some("METRE"),
                    "MILLI" => prefix = Some("MILLI"),
                    "CENTI" => prefix = Some("CENTI"),
                    _ => {}
                }
            }
        }
        if name == Some("METRE") {
            return match prefix {
                Some("MILLI") => LengthUnit::Millimetre,
                Some("CENTI") => LengthUnit::Centimetre,
                None => LengthUnit::Metre,
                _ => LengthUnit::Unknown,
            };
        }
    }
    // Inch-based files declare a CONVERSION_BASED_UNIT whose name says so.
    for e in t.of_type("CONVERSION_BASED_UNIT") {
        if let Some(n) = e.arg_str(0) {
            let n = n.to_ascii_uppercase();
            if n.contains("INCH") {
                return LengthUnit::Inch;
            }
            if n.contains("FOOT") || n.contains("FEET") {
                return LengthUnit::Foot;
            }
        }
    }
    LengthUnit::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    const SRC: &str = r#"ISO-10303-21;
HEADER;
FILE_SCHEMA (('AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(1.,2.,3.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CYLINDRICAL_SURFACE('',#4,1.5);
#6=CONICAL_SURFACE('',#4,2.,0.7853981633974483);
#7=TOROIDAL_SURFACE('',#4,10.,2.);
#8=SPHERICAL_SURFACE('',#4,4.);
#9=PLANE('',#4);
#10=B_SPLINE_SURFACE_WITH_KNOTS('',3,3,((#1,#1),(#1,#1)),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(4,4),(0.,1.),(0.,1.),.UNSPECIFIED.);
#11=ADVANCED_FACE('',(#12),#5,.T.);
#12=FACE_OUTER_BOUND('',#13,.T.);
#13=EDGE_LOOP('',());
#14=PRODUCT('M3x8 SHCS','M3x8 SHCS','',());
#15=(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)LENGTH_UNIT());
ENDSEC;
END-ISO-10303-21;
"#;

    fn table() -> EntityTable {
        parse(SRC.as_bytes()).unwrap().1
    }

    #[test]
    fn reads_points_and_directions() {
        let t = table();
        assert_eq!(point(&t, 1), Some([1.0, 2.0, 3.0]));
        assert_eq!(direction(&t, 2), Some([0.0, 0.0, 1.0]));
    }

    #[test]
    fn direction_is_normalised() {
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=DIRECTION('',(0.,0.,5.));\nENDSEC;\n";
        let t = parse(src.as_bytes()).unwrap().1;
        assert_eq!(direction(&t, 1), Some([0.0, 0.0, 1.0]));
    }

    #[test]
    fn reads_all_five_analytic_surfaces_with_their_parameters() {
        // ADR-0003: 88.4% of faces answer here with no kernel involved.
        let t = table();
        let cyl = surface(&t, 5).unwrap();
        assert_eq!(cyl.kind, SurfaceKind::Cylinder);
        assert_eq!(cyl.params, SurfaceParams::Cylinder { radius: 1.5 });
        assert_eq!(cyl.placement.origin, [1.0, 2.0, 3.0]);

        let cone = surface(&t, 6).unwrap();
        assert_eq!(cone.kind, SurfaceKind::Cone);
        assert!(matches!(cone.params, SurfaceParams::Cone { radius, .. } if radius == 2.0));

        assert_eq!(
            surface(&t, 7).unwrap().params,
            SurfaceParams::Torus {
                major: 10.0,
                minor: 2.0
            }
        );
        assert_eq!(
            surface(&t, 8).unwrap().params,
            SurfaceParams::Sphere { radius: 4.0 }
        );
        assert_eq!(surface(&t, 9).unwrap().kind, SurfaceKind::Plane);
    }

    #[test]
    fn freeform_surfaces_are_recognised_but_unparameterised() {
        let t = table();
        let s = surface(&t, 10).unwrap();
        assert_eq!(s.kind, SurfaceKind::BSpline);
        assert_eq!(s.params, SurfaceParams::Freeform);
        assert!(!s.kind.is_analytic());
    }

    #[test]
    fn reads_advanced_face() {
        let t = table();
        let f = advanced_face(&t, 11).unwrap();
        assert_eq!(f.surface_ref, 5);
        assert_eq!(f.bounds, vec![12]);
        assert!(f.same_sense);
    }

    #[test]
    fn reads_product_label() {
        let t = table();
        assert_eq!(product_label(&t, 14).as_deref(), Some("M3x8 SHCS"));
    }

    #[test]
    fn reads_millimetre_unit_from_a_complex_instance() {
        let t = table();
        assert_eq!(length_unit(&t), LengthUnit::Millimetre);
    }

    #[test]
    fn identity_placement_is_the_identity_matrix() {
        assert_eq!(Placement::default().to_matrix(), IDENTITY);
    }

    #[test]
    fn placement_matrix_is_orthonormal_even_when_ref_dir_is_skewed() {
        // Exporters emit non-perpendicular ref_dirs; unfixed, skew compounds down the tree.
        let p = Placement {
            origin: [1.0, 2.0, 3.0],
            axis: [0.0, 0.0, 1.0],
            ref_dir: [1.0, 0.0, 0.4],
        };
        let m = p.to_matrix();
        let col = |c: usize| [m[c], m[4 + c], m[8 + c]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for c in 0..3 {
            assert!(
                (dot(col(c), col(c)) - 1.0).abs() < 1e-12,
                "column {c} not unit length"
            );
        }
        assert!(dot(col(0), col(1)).abs() < 1e-12);
        assert!(dot(col(0), col(2)).abs() < 1e-12);
        assert!(dot(col(1), col(2)).abs() < 1e-12);
        assert_eq!([m[3], m[7], m[11]], [1.0, 2.0, 3.0]);
    }

    #[test]
    fn placement_survives_ref_dir_parallel_to_axis() {
        let p = Placement {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            ref_dir: [0.0, 0.0, 1.0],
        };
        let m = p.to_matrix();
        assert!(
            m.iter().all(|v| v.is_finite()),
            "degenerate frame produced non-finite matrix"
        );
    }

    #[test]
    fn compose_with_identity_is_a_no_op() {
        let p = Placement {
            origin: [5.0, 0.0, 0.0],
            axis: [0.0, 1.0, 0.0],
            ref_dir: [1.0, 0.0, 0.0],
        };
        let m = p.to_matrix();
        assert_eq!(compose(&IDENTITY, &m), m);
        assert_eq!(compose(&m, &IDENTITY), m);
    }

    #[test]
    fn compose_accumulates_translation() {
        let a = [1.0, 0.0, 0.0, 10.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let b = [1.0, 0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0];
        let c = compose(&a, &b);
        assert_eq!([c[3], c[7], c[11]], [15.0, 2.0, 0.0]);
    }
}
