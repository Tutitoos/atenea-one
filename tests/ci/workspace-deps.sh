#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-workspace-deps.py`: pasa en el repositorio, rechaza una dependencia nueva repetida fuera del
# workspace, acepta `workspace = true` con `features` y rechaza una entrada de la lista base que ya cumple.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-workspace-deps.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts" "$tmp/crates/a"
printf '[workspace]\nmembers = ["crates/a"]\n[workspace.dependencies]\nserde = "1"\n' >"$tmp/Cargo.toml"
printf '# vacía\n' >"$tmp/scripts/workspace-deps-baseline.txt"
check() { python3 "$root/scripts/check-workspace-deps.py" --root "$tmp" >/dev/null 2>&1; }

printf '[dependencies]\nserde = { workspace = true, features = ["derive"] }\n' >"$tmp/crates/a/Cargo.toml"
check || { echo "rechaza workspace = true con features" >&2; exit 1; }

printf '[dependencies]\nserde = "1"\n' >"$tmp/crates/a/Cargo.toml"
if check; then echo "check-workspace-deps.py no rechaza una versión repetida" >&2; exit 1; fi

printf '[target.\x27cfg(unix)\x27.dependencies]\nserde = "1"\n' >"$tmp/crates/a/Cargo.toml"
if check; then echo "check-workspace-deps.py no mira [target.*.dependencies]" >&2; exit 1; fi

printf 'crates/a/Cargo.toml:serde\n' >>"$tmp/scripts/workspace-deps-baseline.txt"
check || { echo "no acepta una entrada de la lista base" >&2; exit 1; }
printf '[dependencies]\nserde.workspace = true\n' >"$tmp/crates/a/Cargo.toml"
if check; then echo "check-workspace-deps.py acepta una entrada de la lista base que ya cumple" >&2; exit 1; fi
echo "workspace-deps: ok"
