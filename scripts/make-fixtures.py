#!/usr/bin/env python3
"""Write the synthetic STEP (AP214) fixtures in tests/fixtures/step/.

Self-authored geometry for offline tests, so CI needs no third-party CAD:

  plate_bracket.step    a base plate with two M3 tapped holes, a bracket with two
                        Ø3.4 clearance holes, and two M3x8 socket head cap screws
                        bolting the bracket down (one part, two instances).
  pin_block.step        a block with a Ø6.00 through hole and a Ø5.99 dowel pin in
                        it: a coaxial transition fit.
  bearing_housing.step  a housing with a Ø15.98 bore and a 625 ball bearing
                        (5 x 16 x 5) pressed into it: a bearing seat with
                        interference.

Shapes are simplified (no socket in the screw head, no balls in the bearing) but
the topology is real B-rep: shared edges and vertices, analytic surfaces, closed
circular edges on every bore and shaft.

Usage: python3 scripts/make-fixtures.py [OUT_DIR]   (stdlib only, deterministic)
"""

import math
import os
import sys


class Step:
    def __init__(self):
        self.lines = []

    def add(self, text):
        self.lines.append(text)
        return len(self.lines)

    # ---- geometry --------------------------------------------------------------
    def point(self, p):
        return self.add("CARTESIAN_POINT('',(%s));" % ",".join(f(c) for c in p))

    def direction(self, d):
        return self.add("DIRECTION('',(%s));" % ",".join(f(c) for c in d))

    def placement(self, origin, axis=(0, 0, 1), ref=(1, 0, 0)):
        return self.add(
            "AXIS2_PLACEMENT_3D('',#%d,#%d,#%d);"
            % (self.point(origin), self.direction(axis), self.direction(ref))
        )

    def vertex(self, p):
        return self.add("VERTEX_POINT('',#%d);" % self.point(p))

    def line_edge(self, va, vb, pa, pb):
        d = [b - a for a, b in zip(pa, pb)]
        n = math.sqrt(sum(c * c for c in d))
        vec = self.add("VECTOR('',#%d,%s);" % (self.direction([c / n for c in d]), f(n)))
        ln = self.add("LINE('',#%d,#%d);" % (self.point(pa), vec))
        return self.add("EDGE_CURVE('',#%d,#%d,#%d,.T.);" % (va, vb, ln))

    def circle_edge(self, centre, r, axis=(0, 0, 1)):
        """A closed circle: one vertex, start == end (a bore's or shaft's mouth)."""
        pl = self.placement(centre, axis)
        c = self.add("CIRCLE('',#%d,%s);" % (pl, f(r)))
        v = self.vertex((centre[0] + r, centre[1], centre[2]))
        return self.add("EDGE_CURVE('',#%d,#%d,#%d,.T.);" % (v, v, c))

    def loop(self, edges, outer=True, sense=True):
        oes = ",".join(
            "#%d" % self.add("ORIENTED_EDGE('',*,*,#%d,%s);" % (e, ".T." if s else ".F."))
            for e, s in edges
        )
        lp = self.add("EDGE_LOOP('',(%s));" % oes)
        kind = "FACE_OUTER_BOUND" if outer else "FACE_BOUND"
        return self.add("%s('',#%d,%s);" % (kind, lp, ".T." if sense else ".F."))

    def face(self, bounds, surface, same_sense):
        return self.add(
            "ADVANCED_FACE('',(%s),#%d,%s);"
            % (",".join("#%d" % b for b in bounds), surface, ".T." if same_sense else ".F.")
        )

    def plane(self, origin, normal):
        ref = (1, 0, 0) if abs(normal[0]) < 0.9 else (0, 1, 0)
        return self.add("PLANE('',#%d);" % self.placement(origin, normal, ref))

    def cylinder(self, origin, r, axis=(0, 0, 1)):
        return self.add("CYLINDRICAL_SURFACE('',#%d,%s);" % (self.placement(origin, axis), f(r)))


def f(v):
    """Part 21 real: always with a decimal point."""
    s = ("%.6f" % v).rstrip("0")
    if s in ("-0.", "-."):
        s = "0."
    return s


