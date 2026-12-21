---
name: worldir
description: Read a STEP (.step/.stp) CAD assembly the way a robot needs to. Use when asked what an assembly contains, which fasteners and fits it has, how a robot would put it together (which screw, along which axis, to what depth, with which driver, after which parts), what robot cell it needs (reach, repeatability, SCARA or 6-axis), or what design-for-manufacture problems its machined or printed parts have. Answers cite IR entity ids and say what they will not answer.
---

# worldir

`worldir` compiles a STEP assembly into a layered engineering IR (L0 geometry, L1 holes and
shafts, L2 fits and fastener stacks, L3 assembly operations) and answers questions from it.
Everything runs locally and offline. It never edits the CAD file.

## When to use

- The user has a `.step` / `.stp` assembly and asks about its parts, holes, fasteners, fits or
  bearings.
- The user wants robot assembly steps: which screw to drive, in which direction, how deep, with
  which tool, and what has to be placed first.
- The user asks what robot or cell could build it: reach, repeatability, degrees of freedom,
  SCARA versus 6-axis, drivers.
- The user wants DFM checks on made parts: thread engagement, edge distance, hole spacing.
- The user asks whether screws are the right length, or how to stock fewer screw lengths.

Do not use it for meshes (STL, OBJ), 2D drawings, or to edit or repair CAD. The CLI reads STEP only.

## How to call it

If the `worldir` MCP tools are available (`summary`, `parts`, `features`, `interfaces`,
`fastener_operations`, `cell_requirements`, `dfm_findings`, `fastener_advice`, `explain`),
prefer them. Otherwise
use the CLI and always pass `--json`:

```sh
worldir compile  ASSEMBLY.step --json          # start here: counts per layer, abstentions
worldir ops      ASSEMBLY.step --json          # screw and place operations
worldir cell     ASSEMBLY.step --json          # robot cell requirements
worldir interfaces ASSEMBLY.step               # fits, fastener stacks, bearing seats
worldir features ASSEMBLY.step --part ID       # holes and shafts of one part
worldir parts    ASSEMBLY.step --limit 50      # unique parts with identity
worldir dfm      ASSEMBLY.step --json          # manufacturability findings
worldir advise   ASSEMBLY.step                 # screws too short for their grip; fewer lengths
worldir explain  ASSEMBLY.step ID              # one entity, its relations, and why it exists
```

Standard-part identity needs the fastener tables. If `compile` reports `"tables": 0` in
`identity.catalog`, tell the user to run `scripts/fetch-catalog.sh` from the worldir repository
(or pass `--catalog DIR`). Without them there are no fastener stacks and no screw operations,
only geometry, holes and coaxial fits.

If the user knows what some parts are, put them in a JSON file and pass `--identities FILE`:

```json
{"parts": [{"label": "Dowel pin 6x16", "id": "iso8734:6x16", "role": "member", "length_mm": 16}]}
```

## How to answer

1. **Cite ids.** Quote the entity id (32 hex digits; an 8-digit prefix is fine in prose) next to
   each claim, so the user can run `worldir explain` on it.
2. **Pass on abstentions.** Every output has an `abstentions` list. Report those as things the
   tool could not determine, with its reason. Never fill them in. In particular:
   payload (STEP stores no volume), full assembly order, collision, reachability and grasp,
   and wall thickness are not computed.
3. **Keep `"unknown"` and `"not_computed"` as they are.** They are not zero.
4. **Units are millimetres.** Directions are unit vectors in the assembly frame; `drive.direction`
   points from the screw head towards its tip.
5. **Repeatability is conservative.** It is a quarter of the tightest clearance at an identified
   fastener. If `cell` notes that one outlier sets it, say so; chamfering or opening that one
   hole may change which robots qualify.

Schemas: `docs/json-output.md` in the worldir repository.
