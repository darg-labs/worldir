# Rust API

worldir is a Cargo workspace. Its crates are not published to crates.io
(`publish = false`), so there is no docs.rs page; build the API documentation
locally from a clone:

```sh
git clone https://github.com/darg-labs/worldir && cd worldir
cargo doc --workspace --no-deps --open
```

Most users want the `worldir` binary and its JSON instead: see
[the IR](../../docs/ir.md), [JSON output](../../docs/json-output.md) and the [MCP server](../../docs/mcp.md).
Before 1.0, a minor version may change the IR, the JSON output schemas or the CLI.

| crate | folder | what it holds |
|---|---|---|
| `worldir` | [`crates/cli`](https://github.com/darg-labs/worldir/tree/main/crates/cli) | the CLI and the MCP server: compile a STEP assembly into a typed engineering IR, robot assembly operations and cell requirements |
| `worldir-eir` | [`crates/eir`](https://github.com/darg-labs/worldir/tree/main/crates/eir) | the Engineering Intermediate Representation: typed entities, refs, canonical hashing |
| `worldir-step` | [`crates/step`](https://github.com/darg-labs/worldir/tree/main/crates/step) | a streaming ISO 10303-21 (STEP Part 21) parser and schema-agnostic entity table |
| `worldir-passes` | [`crates/passes`](https://github.com/darg-labs/worldir/tree/main/crates/passes) | the deterministic compiler passes (L0 to L2) |
| `worldir-catalog` | [`crates/catalog`](https://github.com/darg-labs/worldir/tree/main/crates/catalog) | standard-part catalogues and the deterministic dimensional matcher |
| `worldir-fingerprint` | [`crates/fingerprint`](https://github.com/darg-labs/worldir/tree/main/crates/fingerprint) | deterministic rotation- and translation-invariant geometry descriptors |
| `worldir-robot` | [`crates/robot`](https://github.com/darg-labs/worldir/tree/main/crates/robot) | what it would take, mechanically, to assemble a compiled assembly |
| `worldir-dfm` | [`crates/dfm`](https://github.com/darg-labs/worldir/tree/main/crates/dfm) | design-for-manufacture rules over the compiled IR |
| `worldir-advise` | [`crates/advise`](https://github.com/darg-labs/worldir/tree/main/crates/advise) | recommendations derived from measured geometry, with their evidence |
| `worldir-mesh` | [`crates/mesh`](https://github.com/darg-labs/worldir/tree/main/crates/mesh) | STL ingest and analytic feature recovery (not yet wired into the CLI) |
