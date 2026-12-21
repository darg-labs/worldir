#!/usr/bin/env bash
# Fetch the open-hardware assemblies the measured gates run on, pinned by commit and SHA256.
#
#   Voron 2.4r2   VoronDesign/Voron-2        GPL-3.0
#   Voron Trident VoronDesign/Voron-Trident  GPL-3.0
#
# The CAD is NOT redistributed in this repository: it is downloaded for local use into
# corpus/data/ (git-ignored). Both archives and both extracted STEP files are checked.
#
# Usage: scripts/fetch-corpus.sh [DIR]   (default corpus/data)
set -euo pipefail

DIR="${1:-corpus/data}"
mkdir -p "$DIR"

fetch() { # url zip zip_sha member member_sha
  local url=$1 zip=$2 zsum=$3 member=$4 msum=$5
  if [ -f "$DIR/$member" ] && echo "$msum  $DIR/$member" | sha256sum -c --quiet - 2>/dev/null; then
    echo "ok (cached): $member"; return
  fi
  if ! { [ -f "$DIR/$zip" ] && echo "$zsum  $DIR/$zip" | sha256sum -c --quiet - 2>/dev/null; }; then
    echo "downloading $url"
    curl -sSfL -o "$DIR/$zip.partial" "$url"
    echo "$zsum  $DIR/$zip.partial" | sha256sum -c --quiet - || { echo "checksum mismatch: $zip" >&2; exit 1; }
    mv "$DIR/$zip.partial" "$DIR/$zip"
  fi
  unzip -o -q "$DIR/$zip" "$member" -d "$DIR"
  echo "$msum  $DIR/$member" | sha256sum -c --quiet - || { echo "checksum mismatch: $member" >&2; exit 1; }
  echo "ok: $member"
}

fetch "https://github.com/VoronDesign/Voron-2/raw/7b32e405f0719881cca782500c822e01e3b16bf2/CAD/Voron_2.4r2_Assembly_STEP.zip" \
  Voron_2.4r2_Assembly_STEP.zip 36c6c58e096aa89aa05a0ef22f3b49cbceedc950424332772461ab0c779cc1c6 \
  Voron_2.4r2_Assembly.step 06b372e40217caa1a7d1f516cb74887247f809e41e1e389f740f290e98441b55

fetch "https://github.com/VoronDesign/Voron-Trident/raw/7fcb3257a3063225934d9608f82037aa6587d844/CAD/trident_assembly.step.zip" \
  trident_assembly.step.zip 9fe5a74f77048603e9289bdfcfa0db60b443252b9236ac3ef39821dc2a91209a \
  trident_assembly.step 416eda4e9212b894ed6f78ad3a6af55757115ebfcc4c18db933743d97dd48ccf
