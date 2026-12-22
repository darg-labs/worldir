# Claims

Every number this repository states about what `worldir` does is listed here, with the receipt
that backs it. If a number is not in this table, we do not claim it. Benchmark rows were measured
with every part and instance name stripped at the parser (`--strip-names`), so they are a lower
bound on a file that keeps its names. See [docs/benchmarks.md](docs/benchmarks.md) for the
protocol.

Receipt `R1` is [`receipts/2026-12-21-voron-gates/`](receipts/2026-12-21-voron-gates/README.md).
To reproduce it: `scripts/fetch-catalog.sh && scripts/fetch-corpus.sh && scripts/run-gates.sh receipts/<name>`.

## Benchmark gates on real assemblies

| Claim | Evidence | Command | Commit | Hardware |
|---|---|---|---|---|
| Voron 2.4: 435 of 437 labelled standard parts identified to the exact catalogue size from stripped geometry (**99.5%**); class (bolt, nut, washer, bearing) correct for all 437 | R1, `voron24.bench.json` → `t1` | `worldir bench <voron24> --t2 --t3` | `65c77f9` | Intel i9-12950HX, one core, no GPU |
| Voron Trident: 63 of 65 to the exact size (**96.9%**); class correct for all 65 | R1, `trident.bench.json` → `t1` | same | `65c77f9` | same |
| Every T1 miss (2 parts per machine) is a cap screw matched to the next standard length down | R1, `t1.failures` in both `bench.json` | same | `65c77f9` | same |
| BOM lines from stripped geometry: line F1 **97.6%** on Voron 2.4 (20 of 20 lines found, 1 extra), quantity MAE 0.1 per line | R1, `voron24.bench.json` → `t2` | same | `65c77f9` | same |
| BOM lines on Voron Trident: line F1 **100.0%** (16 of 16), quantity MAE 1.0 per line, 14 of 16 quantities exact | R1, `trident.bench.json` → `t2` | same | `65c77f9` | same |
| Fastener stacks from matcher identities versus stacks from the designer's labels: F1 **89.9%** on Voron 2.4 (107 exact; 125 truth, 113 predicted), grip MAE 0.04 mm | R1, `voron24.bench.json` → `t3` | same | `65c77f9` | same |
| Same on Voron Trident: F1 **91.5%** (166 exact; 177 truth, 186 predicted), grip MAE 0.03 mm over 170 pairs | R1, `trident.bench.json` → `t3` | same | `65c77f9` | same |
| Deterministic: two compiles give identical shape hashes for all 1,314 Voron 2.4 and 452 Trident parts | R1, `*.determinism.json` | `worldir determinism <file>` | `65c77f9` | same |
| 88.4% of Voron 2.4 faces (88,626 of 100,283) are analytic surfaces whose parameters the file states; 92.5% on Trident (54,991 of 59,433) | R1, `*.compile.json` → `layers.L0` | `worldir compile <file> --json` | `65c77f9` | same |
| The 241,522,213-byte Voron 2.4 STEP file compiles in 6.6 s, Trident (185,183,500 bytes) in 4.7 s, wall clock, one core | R1, `timings.txt` | same | `65c77f9` | same, shared laptop |
| On Trident the compiler recovers 186 fastener stacks, 33 bearing seats and 7,089 coaxial relations (6,313 clearance, 776 transition) | R1, `trident.compile.json` → `layers.L2` | same | `65c77f9` | same |
| Trident's screws drive along 4 distinct directions (90, 60, 35 and 1 operations), so the cell needs 6 degrees of freedom or a re-orienting fixture; one 0.086 mm insertion sets repeatability at ±0.02 mm against a 1.2 mm median clearance | R1, `trident.cell.json` | `worldir cell <file> --json` | `65c77f9` | same |

T3 compares two outputs of the same L2 projector, so it measures what identification errors cost
downstream, not whether every stack is physically right. Checking that is
[#8](https://github.com/darg-labs/worldir/issues/8).

## Behaviour on the synthetic fixtures (checked on every CI run)

| Claim | Evidence | Command | Commit | Hardware |
|---|---|---|---|---|
| The plate-and-bracket fixture gives 2 screw operations, each driving an `iso4762:M3x8` along [0, 0, −1] to 8 mm with a 2.5 mm hex, after placing the plate and bracket | `ops_drive_each_screw_down_its_axis_to_its_depth` in [`crates/cli/tests/e2e.rs`](crates/cli/tests/e2e.rs) | `worldir ops tests/fixtures/step/plate_bracket.step --catalog tests/fixtures/catalog` | every commit on `main` | GitHub Actions `ubuntu-24.04` |
| With every screw on one direction, `cell` asks for 4 degrees of freedom and finds a SCARA suitable; repeatability 0.1 mm from the 3.40 mm hole around the 3.00 mm screw | `cell_needs_four_axes_when_every_screw_shares_one_direction`, same file | `worldir cell …` | same | same |
| Without catalogue tables or with `--identity none`, no fastener stack is reported | `without_identity_no_stack_is_invented`, `without_tables_fastener_identity_abstains_and_says_so` | `worldir --identity none interfaces …` | same | same |
| `worldir mcp` answers `initialize`, lists 9 read-only tools, and returns cited ids over stdio | `mcp_server_answers_over_stdio_with_cited_ids`, and the "MCP smoke test" step in [CI](.github/workflows/ci.yml) | `worldir mcp` | same | same |
