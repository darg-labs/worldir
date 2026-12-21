#!/usr/bin/env bash
# Re-run the measured gates on the fetched corpus and write a receipt directory.
#
#   scripts/fetch-catalog.sh && scripts/fetch-corpus.sh && scripts/run-gates.sh receipts/<name>
#
# For each assembly: determinism (two compiles, identical shape hashes), the layer summary
# (compile --json), robot cell requirements (cell --json), and the benchmark gates T1 (standard
# part identity, names stripped), T2 (BOM lines) and T3 (fastener stacks). CPU only.
set -euo pipefail

OUT="${1:?usage: run-gates.sh OUT_DIR}"
DATA="${CORPUS_DIR:-corpus/data}"
mkdir -p "$OUT"

cargo build --release -j "${JOBS:-8}" -p worldir >&2
W=target/release/worldir

{
  echo "commit      $(git rev-parse HEAD)$(git diff --quiet HEAD -- crates Cargo.toml Cargo.lock || echo ' (dirty)')"
  echo "rustc       $(rustc --version)"
  echo "cpu         $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"
  echo "threads     single-threaded compiler (one core per run)"
  echo "date        $(date -u +%Y-%m-%dT%H:%MZ)"
  echo "catalogue   FastenersWB FsData @ 1bf77f734d12 (scripts/fetch-catalog.sh)"
  echo
  echo "sha256 of inputs:"
  (cd "$DATA" && sha256sum Voron_2.4r2_Assembly.step trident_assembly.step)
} > "$OUT/environment.txt"

: > "$OUT/commands.txt"
run() { # name, then the command
  local name=$1; shift
  echo "$*  > $name" >> "$OUT/commands.txt"
  local t0=$(date +%s.%N)
  "$@" > "$OUT/$name"
  local t1=$(date +%s.%N)
  printf '%-34s %6.1f s\n' "$name" "$(echo "$t1 - $t0" | bc)" >> "$OUT/timings.txt"
}
: > "$OUT/timings.txt"

for a in voron24:Voron_2.4r2_Assembly.step trident:trident_assembly.step; do
  key=${a%%:*}; file=$DATA/${a#*:}
  run "$key.determinism.json" $W determinism "$file"
  run "$key.compile.json" $W compile "$file" --json
  run "$key.cell.json" $W cell "$file" --json
  run "$key.bench.json" $W bench "$file" --t2 --t3 --show 20
done
echo "receipts in $OUT" >&2
