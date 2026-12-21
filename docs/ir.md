# The IR: what each layer holds

WorldIR compiles a STEP assembly into a layered intermediate representation, **EIR**
(`eir-0.1`, defined in `crates/eir`). Each layer is computed only from the layers below it, and
every entity has an id, so any answer can cite the evidence it came from.

| Layer | Name | Holds | Produced by |
|---|---|---|---|
| L0 | geometry | document, parts (one per unique shape), instances with transforms, faces with surface parameters | `crates/step`, `passes::geom`, `passes::topo` |
| L1 | features | holes (bores) and shafts: axis, diameter, depth, through or blind, counterbore or countersink, tap-drill thread hint | `passes::holes` |
| L2 | interfaces | coaxial relations with measured fits, fastener stacks, bearing seats | `passes::interfaces` |
| L3 | assembly | screw and place operations, with "place before drive" precedence | `crates/cli/src/ops.rs` |
| L4 | identity | standard-part identity (bolt, nut, washer, bearing) with residuals | `crates/catalog`, `crates/cli/src/identity.rs` |

L0 to L3 are deterministic: the same file gives byte-identical ids, hashes and numbers. L4 is a
catalogue lookup, also deterministic for a given catalogue. The catalogue's digest is printed in
every output, so you can tell which tables an answer used.

Robot cell requirements (`crates/robot`) and DFM findings (`crates/dfm`) are views over L1 to
L4. They are not layers of their own.

## Principles

1. **Read what the file states.** A STEP face stores its surface type and parameters. A
   `CYLINDRICAL_SURFACE` carries its radius and axis as literal numbers, so finding a hole is a
   query over parsed data, not a geometry-kernel operation. See
   [ADR-0003](adr/0003-entity-graph-over-kernel.md).
2. **Identity comes from geometry.** A part's id is derived from its shape hash, never from its
   name, file name or position in the file.
3. **Absence is typed.** `not_computed` means the pass did not run or could not run. `unknown`
   means it ran and the evidence did not decide. Neither is ever replaced with a guess.
4. **Millimetres throughout.** Source units are recorded on the document and converted once,
   at L0.
5. **Names are optional input.** With `--strip-names`, part and instance names are dropped at
   the parser boundary, before any pass runs. This is how the benchmarks keep the compiler from
   reading the answer. See [ADR-0007](adr/0007-name-stripped-eval.md).

## Identifiers

```text
EntityId   u128 = [ shard:16 | kind:8 | ordinal:104 ]   printed as 32 hex digits
ShapeHash  blake3-128 over the part's rotation- and translation-invariant descriptors
Ref        (layer, kind, id)
```

The kind byte is the third and fourth hex digits of a printed id, so the kind can be read
straight from the id:

| kind byte | kind | layer |
|---|---|---|
| `00` | document | L0 |
| `01` | part | L0 |
| `02` | instance | L0 |
| `03` | face | L0 |
| `10` | hole or shaft | L1 |
| `21` | coaxial relation | L2 |
| `22` | fastener stack | L2 |
| `23` | bearing seat | L2 |

`worldir explain <file> <id>` accepts a full id or any unique prefix of 8 or more hex digits.

### The shape hash

The same part exported twice differs in entity order, numbering, float formatting, origin and
orientation, so hashing file bytes is useless. The hash is instead taken over quantities that
are already invariant under rotation and translation: intrinsic surface parameters, the
distance from each face placement to the part's reference centre, the angle between each face
axis and the centre-to-face vector, the sorted bounding-box extents, the face-kind histogram and
the face count. The multiset of descriptors is sorted before hashing. A handedness bit keeps
mirror-image parts apart.

This is a descriptor hash, not a full canonical form, so two different parts could in principle
collide. That is the safer direction to err in: a split would scatter one real part across many
identities, while a collision merges parts that are identical by every measure the compiler
has.

## L0: geometry

- **Document**: source blake3, schema (`Ap203`, `Ap214`, `Ap242`), length unit, producer, and
  whether the parse was partial.
- **Part**: one row per unique shape. Shape hash, bounding box, face, edge and vertex counts,
  face-kind histogram (plane, cylinder, cone, sphere, torus, B-spline, revolution, extrusion),
  and every label observed for it. Volume is `not_computed`: STEP does not store it and
  computing it needs a solid kernel.
