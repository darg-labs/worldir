# ADR-0003: read the STEP entity graph, not a geometry kernel, on the hot path

**Status:** accepted, measured

## Context

The usual way to process CAD is to load it into a geometry kernel (OpenCASCADE, Parasolid) and
query the resulting model. The question is whether worldir needs one to find holes, fits and
fastener stacks.

## Measurement

`Voron_2.4r2_Assembly.step`: a complete machine, 241,522,213 bytes, AP214. Surface types across
the 100,283 faces the compiler builds (receipt:
[`receipts/2026-12-21-voron-gates/voron24.compile.json`](../../receipts/2026-12-21-voron-gates/voron24.compile.json),
`layers.L0.surfaces`):

| Surface | Count | Share |
|---|---:|---:|
| `PLANE` | 48,125 | 48.0% |
| `CYLINDRICAL_SURFACE` | 28,043 | 28.0% |
| `CONICAL_SURFACE` | 9,543 | 9.5% |
| `TOROIDAL_SURFACE` | 2,232 | 2.2% |
| `SPHERICAL_SURFACE` | 683 | 0.7% |
| **analytic** | **88,626** | **88.4%** |
| `B_SPLINE_SURFACE_WITH_KNOTS` | 11,657 | 11.6% |

**88.4% of faces carry their radius, axis and placement as literal numbers in the file.**

## Decision

The compiler parses the STEP entity graph directly and reads surface parameters from it. A
geometry kernel, if one is added, sits behind a trait and is called only for what the entity
graph cannot answer: booleans, offsets, healing, wall thickness, B-spline evaluation.

## Consequences

Good:

- Hole detection, fit analysis, fastener stacks and bearing seats are queries over parsed data.
  The 28,043 cylindrical faces are the hole, shaft and bearing signal, and they arrive with their
  radius already stated.
- Pure Rust, no C++ build dependency, trivial to cross-compile.
- **Byte-reproducible.** Kernel healing and tolerance behaviour change between releases; reading
  declared parameters does not. Determinism is a contract here, and a kernel in the path would
  quietly break it.

Bad:

- 11.6% of faces (B-splines) still need evaluation for exact bounds.
- Dirty geometry that a kernel would quietly heal has to be detected and reported instead.
- Volume, mass and wall thickness need a solid model, so they are reported as not computed
  rather than estimated.

## Alternatives rejected

- **A kernel for everything.** Re-derives what the file already states, adds a C++ dependency,
  and is not deterministic across versions.
- **Mesh everything first.** Throws away exact geometry: a hole becomes a ring of triangles whose
  diameter must be estimated, when the file states it exactly. That is fatal for matching a
  hole to a fastener size, where adjacent standard sizes are 0.1 mm apart.
