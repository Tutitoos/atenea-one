#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Ejecuta el laboratorio de red en un contenedor Linux privilegiado y desechable.
# Requiere Docker. Uso: tests/network-lab/run.sh [lab.sh|shell]
set -euo pipefail
cd "$(dirname "$0")/../.."

docker build -q -t atenea-one-lab tests/network-lab >/dev/null
exec docker run --rm --privileged \
  -v "$PWD":/src:ro \
  -v atenea-one-lab-target:/cache \
  -v atenea-one-cargo-registry:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/cache/target \
  -w /src atenea-one-lab \
  bash "tests/network-lab/${1:-lab.sh}"