# ---- solids ---------------------------------------------------------------------
def box_with_holes(st, size, holes):
    """Axis-aligned box [0,sx]x[0,sy]x[0,sz] with vertical holes.

    holes: list of (x, y, d, z_lo) -- a bore of diameter d from z_lo up to the top face.
    z_lo == 0 is a through hole; z_lo > 0 is blind with a flat bottom.
    Returns the list of face ids.
    """
    sx, sy, sz = size
    P = [(x, y, z) for z in (0, sz) for y in (0, sy) for x in (0, sx)]
    V = [st.vertex(p) for p in P]
    # vertex index: x + 2y + 4z
    def e(a, b):
        return st.line_edge(V[a], V[b], P[a], P[b])

    E = {}
    for a, b in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)]:
        E[(a, b)] = e(a, b)

    def ring(*idx):
        out = []
        for a, b in zip(idx, idx[1:] + idx[:1]):
            if (a, b) in E:
                out.append((E[(a, b)], True))
            else:
                out.append((E[(b, a)], False))
        return out

    faces = []
    top_circles, bottom_circles = [], []
    for (x, y, d, zlo) in holes:
        r = d / 2
        ctop = st.circle_edge((x, y, sz), r)
        cbot = st.circle_edge((x, y, zlo), r)
        top_circles.append(ctop)
        bottom_circles.append((cbot, zlo, x, y, r))
        # Bore wall: material outside, so same_sense .F.; placement at the bottom, axis +Z.
        cyl = st.cylinder((x, y, zlo), r)
        faces.append(st.face([st.loop([(ctop, True)]), st.loop([(cbot, False)], outer=False)], cyl, False))
        if zlo > 0:
            # Blind hole: flat bottom facing up.
            pl = st.plane((x, y, zlo), (0, 0, 1))
            faces.append(st.face([st.loop([(cbot, True)])], pl, True))

    top = st.plane((0, 0, sz), (0, 0, 1))
    faces.append(st.face([st.loop(ring(4, 5, 7, 6))] + [st.loop([(c, False)], outer=False) for c in top_circles], top, True))
    bot = st.plane((0, 0, 0), (0, 0, -1))
    through = [c for (c, zlo, *_rest) in bottom_circles if zlo == 0]
    faces.append(st.face([st.loop(ring(0, 2, 3, 1))] + [st.loop([(c, True)], outer=False) for c in through], bot, True))
    for idx, origin, normal in [
        ((0, 1, 5, 4), (0, 0, 0), (0, -1, 0)),
        ((2, 6, 7, 3), (0, sy, 0), (0, 1, 0)),
        ((0, 4, 6, 2), (0, 0, 0), (-1, 0, 0)),
        ((1, 3, 7, 5), (sx, 0, 0), (1, 0, 0)),
    ]:
        faces.append(st.face([st.loop(ring(*idx))], st.plane(origin, normal), True))
    return faces


def stepped_shaft(st, sections, bore=None):
    """A solid of revolution about +Z from stacked cylinders.

    sections: [(z0, z1, radius), ...] bottom to top, contiguous.
    bore: optional (radius) through-bore along the axis (for a bearing ring).
    """
    faces = []
    circles = {}

    def circ(z, r):
        key = (round(z, 6), round(r, 6))
        if key not in circles:
            circles[key] = st.circle_edge((0, 0, z), r)
        return circles[key]

    for (z0, z1, r) in sections:
        cyl = st.cylinder((0, 0, z0), r)
        faces.append(st.face([st.loop([(circ(z1, r), True)]), st.loop([(circ(z0, r), False)], outer=False)], cyl, True))
    # End caps and steps.
    zb, zt = sections[0][0], sections[-1][1]
    rb, rt = sections[0][2], sections[-1][2]
    bounds = [st.loop([(circ(zb, rb), False)])]
    if bore:
        bounds.append(st.loop([(circ(zb, bore), True)], outer=False))
    faces.append(st.face(bounds, st.plane((0, 0, zb), (0, 0, -1)), True))
    bounds = [st.loop([(circ(zt, rt), True)])]
    if bore:
        bounds.append(st.loop([(circ(zt, bore), False)], outer=False))
    faces.append(st.face(bounds, st.plane((0, 0, zt), (0, 0, 1)), True))
    for (a, b) in zip(sections, sections[1:]):
        z = a[1]
        r_in, r_out = sorted((a[2], b[2]))
        n = (0, 0, 1) if a[2] > b[2] else (0, 0, -1)
        faces.append(
            st.face([st.loop([(circ(z, r_out), True)]), st.loop([(circ(z, r_in), False)], outer=False)], st.plane((0, 0, z), n), True)
        )
    if bore:
        cyl = st.cylinder((0, 0, zb), bore)
        faces.append(st.face([st.loop([(circ(zt, bore), True)]), st.loop([(circ(zb, bore), False)], outer=False)], cyl, False))
    return faces


