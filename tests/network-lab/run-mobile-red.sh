#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Fase 5 del móvil (rutas aprobadas, DNS dividido, conflicto con la LAN local y cambio de red) en un contenedor
# privilegiado y desechable. Requiere Docker. Uso: tests/network-lab/run-mobile-red.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
docker build -q -t atenea-one-lab tests/network-lab >/dev/null
exec docker run --rm --privileged \
  -v "$PWD":/src:ro -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/cache/target \
  -w /src atenea-one-lab bash tests/network-lab/e2e-mobile-red.sh
