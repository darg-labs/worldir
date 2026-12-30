# JSON output

Every `worldir` command can print JSON. `parts`, `features`, `interfaces`, `advise`,
`explain`, `determinism` and `bench` always do. `compile`, `ops`, `cell` and `dfm` print a short text
report unless you pass `--json`. The MCP server returns the same objects.

## Stability

Each object carries a `schema` string such as `worldir.ops.v1`. Within a `v1` schema:

- fields are only ever **added**, never renamed, removed or given a new meaning, so ignore
  fields you do not know;
- entity ids are stable for a given input file and IR version (`compiler.ir`, currently
  `eir-0.1`);
- floats are rounded to 6 decimal places, and lengths are always millimetres.

A breaking change gets a new schema string (`v2`), and the change is listed in the release
notes.

## The common envelope

Every object except `determinism` and `bench` starts with:

```json
{
  "schema": "worldir.<command>.v1",
  "compiler": { "name": "worldir", "version": "0.1.1", "ir": "eir-0.1", "pipeline": 3 },
  "source": { "file": "plate_bracket.step", "bytes": 23006, "blake3": "300a89da…" },
  "identity": {
    "providers": ["catalog"],
    "catalog": { "tables": 2, "entries": 120, "families": ["iso15", "iso4032", "iso4762"],
                 "digest": "43e01340…", "note": null }
  },
  "abstentions": [ { "what": "payload", "reason": "…" } ]
}
```

- `source.file` is the file name only, never the full path.
- `identity.catalog.digest` is a blake3 digest over the loaded table files, so two answers can be
  compared knowing they used the same catalogue. `note` explains a reduced catalogue (for
  example, bearings only, because no fastener tables were found).
- `abstentions` lists what the command was asked about but would not answer, and why.
  An empty list means nothing was withheld. An agent should pass these on rather than fill the
  gap.

Values that a pass could not settle are written as the string `"unknown"` (the evidence did not
decide) or `"not_computed"` (the pass could not run), never as a made-up number.

## Entity ids

