#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/audit/check-docs.py` con árboles temporales: un enlace válido pasa; un enlace roto y un token
# literal fallan. Sin los casos negativos, una comprobación que nunca falla pasaría por buena.
set -eu
cd "$(dirname "$0")/../.."
script="$PWD/scripts/audit/check-docs.py"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/docs/audit"
doc="$tmp/docs/audit/a.md"

printf '# A\n\n[ok](a.md)\n' >"$doc"
CHECK_DOCS_ROOT="$tmp" python3 "$script" >/dev/null || { echo "check-docs.py rechaza una documentación válida" >&2; exit 1; }

printf '# A\n\n[roto](no-existe.md)\n' >"$doc"
if CHECK_DOCS_ROOT="$tmp" python3 "$script" >/dev/null 2>&1; then
  echo "check-docs.py no detecta un enlace roto" >&2; exit 1
fi

printf '# A\n\ntoken ghp_%s\n' "$(printf 'a%.0s' $(seq 1 24))" >"$doc"
if CHECK_DOCS_ROOT="$tmp" python3 "$script" >/dev/null 2>&1; then
  echo "check-docs.py no detecta una credencial literal" >&2; exit 1
fi

# Una IP pública en cualquier documento de docs/ (no solo en docs/audit) delata un nodo real; las privadas, de documentación,
# CGNAT y ULA valen, igual que los resolvedores públicos conocidos.
printf '# A\n' >"$doc"
mkdir -p "$tmp/docs/operations"
printf '# B\n\n10.77.0.1 192.0.2.7 100.64.0.9 fd77::2 2001:db8::5 8.8.8.8\n' >"$tmp/docs/operations/b.md"
CHECK_DOCS_ROOT="$tmp" python3 "$script" >/dev/null || { echo "check-docs.py rechaza direcciones privadas o de documentación" >&2; exit 1; }
for address in 93.184.216.34 2606:4700::1111; do
  printf '# B\n\nnodo %s\n' "$address" >"$tmp/docs/operations/b.md"
  if CHECK_DOCS_ROOT="$tmp" python3 "$script" >/dev/null 2>&1; then
    echo "check-docs.py no detecta la IP pública $address fuera de docs/audit" >&2; exit 1
  fi
done
echo "check-docs: ok"
