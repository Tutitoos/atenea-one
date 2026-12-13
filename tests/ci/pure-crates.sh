#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-pure-crates.py`: acepta los crates puros y rechaza uno que sí usa tokio.
# Sin la prueba negativa, una regla que nunca falla pasaría por buena.
set -eu
cd "$(dirname "$0")/../.."
python3 scripts/check-pure-crates.py
if python3 scripts/check-pure-crates.py --pure atenea-one-observability >/dev/null 2>&1; then
  echo "check-pure-crates.py no detecta tokio en atenea-one-observability" >&2
  exit 1
fi
echo "pure-crates: ok"
