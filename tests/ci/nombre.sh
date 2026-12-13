#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-nombre.py`: pasa en el repositorio, rechaza un nombre `atenea` nuevo, acepta los permitidos y
# las rutas excluidas, rechaza un recuento que baja sin actualizar la lista base y `--shrink` la encoge.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-nombre.py" --self-test
python3 "$root/scripts/check-nombre.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/scripts" "$tmp/viejo"
cp "$root/scripts/check-nombre.py" "$tmp/scripts/"
printf 'token one.atenea.\nruta viejo/\nruta scripts/\n' >"$tmp/scripts/nombre-permitidos.txt"
printf '1 a.txt\n' >"$tmp/scripts/nombre-baseline.txt"
cd "$tmp"
git init -q
printf 'atenea-one one.atenea.agent /etc/atenea\n' >a.txt
printf 'atenea\n' >viejo/b.txt
python3 scripts/check-nombre.py >/dev/null

printf 'ATENEA_CLI\n' >c.txt
if python3 scripts/check-nombre.py >/dev/null 2>&1; then echo "check-nombre.py no rechaza un nombre nuevo" >&2; exit 1; fi
rm c.txt

printf 'atenea-one\n' >a.txt
if python3 scripts/check-nombre.py >/dev/null 2>&1; then echo "check-nombre.py acepta un recuento que baja" >&2; exit 1; fi
python3 scripts/check-nombre.py --shrink >/dev/null
python3 scripts/check-nombre.py >/dev/null
if grep -q a.txt scripts/nombre-baseline.txt; then echo "--shrink no quita el fichero que ya cumple" >&2; exit 1; fi
echo "nombre: ok"
