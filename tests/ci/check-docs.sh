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
echo "check-docs: ok"
