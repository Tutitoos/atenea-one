#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-allows.py`: pasa en el repositorio, rechaza un `#[allow]` nuevo sin motivo y rechaza una
# entrada de la lista base que ya cumple (la lista solo puede encogerse).
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-allows.py" --self-test
python3 "$root/scripts/check-allows.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/scripts"
cp "$root/scripts/check-allows.py" "$tmp/scripts/"
printf '# vacía\n' >"$tmp/scripts/allows-baseline.txt"
cd "$tmp"
git init -q
printf '#![allow(dead_code)] // se usa desde FFI\n' >ok.rs
git add -A
python3 scripts/check-allows.py >/dev/null

printf '#![allow(dead_code)]\n' >bad.rs
git add -A
if python3 scripts/check-allows.py >/dev/null 2>&1; then echo "check-allows.py no rechaza un allow sin motivo" >&2; exit 1; fi

printf 'ok.rs\n' >>scripts/allows-baseline.txt
printf '#![allow(dead_code)] // motivo\n' >bad.rs
printf 'bad.rs\n' >>scripts/allows-baseline.txt
if python3 scripts/check-allows.py >/dev/null 2>&1; then echo "check-allows.py acepta una entrada de la lista base que ya cumple" >&2; exit 1; fi
echo "allows: ok"
