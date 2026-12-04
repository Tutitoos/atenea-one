#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Trinquete de `clippy::expect_used`: los `expect(` de producción están permitidos (invariantes con mensaje), pero su
# número no puede crecer. No va como `warn` en `[workspace.lints]` porque `-D warnings` lo convertiría en error.
# El límite está en scripts/expect-used.limit; al bajar el número, se baja el límite en la misma PR
# (el trinquete también falla si el límite queda por encima del número real: un límite holgado dejaría entrar expect nuevos).
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
limit="${EXPECT_LIMIT:-$(cat "$root/scripts/expect-used.limit")}"
found=$(cd "$root" && cargo clippy --workspace --all-targets --locked --message-format=short -- -W clippy::expect_used 2>&1 |
  grep -E ': warning: used `expect\(\)`' | sort -u | wc -l)
if [ "$found" -gt "$limit" ]; then
  echo "expect_used: $found avisos, el límite es $limit. Usa Result y ?, o explica la invariante y sube el límite a propósito." >&2
  exit 1
fi
if [ "$found" -lt "$limit" ]; then
  echo "expect_used: $found avisos, por debajo del límite $limit. Baja scripts/expect-used.limit a $found en esta misma PR." >&2
  exit 1
fi
echo "expect_used: $found de $limit"