# ---- assembly -------------------------------------------------------------------
def write_assembly(path, name, parts, occurrences):
    """parts: {key: (label, builder)}; occurrences: [(part key, (x, y, z))]."""
    st = Step()
    app = st.add("APPLICATION_CONTEXT('automotive_design');")
    st.add("APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#%d);" % app)
    pctx = st.add("PRODUCT_CONTEXT('',#%d,'mechanical');" % app)
    pdctx = st.add("PRODUCT_DEFINITION_CONTEXT('part definition',#%d,'design');" % app)
    lu = st.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));")
    au = st.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));")
    su = st.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());")
    unc = st.add("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#%d,'distance_accuracy_value','');" % lu)
    ctx = st.add(
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#%d))"
        "GLOBAL_UNIT_ASSIGNED_CONTEXT((#%d,#%d,#%d))REPRESENTATION_CONTEXT('',''));" % (unc, lu, au, su)
    )

    def product(label):
        p = st.add("PRODUCT('%s','%s','',(#%d));" % (label, label, pctx))
        pdf = st.add("PRODUCT_DEFINITION_FORMATION('','',#%d);" % p)
        pd = st.add("PRODUCT_DEFINITION('design','',#%d,#%d);" % (pdf, pdctx))
        pds = st.add("PRODUCT_DEFINITION_SHAPE('','',#%d);" % pd)
        return pd, pds

    root_pd, root_pds = product(name)
    origin = st.placement((0, 0, 0))
    root_rep = st.add("SHAPE_REPRESENTATION('',(#%d),#%d);" % (origin, ctx))
    st.add("SHAPE_DEFINITION_REPRESENTATION(#%d,#%d);" % (root_pds, root_rep))

    part_defs = {}
    for key, (label, build) in parts.items():
        pd, pds = product(label)
        faces = build(st)
        shell = st.add("CLOSED_SHELL('',(%s));" % ",".join("#%d" % x for x in faces))
        brep = st.add("MANIFOLD_SOLID_BREP('%s',#%d);" % (label, shell))
        ax = st.placement((0, 0, 0))
        rep = st.add("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#%d,#%d),#%d);" % (brep, ax, ctx))
        st.add("SHAPE_DEFINITION_REPRESENTATION(#%d,#%d);" % (pds, rep))
        part_defs[key] = (pd, rep, ax)

    for n, (key, at) in enumerate(occurrences, start=1):
        pd, rep, ax = part_defs[key]
        nauo = st.add(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE('%d','%s','',#%d,#%d,$);" % (n, parts[key][0], root_pd, pd)
        )
        nauo_pds = st.add("PRODUCT_DEFINITION_SHAPE('','',#%d);" % nauo)
        dest = st.placement(at)
        idt = st.add("ITEM_DEFINED_TRANSFORMATION('','',#%d,#%d);" % (ax, dest))
        rel = st.add(
            "(REPRESENTATION_RELATIONSHIP('','',#%d,#%d)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#%d)"
            "SHAPE_REPRESENTATION_RELATIONSHIP());" % (rep, root_rep, idt)
        )
        st.add("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#%d,#%d);" % (rel, nauo_pds))

    with open(path, "w", newline="\n") as fh:
        fh.write("ISO-10303-21;\nHEADER;\n")
        fh.write("FILE_DESCRIPTION(('worldir synthetic test fixture'),'2;1');\n")
        fh.write(
            "FILE_NAME('%s','2026-12-21T00:00:00',('Darg Labs contributors'),(''),"
            "'worldir make-fixtures.py','worldir make-fixtures.py','');\n" % os.path.basename(path)
        )
        fh.write("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n")
        for i, line in enumerate(st.lines, start=1):
            fh.write("#%d=%s\n" % (i, line))
        fh.write("ENDSEC;\nEND-ISO-10303-21;\n")


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join("tests", "fixtures", "step")
    os.makedirs(out, exist_ok=True)

    # 1. Plate with a bolted bracket. Plate 60x40x6 with two M3 tapped holes (Ø2.5, 5 deep,
    #    blind); bracket 50x20x3 on top with two Ø3.4 clearance holes; two M3x8 SHCS.
    write_assembly(
        os.path.join(out, "plate_bracket.step"),
        "Plate with bolted bracket",
        {
            "plate": ("Base plate", lambda st: box_with_holes(st, (60, 40, 6), [(15, 20, 2.5, 1), (45, 20, 2.5, 1)])),
            "bracket": ("Bracket", lambda st: box_with_holes(st, (50, 20, 3), [(10, 10, 3.4, 0), (40, 10, 3.4, 0)])),
            # M3x8 socket head cap screw: Ø3.0 shank 8 long under a Ø5.5 x 3.0 head.
            "screw": ("M3x8 SHCS", lambda st: stepped_shaft(st, [(0, 8, 1.5), (8, 11, 2.75)])),
        },
        [
            ("plate", (0, 0, 0)),
            ("bracket", (5, 10, 6)),
            ("screw", (15, 20, 1)),
            ("screw", (45, 20, 1)),
        ],
    )

    # 2. Pin in a block: Ø5.99 dowel pin, 16 long, in a Ø6.00 through hole in a 30x30x10 block.
    write_assembly(
        os.path.join(out, "pin_block.step"),
        "Pin in block",
        {
            "block": ("Locating block", lambda st: box_with_holes(st, (30, 30, 10), [(15, 15, 6.0, 0)])),
            "pin": ("Dowel pin 6x16", lambda st: stepped_shaft(st, [(0, 16, 2.995)])),
        },
        [("block", (0, 0, 0)), ("pin", (15, 15, -3))],
    )

    # 3. Bearing in a housing: 625 (bore 5, OD 16, width 5) in a Ø15.98 bore, 5 deep, blind.
    write_assembly(
        os.path.join(out, "bearing_housing.step"),
        "Bearing in housing",
        {
            "housing": ("Housing", lambda st: box_with_holes(st, (40, 40, 12), [(20, 20, 15.98, 7)])),
            "bearing": ("625 bearing", lambda st: stepped_shaft(st, [(0, 5, 8.0)], bore=2.5)),
        },
        [("housing", (0, 0, 0)), ("bearing", (20, 20, 7))],
    )


if __name__ == "__main__":
    main()
