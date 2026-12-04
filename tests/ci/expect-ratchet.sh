#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba scripts/check-expect.sh: falla con un límite que el código ya supera, pasa con uno holgado y con el
# límite real del repositorio (si no, check.sh se rompería en `main`).
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"

if EXPECT_LIMIT=0 sh "$root/scripts/check-expect.sh" >/dev/null 2>&1; then
  echo "el trinquete no falla con un límite que el código supera" >&2
  exit 1
fi
echo "  ok   falla si hay más avisos que el límite"

EXPECT_LIMIT=1000000 sh "$root/scripts/check-expect.sh" >/dev/null || { echo "el trinquete falla con un límite holgado" >&2; exit 1; }
echo "  ok   pasa con un límite holgado"

sh "$root/scripts/check-expect.sh" || { echo "el código supera scripts/expect-used.limit" >&2; exit 1; }
echo "expect-ratchet: ok"
