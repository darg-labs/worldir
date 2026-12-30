# Changelog

All notable changes to worldir are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Before 1.0, a minor
version may change the IR, the JSON output schemas or the CLI.

## [Unreleased]

### Added

- `worldir cell` can compare named robots against assembly requirements using
  TOML ratings and an optional URDF chain.

## [0.1.1] - 2026-12-24

### Added

- README: a "More from Darg Labs" section linking related Darg Labs projects
  and their docs.
- `CITATION.cff` for citing worldir (GitHub's "Cite this repository").
- Documentation site at https://darg-labs.github.io/worldir/ (README, agents,
  MCP server, Agent Skill, the IR, JSON output, claims, benchmark protocol and
  ADRs), built with `mkdocs build --strict` by `.github/workflows/docs.yml`.
- **MCP clients.** Copy-paste configs for Claude Desktop, VS Code, Cursor,
  Gemini CLI and Codex ([`examples/mcp-clients/`](examples/mcp-clients),
  [docs/agents.md](docs/agents.md)), and a CI job that drives `worldir mcp`
  with the official MCP client libraries: the Python SDK (`mcp` 1.30.0 and
  2.4.1) and the TypeScript SDK (`@modelcontextprotocol/sdk` 1.32.3, locked),
  each completing the handshake, listing the nine tools, calling
  `fastener_operations` and `explain`, and getting an `isError` result for a
  missing file ([`tests/mcp-clients/`](tests/mcp-clients)).

### Changed

- Licensing: the README and CONTRIBUTING use the standard MIT OR Apache-2.0
  wording with the contribution clause and say that receipts and test
  fixtures follow the code licence; CI checks dependency licences with
  `cargo deny check licenses` (`deny.toml`).
- CI uses `actions/checkout` 7.0.1
  ([#17](https://github.com/darg-labs/worldir/pull/17)).

### Fixed

- The catalogue module's documentation names the FreeCAD FastenersWB `FsData`
  licence as LGPL-2.1, as `NOTICE` does, not GPL-2.0. The binary still ships
  none of those tables.

## [0.1.0] - 2026-12-22

The initial public release. worldir is a deterministic compiler and CLI that
reads a STEP assembly the way a robot needs to: it compiles the file into a
layered engineering IR and derives screw-by-screw assembly operations, the
robot cell the assembly needs and manufacturability findings, with every
answer citing the IR entities it came from.

### Added

- **Compiler and IR.** A STEP (AP214/AP242 geometry and assembly structure)
  reader and a layered IR: L0 geometry (parts with geometric hashes,
  instances, placements, analytic faces), L1 features (holes and shafts with
  axis, diameter, depth and tap-drill thread hints), L2 interfaces (coaxial
  relations with measured fits, fastener stacks, bearing seats), L3 assembly
  (screw and place operations) and L4 identity (ISO metric fasteners and
  ISO 15 bearings, or your own table). See [docs/ir.md](docs/ir.md).
- **Derived views.** `worldir cell` (reach, repeatability, degrees of freedom,
  drivers and which robot classes qualify), `worldir dfm` (thread engagement,
  edge distance, hole spacing), `worldir advise` (screws too short for their
  grip, and where fewer screw lengths would do) and `worldir explain` (any
  entity by id, with its evidence).
- **CLI.** `compile`, `parts`, `features`, `interfaces`, `ops`, `cell`, `dfm`,
  `advise`, `explain`, `mcp`, `determinism` and `bench`, with `--json` on
  every command, `--catalog`, `--identities`, `--identity none` and
  `--strip-names`. Quiet exit on a closed pipe. Fully offline and
  deterministic.
- **For agents.** A read-only MCP server (`worldir mcp`) with nine tools,
  including `fastener_operations`, `cell_requirements` and
  `fastener_advice`; an Agent Skill; a Claude Code plugin; and a Codex
  snippet. Answers cite entity ids and list what was abstained on.
- **Benchmark gates and receipt.** `worldir bench` scores standard-part
  identity (T1), bill of materials (T2) and fastener stacks (T3) on a
  labelled assembly with every name stripped at the parser. Receipt
  [`receipts/2026-12-21-voron-gates/`](receipts/2026-12-21-voron-gates/README.md)
  on two complete open-source printers, CPU only, one core: T1 **99.5%**
  (Voron 2.4, 435 of 437) and **96.9%** (Voron Trident, 63 of 65); T2 BOM
  line F1 97.6% and 100.0%; T3 fastener-stack F1 89.9% and 91.5%; identical
  shape hashes across two compiles for every part; the 241 MB Voron 2.4 file
  compiles in 6.6 s. Every number has a row in [CLAIMS.md](CLAIMS.md).
- **Data hygiene.** No third-party CAD or catalogue data in the repository:
  fastener tables and benchmark files are fetched by scripts at pinned
  commits and checked by SHA-256; test fixtures are synthetic and generated
  by [`scripts/make-fixtures.py`](scripts/make-fixtures.py).
- CI: `cargo fmt`, `clippy -D warnings`, unit and offline end-to-end tests,
  byte-for-byte fixture regeneration, an MCP smoke test against the built
  binary, manifest checks and an MSRV (Rust 1.89) build.
- README, CLAIMS, [roadmap](ROADMAP.md) in which every line is an issue,
  design records in [docs/adr](docs/adr), a contributing guide with a Where
  to start section, security policy and code of conduct.

### Security

- OpenSSF Scorecard workflow, Dependabot for GitHub Actions and Cargo, and
  GitHub Actions pinned to full commit SHAs.
- Vulnerabilities are reported privately through GitHub's private
  vulnerability reporting ([SECURITY.md](SECURITY.md)).

### Known limitations

- No collision, reachability or grasp checks; no robot model.
- No payload or mass from geometry: STEP stores no volume and worldir has no
  solid kernel ([#6](https://github.com/darg-labs/worldir/issues/6)).
- Assembly order is partial: only "place the clamped parts before driving the
  screw" ([#7](https://github.com/darg-labs/worldir/issues/7)).
- L1 finds holes and shafts only; no counterbores or countersinks
  ([#1](https://github.com/darg-labs/worldir/issues/1)).
- Tolerances, PMI and materials in STEP are ignored
  ([#14](https://github.com/darg-labs/worldir/issues/14)); STEP only, the STL
  front end is not wired into the CLI
  ([#9](https://github.com/darg-labs/worldir/issues/9)).
- The benchmark is two machines from one open-hardware project
  ([#4](https://github.com/darg-labs/worldir/issues/4)); every T1 miss is a
  cap screw matched one standard length short
  ([#2](https://github.com/darg-labs/worldir/issues/2)).
- No prebuilt binaries; build from source with Rust 1.89 or later.

[Unreleased]: https://github.com/darg-labs/worldir/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/darg-labs/worldir/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/darg-labs/worldir/releases/tag/v0.1.0
