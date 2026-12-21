# Receipt: Voron gates, 2026-12-21

CPU only, single-threaded compiler, commit `65c77f90b036` (clean tree). The exact commands are in
[`commands.txt`](commands.txt), the machine in [`environment.txt`](environment.txt), wall-clock
times in [`timings.txt`](timings.txt), and file hashes in [`SHA256SUMS`](SHA256SUMS).

Inputs are fetched by `scripts/fetch-corpus.sh` (GPL-3.0 printer assemblies, not redistributed;
SHA-256 pinned in that script and repeated in `environment.txt`). Fastener tables are fetched by
`scripts/fetch-catalog.sh` (FreeCAD FastenersWB `FsData` at a pinned commit; 12 tables, 1,444
entries, digest `cb7e4a27…` in every output).

To reproduce:

```sh
scripts/fetch-catalog.sh && scripts/fetch-corpus.sh
scripts/run-gates.sh receipts/<new-name>
```

## Results

| Gate | Voron 2.4 | Voron Trident | File |
|---|---|---|---|
| Determinism: two compiles, identical shape hashes | pass, 1,314 parts, 0 differ | pass, 452 parts, 0 differ | `*.determinism.json` |
| T1 standard-part identity, names stripped, size-exact | **99.5%** (435 / 437) | **96.9%** (63 / 65) | `*.bench.json` → `t1` |
| T1 class accuracy (bolt / nut / washer / bearing) | 100.0% | 100.0% | `t1` |
| T2 BOM line F1 | 97.6% (20 TP, 1 FP, 0 FN) | 100.0% (16 TP) | `t2` |
| T2 quantity MAE, units per line | 0.1 (19 / 20 lines exact) | 1.0 (14 / 16 lines exact) | `t2` |
| T3 fastener-stack F1 | 89.9% (107 exact; 125 truth, 113 predicted) | 91.5% (166 exact; 177 truth, 186 predicted) | `t3` |
| T3 grip-length MAE | 0.04 mm over 111 pairs | 0.03 mm over 170 pairs | `t3` |
| Analytic faces (surface parameters stored in the file) | 88.4% (88,626 / 100,283) | 92.5% (54,991 / 59,433) | `*.compile.json` → `layers.L0` |
| Compile wall time, `compile --json` | 6.6 s | 4.7 s | `timings.txt` |

The T1 failures are listed in each `bench.json`: on both machines they are cap screws whose
modelled length matches the next standard length down (an M3x8 modelled 10.0 mm overall, an
M3x16 modelled 15.0 mm overall).

T3 compares L2 built from the engineer's labels with L2 built from the matcher on stripped
geometry. Both sides use the same projector, so T3 measures what identification error costs
downstream, not whether every stack is physically real.

## What else is in here

- `*.compile.json`: per-layer counts. On Trident: 186 fastener stacks, 33 bearing seats,
  7,089 coaxial relations (6,313 clearance, 776 transition).
- `*.cell.json`: robot cell requirements. On Trident, screws drive along 4 distinct axes
  (90, 60, 35 and 1 operations), so 6 degrees of freedom or a re-orienting fixture. One 0.086 mm
  insertion sets the repeatability requirement at ±0.02 mm, while the median clearance is 1.2 mm.
  No robot class in the built-in table qualifies on position alone, and the output says which
  single hole to chamfer or open to change that. Payload abstains: STEP does not store volume.
