#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de la fase 5: agentes + coordinator + relay (UDP y TLS tras HAProxy) con caminos forzados.
# Todo en un contenedor privilegiado y desechable. Uso: tests/network-lab/nat/run-e2e-relay.sh
set -euo pipefail
cd "$(dirname "$0")/../../.."
docker build -q -t atenea-one-lab tests/network-lab >/dev/null
exec docker run --rm --privileged \
  -v "$PWD":/src:ro -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/cache/target \
  -w /src atenea-one-lab bash tests/network-lab/nat/e2e-relay.sh
