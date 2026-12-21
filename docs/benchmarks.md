# Benchmarks and gates

`worldir bench` scores the compiler on real, labelled assemblies with the names taken away.
`scripts/run-gates.sh` runs every gate and writes a receipt directory under `receipts/`.
Current results are in [CLAIMS.md](../CLAIMS.md), each linked to its receipt.

## The corpus

Two open-source 3D printers, both complete machines modelled in CAD by their designers, with
every bought part named:

| Assembly | Source | Licence | Size |
|---|---|---|---|
| Voron 2.4 r2 | [VoronDesign/Voron-2](https://github.com/VoronDesign/Voron-2) | GPL-3.0 | 241,522,213 bytes, AP214 |
| Voron Trident | [VoronDesign/Voron-Trident](https://github.com/VoronDesign/Voron-Trident) | GPL-3.0 | 185,183,500 bytes, AP214 |

Neither file is in this repository. `scripts/fetch-corpus.sh` downloads them from a pinned
commit, checks the archive and the extracted STEP file against SHA-256 hashes, and puts them in
`corpus/data/` (gitignored). The fastener tables come from FreeCAD FastenersWB (LGPL-2.1), also
fetched at a pinned commit by `scripts/fetch-catalog.sh`. See [NOTICE](../NOTICE).

## The protocol: names in, names stripped, names scored

The designer named every bought part: `M3x8 SHCS`, `M5 hex nut`, `625 2RS`. That labelling is
free ground truth. The protocol ([ADR-0007](adr/0007-name-stripped-eval.md)):

1. **Harvest** each part's label and parse it into a catalogue id (`iso4762:M3x8`).
2. **Audit**: a label that cannot be parsed into a catalogue id is excluded and counted
   (`excluded_unresolvable_labels`), not guessed.
3. **Strip** every name at the parser (`--strip-names`), before any pass runs.
4. **Compile** the stripped file.
5. **Recover** identity from geometry alone.
6. **Score** against the harvested labels.

Scores are therefore a lower bound on what the tool does on a file with names, where labels
can be used too.

## The gates

| Gate | What it measures | Command |
|---|---|---|
| Determinism | Two compiles of one file give identical shape hashes for every part | `worldir determinism FILE` |
| T1 identity | Labelled standard parts identified to the exact catalogue size from stripped geometry; also class accuracy (bolt, nut, washer, bearing) and abstention rate | `worldir bench FILE` |
| T2 BOM | Bill-of-materials lines (catalogue id and quantity) recovered from stripped geometry: line precision, recall and F1; quantity MAE per line | `worldir bench FILE --t2` |
| T3 stacks | Fastener stacks built from matcher identities versus stacks built from the designer's labels: F1 on exact stacks (same bolt, same clamped members, same end), and grip-length MAE | `worldir bench FILE --t3` |

T3 has a stated limit: both sides use the same L2 projector, so it measures what identification
errors cost downstream, not whether each stack is physically right. Checking that needs
hand-labelled joints, which is an open issue.

## Running them

```sh
scripts/fetch-catalog.sh                          # fastener tables, under 100 KB
scripts/fetch-corpus.sh                           # two printers, ~430 MB unpacked
scripts/run-gates.sh receipts/$(date +%F)-my-run  # about 90 s on one CPU core
```

A receipt directory holds:

- `environment.txt`: commit (and whether the tree was clean), rustc, CPU, date, and input
  hashes
- `commands.txt`: every command, exactly as run
- `timings.txt`: wall-clock time per command
- one JSON file per command, and `SHA256SUMS`

## Rules for numbers

- A number goes into the README only if it has a row in [CLAIMS.md](../CLAIMS.md) pointing at
  a committed receipt.
- Receipts are produced from a clean commit. If you change the compiler, rerun the gates and
  commit a new receipt rather than editing an old one.
- Nothing is tuned on a test assembly. A new assembly added as a test should be held out: run
  it once, after the change is final, and report what it gives.
