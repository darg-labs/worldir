<p align="center"><img src="docs/assets/banner.svg" alt="worldir, a Darg Labs project: read a CAD assembly the way a robot needs to. An exploded assembly of a base plate, a bracket and two screws on dashed screw axes; a robot arm drives one screw down its axis into the bracket." width="100%"></p>

**worldir reads a CAD assembly the way a robot needs to. It compiles a STEP file into a layered engineering IR (geometry, features, interfaces, assembly) and derives the screw-by-screw assembly operations, the robot cell the assembly needs, and its manufacturability findings, with every answer citing the IR entities it came from.**

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-darg-labs-worldir-09beddee/badge.svg)](https://www.tensorblock.co/mcp/servers/github-darg-labs-worldir-09beddee)

[![CI](https://github.com/darg-labs/worldir/actions/workflows/ci.yml/badge.svg)](https://github.com/darg-labs/worldir/actions/workflows/ci.yml)
[![docs](https://github.com/darg-labs/worldir/actions/workflows/docs.yml/badge.svg)](https://darg-labs.github.io/worldir/)
[![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)](#licence)
[![Latest release](https://img.shields.io/github/v/release/darg-labs/worldir?include_prereleases&sort=semver)](https://github.com/darg-labs/worldir/releases)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/darg-labs/worldir/badge)](https://scorecard.dev/viewer/?uri=github.com/darg-labs/worldir)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange)](Cargo.toml)

[Docs](https://darg-labs.github.io/worldir/) · [Quickstart](#quickstart) · [Results](#results) · [What doesn't work yet](#what-doesnt-work-yet) · [Roadmap](ROADMAP.md) · [Contributing](#contributing) · [Discussions](https://github.com/orgs/darg-labs/discussions)

**Integrations:** read-only [MCP server](docs/mcp.md), tested in CI with the official Python and TypeScript MCP SDKs · [configs](docs/agents.md) for Claude Code (plugin), Claude Desktop, VS Code, Cursor, Codex and Gemini CLI · an Agent Skill. **Contribute:** [robotics integration engineer track](https://github.com/orgs/darg-labs/discussions/15) · [good first issues](https://github.com/darg-labs/worldir/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) · [all tracks](https://github.com/orgs/darg-labs/discussions/9)

worldir is the open core of [WorldIR](https://www.worldir.net), an open-research project from
Darg Labs on physical and industrial AI.

## At a glance

- **What it is:** a deterministic compiler and CLI. A STEP assembly goes in; out come holes and
  shafts, fits, fastener stacks, "drive this screw along this axis to this depth with this tool,
  after placing these parts", and what a robot cell must manage: reach, repeatability, degrees
  of freedom, SCARA or 6-axis.
- **Who it is for:** robot-assembly planning, generating simulation tasks from real CAD, LLM
  agents that need to reason about an assembly without guessing, and building datasets for
  embodied AI.
- **Built for agents:** JSON on every command, a read-only MCP server (`worldir mcp`), an Agent
  Skill, a Claude Code plugin and a Codex snippet. Every answer cites entity ids and lists what
  it would not answer.
- **Measured:** standard-part identity, bill of materials and fastener stacks, scored on two
  complete open-source printers with every name stripped, and published with receipts.
- **Honest about limits:** no collision or grasp checks, no payload without volume, and an
  assembly order only as far as the screws imply it. The list is [below](#what-doesnt-work-yet).

> **On two complete 3D printers compiled with every name stripped, worldir identified 435 of 437
> labelled standard parts on Voron 2.4 to the exact catalogue size (99.5%) and 63 of 65 on Voron
> Trident (96.9%), and recovered fastener stacks at 89.9% and 91.5% F1. The 241 MB Voron 2.4 STEP
> file compiles in 6.6 s on one CPU core.**
> Receipt: [`receipts/2026-12-21-voron-gates/`](receipts/2026-12-21-voron-gates/README.md) ·
> every number: [CLAIMS.md](CLAIMS.md)

## Quickstart

```sh
git clone https://github.com/darg-labs/worldir && cd worldir
cargo install --path crates/cli
worldir ops tests/fixtures/step/plate_bracket.step --catalog tests/fixtures/catalog
```

```text
2 screw operation(s)
  drive 179a0200000000000000000000000003 (iso4762:M3x8)  along [0, 0, -1]  depth 8 mm  grip 3 mm  tool hex 2.5 mm
        stack 00002200000000000000000000000000  ends tapped  after 2 placement(s)
  drive 179a0200000000000000000000000002 (iso4762:M3x8)  along [0, 0, -1]  depth 8 mm  grip 3 mm  tool hex 2.5 mm
        stack 00002200000000000000000000000001  ends tapped  after 2 placement(s)

2 place operation(s)

abstained on
  - assembly sequence: only 'place clamped members before driving the screw' is claimed; a full order is not derivable from parts alone
  - collision, reachability and grasp: not checked: these need swept volumes and a robot model
```

That fixture is a plate with two tapped holes, a bracket with clearance holes, and two M3x8
screws, written by [`scripts/make-fixtures.py`](scripts/make-fixtures.py). For your own
assemblies, fetch the ISO fastener tables once with `scripts/fetch-catalog.sh` (they go to
`~/.cache/worldir/catalog` and are picked up from there), then run any command on your file.
Add `--json` for the machine-readable form.

## What it computes

| Layer | Holds | Command |
|---|---|---|
| **L0** geometry | parts (one per unique shape, with a geometric hash), instances and their placements, faces with the surface parameters the file states | `worldir compile`, `worldir parts` |
| **L1** features | holes and shafts: axis, diameter, depth, through or blind, tap-drill thread hint, which fastener a hole is drilled for | `worldir features` |
| **L2** interfaces | coaxial relations with measured fits (clearance, transition, interference), fastener stacks (bolt, clamped parts, washers, nut or tapped hole, grip, engagement), bearing seats | `worldir interfaces` |
| **L3** assembly | screw operations (direction, depth, tool, what must be placed first) and place operations | `worldir ops` |
| **L4** identity | standard-part identity with residuals: ISO metric fasteners and ISO 15 bearings, or your own table | `worldir parts` |

Derived from those layers:

| View | What you get | Command |
|---|---|---|
| Robot cell | reach, repeatability (from the tightest insertion), degrees of freedom (from distinct screw directions), drivers, which robot classes qualify and why not | `worldir cell` |
| DFM | thread engagement, edge distance, hole spacing on made parts, each with the threshold applied | `worldir dfm` |
| Advice | screws too short for their measured grip, and where fewer screw lengths would build the same machine | `worldir advise` |
| Evidence | any entity by id: its fields, what it relates to, and why it exists | `worldir explain` |

Everything runs locally. The binary never touches the network, and the same file always gives
the same ids and numbers. More: [the IR](docs/ir.md), [JSON schemas](docs/json-output.md),
[design decisions](docs/adr/).

<details>
<summary>All commands and flags</summary>

```text
worldir compile FILE [--json]          counts per layer, determinism hash, abstentions
worldir parts FILE [--offset N --limit N]
worldir features FILE [--part ID --limit N]
worldir interfaces FILE [--limit N]
worldir ops FILE [--json]
worldir cell FILE [--json]
worldir dfm FILE [--json --limit N]
worldir advise FILE [--limit N]
worldir explain FILE ENTITY            full id or a unique prefix of 8+ hex digits
worldir mcp [FILE]                     read-only MCP server on stdio
worldir determinism FILE               compile twice, compare
worldir bench FILE [--t2 --t3]         benchmark gates on a labelled assembly

global flags
  --catalog DIR        fastener tables (default $WORLDIR_CATALOG_DIR, then ~/.cache/worldir/catalog)
  --identities FILE    your own part identities, consulted first
  --identity none      geometry only, no standard-part identity
  --strip-names        drop every name at the parser (benchmark mode)
```

</details>

## For agents

| Surface | Set-up |
|---|---|
| **MCP server** | `claude mcp add worldir -- worldir mcp`, or `{"command": "worldir", "args": ["mcp"]}` in any MCP client. Nine read-only tools: `summary`, `parts`, `features`, `interfaces`, `fastener_operations`, `cell_requirements`, `dfm_findings`, `fastener_advice`, `explain`. [docs/mcp.md](docs/mcp.md) |
| **Agent Skill** | [`skills/worldir/SKILL.md`](skills/worldir/SKILL.md): when to use worldir and how to report its answers |
| **Claude Code plugin** | this repository is one: [`.claude-plugin/`](.claude-plugin/plugin.json) wires the MCP server and the skill. `/plugin marketplace add ./worldir` then `/plugin install worldir@worldir` |
| **Codex** | `[mcp_servers.worldir]` with `command = "worldir"` and `args = ["mcp"]` in `~/.codex/config.toml`, plus the snippet in [AGENTS.md](AGENTS.md) |
| **Claude Desktop, VS Code, Cursor, Gemini CLI** | copy-paste configs in [`examples/mcp-clients/`](examples/mcp-clients), explained in [docs/agents.md](docs/agents.md). CI drives the server with the official Python and TypeScript MCP SDKs ([`tests/mcp-clients/`](tests/mcp-clients)) |

Two rules hold for every answer: entities are cited by id, so a claim can be checked with
`explain`; and whatever the evidence does not support is listed under `abstentions` instead of
being filled in. Walk-through: [docs/agents.md](docs/agents.md).

## Results

Measured on two complete open-source 3D printers, compiled with every part and instance name
stripped at the parser, then scored against the names the designers gave
([protocol](docs/benchmarks.md), [ADR-0007](docs/adr/0007-name-stripped-eval.md)). CPU only,
one core.

| Gate | Voron 2.4 | Voron Trident |
|---|---|---|
| T1 standard parts identified to the exact size | **99.5%** (435 / 437) | **96.9%** (63 / 65) |
| T2 bill-of-materials line F1 | 97.6% | 100.0% |
| T2 quantity error per BOM line (MAE) | 0.1 | 1.0 |
| T3 fastener-stack F1 | 89.9% | 91.5% |
| T3 grip-length error (MAE) | 0.04 mm | 0.03 mm |
| Determinism (two compiles, identical shape hashes) | all 1,314 parts | all 452 parts |
| Compile time, one core | 6.6 s (241 MB) | 4.7 s (185 MB) |

Every miss in T1 is a cap screw matched to the next standard length down
([#2](https://github.com/darg-labs/worldir/issues/2)). T3 compares two outputs of the same
interface pass (matcher identities against the designer's labels), so it measures what
identification errors cost, not whether each stack is physically right
([#8](https://github.com/darg-labs/worldir/issues/8)). Each number has a row in
[CLAIMS.md](CLAIMS.md). To reproduce:

```sh
scripts/fetch-catalog.sh && scripts/fetch-corpus.sh   # pinned, SHA-256 checked, not redistributed
scripts/run-gates.sh receipts/my-run
```

## What doesn't work yet

- **No collision, reachability or grasp checks.** `cell` says what a robot must be capable of,
  not that a given robot can do it. There is no robot model and no swept-volume test.
- **No payload.** STEP does not store volume and worldir has no solid kernel, so payload and mass
  abstain rather than use a bounding box ([#6](https://github.com/darg-labs/worldir/issues/6)).
  Where density is needed it is assumed (steel for catalogue parts, printed plastic for the
  rest), because AP214 carries no material.
- **Reach and envelope are lower bounds.** They span instance origins, and parts extend beyond
  their origins.
- **Repeatability is conservative.** It is a quarter of the tightest clearance at an identified
  fastener, with no credit for chamfers, compliance or vision. One tight hole can rule out every
  robot class; `cell` says when that happens.
- **Assembly order is partial.** Only "place the clamped parts before driving the screw" is
  claimed ([#7](https://github.com/darg-labs/worldir/issues/7)).
- **L1 finds holes and shafts only.** No counterbores or countersinks yet
  ([#1](https://github.com/darg-labs/worldir/issues/1)), no pockets, slots, fillets or wall
  thickness. Thread is a tap-drill hint, not modelled thread geometry.
- **L2 has no planar contacts.** Fastener stacks need an identified bolt; without fastener tables
  or a stated identity there are none.
- **Identity covers ISO metric fasteners and ISO 15 bearings.** Anything else needs an
  `--identities` table ([#13](https://github.com/darg-labs/worldir/issues/13)).
- **AP214 and AP242 are read for geometry and assembly structure only.** Tolerances, PMI and
  materials are ignored ([#14](https://github.com/darg-labs/worldir/issues/14)). Real-world
  testing so far is two AP214 files from one exporter family, plus the synthetic fixtures.
- **STEP only.** An STL front end exists in the workspace but is not wired into the CLI
  ([#9](https://github.com/darg-labs/worldir/issues/9)).
- **The benchmark is narrow.** Two machines from one open-hardware project; no held-out vendor
  yet ([#4](https://github.com/darg-labs/worldir/issues/4)).

## Data and licences

No third-party CAD or catalogue data is in this repository. The fastener tables (FreeCAD
FastenersWB, LGPL-2.1) and the benchmark printers (Voron Design, GPL-3.0) are downloaded by
scripts at pinned commits and checked by SHA-256. The test fixtures are synthetic, generated by
a script in this repository. Details: [NOTICE](NOTICE).

## WorldIR for teams

The open CLI is complete on its own. For teams who want shared workspaces, review and approval
of identities and findings, and governed public knowledge about parts, see
[www.worldir.net](https://www.worldir.net).

## Contributing

Start with the [roadmap](ROADMAP.md) or the
[good first issues](https://github.com/darg-labs/worldir/issues?q=is%3Aopen+is%3Aissue+label%3A%22good+first+issue%22),
and claim one by commenting on it. Work across Darg Labs is on the
[roadmap board](https://github.com/orgs/darg-labs/projects/1), grouped by interest in the
[track threads](https://github.com/orgs/darg-labs/discussions/9); questions go to
[Discussions](https://github.com/orgs/darg-labs/discussions). Set-up, the quality bar and PR
expectations are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option. Copyright (c) 2026 the Darg Labs contributors.

The receipts under [`receipts/`](receipts) (measured numbers, hashes and command
logs) and the synthetic test fixtures are released under the same terms as the code.
Third-party data the scripts download keeps its own licence; see [NOTICE](NOTICE).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

## More from Darg Labs

- [ettle](https://github.com/darg-labs/ettle) ([docs](https://darg-labs.github.io/ettle/)): the project and system-integration hub for robotics programmes (CLI + MCP).
- [graith](https://github.com/darg-labs/graith) ([docs](https://darg-labs.github.io/graith/)): packages for robot skills: a policy, its safety envelope and its evaluation receipts in one bundle.
- [haud](https://github.com/darg-labs/haud) ([docs](https://darg-labs.github.io/haud/)): a safety shield for robot policies: answer-set rules checked before every action.
- [rus](https://github.com/darg-labs/rus) ([docs](https://darg-labs.github.io/rus/)): a Rust robotics runtime where an LLM plans, RL policies act and an answer-set shield checks every step.
- Questions, ideas and show-and-tell: [Darg Labs discussions](https://github.com/orgs/darg-labs/discussions)

---

<sub>A Darg Labs project · Scotland, UK · <a href="https://github.com/darg-labs">github.com/darg-labs</a></sub>
