#!/usr/bin/env bash
# Fetch the standard-part dimension tables the identity matcher reads.
#
# Source: FreeCAD Fasteners Workbench (shaise/FreeCAD_FastenersWB), FsData/*.csv, licensed
# LGPL-2.1. They are NOT redistributed in this repository or compiled into the binary: this
# script downloads a pinned copy for local use and checks every file against its SHA256.
#
# Usage: scripts/fetch-catalog.sh [DIR]
#   DIR defaults to $WORLDIR_CATALOG_DIR, then ~/.cache/worldir/catalog (where worldir looks).
set -euo pipefail

COMMIT=1bf77f734d1b2caf7b78987c18bdf0f2da6df360
BASE="https://raw.githubusercontent.com/shaise/FreeCAD_FastenersWB/${COMMIT}/FsData"
DIR="${1:-${WORLDIR_CATALOG_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/worldir/catalog}}"

# name  sha256
FILES="
din653def.csv     fa5d5f387d952e73fee605a6b21a72ec406e30562240d100949ee756ef42be78
din6912def.csv    2eab26e42dc11797318d0ce4bb7243c76e990250ad3daad082bee7f235d9ef98
iso10642def.csv   0ba049a03049d0be61f34504586861b7347c922c5dc56d4cfcba4a5973adcc06
iso4017head.csv   29d988b332675aa1b593471f800c88c3c63392c9ea2ca7b5b9fbd924fc7661ad
iso4032def.csv    f932277db18b95ad519689f5b61114b4160209dcc1e59a2f20048c15b9c9de71
iso4035def.csv    5da0b145ecba41968f8157fd9dd0323eb8176a3285431719a34fb11bbce79556
iso4762def.csv    b7620e4ac90cac13bc713236cfff37aced0dd7cabd674f8a3474a76f9e2a27da
iso7040def.csv    0f5f4c80d24db227e664af166dd90c5b09fe42760f3ef8515dc989c434160bff
iso7045def.csv    ea6cff4ab0069c9418c5261ba113f0bae39718eea2d1939e592a02cb1230e914
iso7089def.csv    ec31876ef1992b778c98df84570966f36d82719f75c36e658ff8bf75b8845e5b
iso7093def.csv    0da537ae078dd47365d960b1006fff4d22bb45d9e132e581ed41c9a8b3c75971
iso7380def.csv    74fe0a67ba1a049c20e4e0bb4b0fcf20563a477c9fdad147368ddcde75782f48
iso888length.csv  8f97af15364f8e1da35d7c0e455901ff7c48a55742a6eed2ea84de4f7dd12341
"

mkdir -p "$DIR"
echo "fetching FastenersWB FsData tables (LGPL-2.1) at ${COMMIT:0:12} into $DIR"
echo "$FILES" | while read -r name sum; do
  [ -z "$name" ] && continue
  if [ -f "$DIR/$name" ] && echo "$sum  $DIR/$name" | sha256sum -c --quiet - 2>/dev/null; then
    continue
  fi
  curl -sSfL -o "$DIR/$name.partial" "$BASE/$name"
  echo "$sum  $DIR/$name.partial" | sha256sum -c --quiet - || { echo "checksum mismatch: $name" >&2; exit 1; }
  mv "$DIR/$name.partial" "$DIR/$name"
done
echo "ok: $(ls "$DIR"/*.csv | wc -l) tables in $DIR"
