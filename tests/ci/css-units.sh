#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba scripts/check-css-units.py: el CSS real pasa; font-size y font con px fallan; px en espaciado y rem pasan.
set -eu
cd "$(dirname "$0")/../.."
script="$PWD/scripts/check-css-units.py"
python3 "$script" || { echo "el CSS del panel usa px en tipografía" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/apps/web/app"
run() { printf '%s\n' "$1" >"$tmp/apps/web/app/x.css"; CHECK_CSS_ROOT="$tmp" python3 "$script" >/dev/null 2>&1; }
run '.a { font-size: .875rem; padding: 4px; font: 500 .8rem/1.6 var(--m); border: 1px solid; }' || { echo "rechaza CSS válido" >&2; exit 1; }
for bad in '.a { font-size: 14px; }' '.a{font-size:14px}' '.a { font: 500 13px/1.6 var(--m); }'; do
  if run "$bad"; then echo "no rechaza: $bad" >&2; exit 1; fi
done
echo "css-units: ok"
