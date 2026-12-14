#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-nombre.py`: pasa en el repositorio, rechaza un nombre `atenea` nuevo y acepta los permitidos y
# las rutas excluidas.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-nombre.py" --self-test
python3 "$root/scripts/check-nombre.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/scripts" "$tmp/viejo"
cp "$root/scripts/check-nombre.py" "$tmp/scripts/"
printf 'token one.atenea.\nruta viejo/\nruta scripts/\n' >"$tmp/scripts/nombre-permitidos.txt"
cd "$tmp"
git init -q
printf 'atenea-one one.atenea.agent\n' >a.txt
printf 'atenea\n' >viejo/b.txt
python3 scripts/check-nombre.py >/dev/null

for nuevo in 'ATENEA_CLI' '/etc/atenea' 'atenea network up'; do
    printf '%s\n' "$nuevo" >c.txt
    if python3 scripts/check-nombre.py >/dev/null 2>&1; then echo "check-nombre.py no rechaza «$nuevo»" >&2; exit 1; fi
done
echo "nombre: ok"
