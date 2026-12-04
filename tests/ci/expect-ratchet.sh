#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba scripts/check-expect.sh: falla con un límite que el código ya supera, falla con uno holgado (el límite
# debe ser exacto) y pasa con el límite real del repositorio (si no, check.sh se rompería en `main`).
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"

if EXPECT_LIMIT=0 sh "$root/scripts/check-expect.sh" >/dev/null 2>&1; then
  echo "el trinquete no falla con un límite que el código supera" >&2
  exit 1
fi
echo "  ok   falla si hay más avisos que el límite"

if EXPECT_LIMIT=1000000 sh "$root/scripts/check-expect.sh" >/dev/null 2>&1; then
  echo "el trinquete no falla con un límite holgado" >&2
  exit 1
fi
echo "  ok   falla si el límite está por encima del número real"

sh "$root/scripts/check-expect.sh" || { echo "el código supera scripts/expect-used.limit" >&2; exit 1; }
echo "expect-ratchet: ok"
