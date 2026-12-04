#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-uuid-v7.py`: pasa en el repositorio, rechaza un `Uuid::new_v4()` nuevo en producción, acepta
# `now_v7`, comentarios y pruebas, y rechaza una entrada de la lista base que ya cumple.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-uuid-v7.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts" "$tmp/apps/control-plane/src"
src="$tmp/apps/control-plane/src/orgs.rs"
printf '# vacía\n' >"$tmp/scripts/uuid-v7-baseline.txt"
check() { python3 "$root/scripts/check-uuid-v7.py" --root "$tmp" >/dev/null 2>&1; }

printf '// antes: Uuid::new_v4()\nfn f() { Uuid::now_v7(); }\n#[cfg(test)]\nmod t { fn g() { Uuid::new_v4(); } }\n' >"$src"
check || { echo "rechaza now_v7, un comentario o una prueba" >&2; exit 1; }

printf 'fn f() { let id = Uuid::new_v4(); }\n' >"$src"
if check; then echo "check-uuid-v7.py no rechaza Uuid::new_v4() en producción" >&2; exit 1; fi

printf 'apps/control-plane/src/orgs.rs:1\n' >>"$tmp/scripts/uuid-v7-baseline.txt"
check || { echo "no acepta una entrada de la lista base" >&2; exit 1; }
printf 'fn f() { Uuid::now_v7(); }\n' >"$src"
if check; then echo "check-uuid-v7.py acepta una entrada de la lista base que ya cumple" >&2; exit 1; fi
echo "uuid-v7: ok"