Ids are 32 lower-case hex digits. The third and fourth digits are the kind (`01` part, `02`
instance, `03` face, `10` hole or shaft, `21` coaxial, `22` fastener stack, `23` bearing seat).
Any id can be passed to `worldir explain`. See [ir.md](ir.md#identifiers).

## `worldir.compile.v1`: `worldir compile FILE --json`

| field | meaning |
|---|---|
| `document` | `schema` (`Ap203`, `Ap214`, `Ap242`), `units`, `producer`, `entities`, `skipped_records`, `diagnostics` |
| `determinism_aggregate` | blake3-128 over every part's shape hash and face count. Same file, same value. |
| `layers.L0` | `parts`, `unique_shapes`, `instances`, `faces`, `surfaces` (count per surface kind), `analytic_fraction` |
| `layers.L1` | `holes`, `shafts`, `cylindrical_faces` |
| `layers.L2` | `coaxial`, `fits` (clearance / transition / interference counts), `fastener_stacks`, `bearing_seats`, and the diagnostic counters `axis_groups`, `unresolved_axis_groups`, `no_bolt_groups`, `bolt_clamps_nothing`, `unterminated_stacks` |
| `layers.L3` | `screw_operations`, `place_operations`, `precedence_edges`, `assembly_roots`, `max_depth` |
| `layers.L4_identity` | `identified_parts`, `bolts`, `nuts`, `washers`, `bearings` |

## `worldir.parts.v1`: `worldir parts FILE [--offset N] [--limit N]`

`total`, `offset`, and `parts[]`, each with:

`id`, `shape_hash`, `label` (null under `--strip-names`), `bbox_mm` (`[xmin, ymin, zmin, xmax,
ymax, zmax]` in the part frame), `faces`, `holes`, `shafts`, `instances[]` (instance ids),
`measured` (`bore_diameters_mm`, `shaft_diameters_mm`, `overall_length_mm`, `cross_extent_mm`,
`min_extent_mm`, `head_height_mm`) and `identity` (null, or `id`, `role`, `provider`, `score`,
`length_mm`, `thread_mm`).

## `worldir.features.v1`: `worldir features FILE [--part ID] [--limit N]`

`total`, `returned`, and `features[]`, each with:

| field | meaning |
|---|---|
| `id`, `part` | the feature and the part it belongs to |
| `kind` | `hole` (a bore) or `shaft` |
| `axis_part_frame` | `point` and unit `direction`, in the part's own frame |
| `diameter_mm`, `depth_mm` | twice the stored radius; axial extent |
| `through` | `true`, `false` or `"unknown"` |
| `entry` | reserved for counterbore / countersink, currently always `null` |
| `thread` | `null`, or `{"kind": "tap_drill", "nominal_mm": 3.0}` |
| `fastener_calls` | holes only: what this diameter is drilled for, `{"machined": ["M3 tapped"], "printed": ["M2 clearance"]}`. `null` for shafts. |
| `faces`, `confidence` | number of cylindrical faces; how cleanly they resolved (geometric, not a probability) |

## `worldir.interfaces.v1`: `worldir interfaces FILE [--limit N]`

- `coaxial[]` (capped by `--limit`, with `coaxial_total` the full count): `id`, `a`, `b`
  (instances), `axis` (world `point` and `direction`), `d_a_mm`, `d_b_mm`, `fit`
  (`{"class": "clearance" | "transition" | "interference", "amount_mm": …}`).
- `fastener_stacks[]`: `id`, `bolt` (instance), `bolt_id` (catalogue id), `washers[]`,
  `clamped[]`, `end` (`{"kind": "nut", "instance"}`, `{"kind": "tapped", "instance",
  "nominal_mm"}` or `{"kind": "unterminated"}`), `axis`, `grip_mm`, `engagement_mm`.
- `bearing_seats[]`: `id`, `bearing` (instance), `bearing_id`, `housing` (instance),
  `d_outer_mm` (bearing outer diameter), `d_housing_mm` (housing bore), `fit_outer`.
- `stats`: diagnostic counters for the stack builder.

## `worldir.ops.v1`: `worldir ops FILE --json`

```json
"screw_operations": [{
  "op": "drive_screw",
  "stack": "00002200000000000000000000000000",
  "bolt_instance": "179a0200000000000000000000000003",
  "bolt_part": "179a0100000000000000000000000002",
  "bolt_id": "iso4762:M3x8",
  "tool": "hex 2.5 mm",
  "drive": { "direction": [0, 0, -1], "seat_point": [45, 20, 9], "tip_point": [45, 20, 1] },
  "axis": { "point": [45, 20, 1], "direction_unsigned": [0, 0, 1] },
  "depth_mm": 8.0,
  "depth_basis": "catalogue length under the head",
  "grip_mm": 3.0,
  "engagement_mm": 5.0,
  "clamped": ["f4c80200000000000000000000000001"],
  "washers": [],
  "end": { "kind": "tapped", "instance": "e7f30200000000000000000000000000", "nominal_mm": 3.0 },
  "after": ["e7f30200000000000000000000000000", "f4c80200000000000000000000000001"]
}],
"place_operations": [{
  "op": "place", "instance": "…", "part": "…", "label": "Bracket",
  "identity": null, "position": [5, 10, 6], "before": ["00002200000000000000000000000000"]
}]
```

- `drive.direction` points from the head towards the tip, in world coordinates. `drive` is
  `null` when the bolt's head and shank could not be told apart; `axis.direction_unsigned` is
  always present.
- `depth_basis` says where `depth_mm` came from: the catalogue length, or the measured shank.
- `after` lists the instances that must already be placed. `before` is the inverse.
- Nothing else about order is claimed; see the `abstentions`.

## `worldir.cell.v1`: `worldir cell FILE --json`

| field | meaning |
|---|---|
| `envelope_mm`, `reach_mm` | extent of instance origins, and the reach from its centre. A lower bound, since parts extend past their origins. |
| `payload_g`, `heaviest_part` | `null` with an abstention: STEP does not store volume |
| `repeatability_mm`, `tightest_fit`, `tightest_fit_coaxial` | a quarter of the tightest clearance at an identified fastener, the fit that set it, and its coaxial id |
| `median_clearance_mm` | for comparison with the tightest |
| `dof` | 4 if every screw drives along one direction, otherwise 6 |
| `approaches[]` | `direction`, `operations`, `stacks[]` per distinct screw direction |
| `drivers[]` | `tool`, `operations` |
| `screw_ops`, `place_ops`, `insertions`, `unknown_driver_ops` | counts |
| `robot_classes[]` | `class`, `suitable`, `why_not` for SCARA 4-axis, 6-axis industrial and collaborative 6-axis |
| `robots[]` | only with `--robot`, one entry per file in command-line order. Each gives the five ratings below, `suitable`, `why_not` and `urdf` (the selected `base` and `tool` links, or `null`) |
| `only_repeatability_blocks` | true when repeatability is the only thing ruling a class out |
| `notes[]` | plain-language caveats and the assumptions used |

### Compare named robots

Pass a local TOML file for each arm. For example, `tests/fixtures/robots/bench.toml` contains

```toml
name = "Bench arm"
dof = 6
max_reach_mm = 950
max_payload_g = 2000
repeatability_mm = 0.1
```

```sh
worldir cell part.step --robot bench.toml --robot gantry.toml --json
worldir cell part.step --robot bench.toml --robot-urdf arm.urdf --base base --tool tool --json
```

Use positive, finite ratings. A smaller repeatability error is better. The comparisons use
the same tests as the built-in classes. A suitable robot meets the **known** requirements.
Read `abstentions` too. For example, a missing part mass prevents a payload check.

With a URDF, supply exactly one TOML for the name, payload and repeatability. The chain
replaces `dof` and `max_reach_mm`, so those two fields may be omitted. Each revolute,
continuous or prismatic joint between the named links contributes one axis. Fixed joints
add their offsets only. Coupled and multi-axis joints on that path are unsupported.

The reach bound sums the lengths of the joint origin offsets in metres and converts the
result to millimetres. A prismatic joint also contributes the larger absolute end stop
and needs both limits. The bound ignores rotational joint limits and self-collision.
It cannot establish that a pose is reachable. Only the local XML is read, without
loading meshes or expanding Xacro.

## `worldir.dfm.v1`: `worldir dfm FILE --json [--limit N]`

`findings[]`, each with `rule` (`thread_engagement`, `edge_distance`, `hole_spacing`,
`counterbore`), `severity` (`blocking` or `advisory`), `part`, `label`, `holes[]` (hole ids),
`detail` (what was measured) and `basis` (the threshold applied and where it comes from). `total`, `blocking` and `advisory` are counts.
`skipped_identified_parts[]` lists bought parts that DFM does not judge.

## `worldir.advise.v1`: `worldir advise FILE [--limit N]`

Screw-length recommendations from measured grip. `joints_considered` of `of_stacks` (a stack
counts only if its bolt has a catalogue entry with a length and its grip was measured; the rest
are counted under `abstentions`), `total`, `basis`, and `recommendations[]`, each with:

| field | meaning |
|---|---|
| `kind` | `fastener-too-short`, `no-length-fits` or `consolidate-lengths` |
| `severity` | `blocking` or `advisory` |
| `subject` | the bolt id, or a family and size such as `ISO 4762 M3` |
| `action`, `evidence`, `effect` | what to do, the measured numbers behind it, and what it changes |
| `stacks[]` | the fastener stacks it is about |

A joint is acceptable when the screw leaves 1 to 3 thread diameters of engagement beyond the
grip. Consolidation only proposes lengths already used in the assembly.

## `worldir.explain.v1`: `worldir explain FILE ENTITY`

`layer`, `kind`, and `entity`: the full record for that id, the ids it relates to (for a part:
its instances, holes and shafts; for an instance: its part, parent and the stacks it belongs
to; for a feature: its faces), and for derived entities a `why` field stating the rule that
produced it.

## `worldir.determinism.v1`: `worldir determinism FILE`

Compiles twice and compares. `aggregate`, `aggregate_second_run`, `parts`, `parts_differing`,
`pass`.

## `worldir.bench.v1`: `worldir bench FILE [--t2] [--t3] [--show N]`

See [benchmarks.md](benchmarks.md). `source`, `catalog`, `t1` (`worldir.bench.t1.v1`), and
optionally `t2` and `t3`.