- **Instance**: an occurrence of a part: parent instance, 3×4 placement in millimetres, name
  (dropped under `--strip-names`), and depth in the assembly tree.
- **Face**: surface kind and parameters, read directly from the file for analytic surfaces,
  axis, orientation and loop count.

The assembly tree is read from `NEXT_ASSEMBLY_USAGE_OCCURRENCE` and
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` → `ITEM_DEFINED_TRANSFORMATION`. Placements compose down
the tree.

## L1: features

A **hole** is a cluster of cylindrical faces on one part that share an axis, with material
outside the cylinder (a bore). A **shaft** is the same with material inside (a pin, a screw
shank). For each hole:

- `diameter_mm`: twice the stored radius.
- `depth_mm`: the axial extent of the faces' vertices.
- `through`: `true`, `false` or `unknown`, from whether the hole reaches both faces of the
  part's extent along its axis.
- `entry`: reserved for a counterbore or countersink. Not detected yet, so it is always
  `null` today.
- `thread`: `tap_drill` with a nominal size when the diameter matches a standard tap drill
  (Ø2.5 → M3), otherwise none. This is a hint, not a measurement of a thread. The schema also
  has `helical` for modelled thread geometry, which is not detected yet.
- `confidence`: how cleanly the cluster resolved. It is geometric, not a probability.

L1 recovers holes and shafts only. Pockets, slots, bosses, ribs and fillets are not recovered
yet, and wall thickness needs a solid kernel.

## L2: interfaces

L2 works between **instances**, in assembly coordinates.

- **Coaxial**: two instances whose cylinders share a world axis. Each relation records both
  diameters and a fit: `clearance`, `transition` (within 0.03 mm) or `interference`, with the
  amount in millimetres.
- **Fastener stack**: an identified bolt, the members it clamps, any washers, and how it ends:
  `nut`, `tapped` (with the nominal size) or `unterminated`. A member is clamped if its hole on
  the bolt axis is a clearance or through hole within the bolt's reach (catalogue length ± 2 mm).
  A tapped or heat-set hole ends the stack. A blind untapped hole is left out rather than guessed
  at. Grip length and thread engagement are measured along the axis.
- **Bearing seat**: an identified bearing and the instance that houses it, with the housing
  bore and the fit on the outer ring. One seat is recorded per bearing and housing pair.

Stacks are built only around parts that L4 has identified as bolts. Without a catalogue, or
with `--identity none`, L2 still reports coaxial relations but no stacks.

Planar and cylindrical contacts are not recovered yet.

## L3: assembly operations

For each fastener stack, `worldir ops` emits a **screw operation**:

- the drive direction, from head to tip, in world coordinates
- the seat point (under the head) and the tip point
- depth (the catalogue length, or else the measured shank span, with the basis stated)
- grip, engagement, the driver (for example `hex 2.5 mm`), and what the stack ends in
- `after`: the instances that must be in place first (clamped members, washers, nut or tapped
  part)

Every other instance gets a **place operation**, with `before` listing the screw operations
that depend on it. Only "place the clamped members before driving the screw" is claimed. A full
assembly order cannot be derived from parts alone, and the output says so.

## L4: identity

Identity is pluggable (`crates/cli/src/identity.rs`). The providers, tried in order:

1. **Identity table** (`--identities FILE`): your own JSON mapping from a label or shape hash
   to a part id and role. Use it for parts no public table covers.
2. **Catalogue matcher** (default): exact arithmetic of measured diameters, lengths and head
   heights against ISO fastener tables (FreeCAD FastenersWB `FsData`, fetched by
   `scripts/fetch-catalog.sh`) and built-in ISO 15 bearing dimensions. A match carries its
   residuals. A score above 0.35 is reported as no identity.
3. **None** (`--identity none`): geometry only.

Each identity records which provider made it.

## Versioning

`eir-0.1` is the hash domain and id layout. Changing what is hashed, or how ids are laid out,
changes every id, so it needs a new version. Adding a field to a JSON output does not: readers
should ignore fields they do not know. See [json-output.md](json-output.md).
