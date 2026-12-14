#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de versiones mixtas (agentes, coordinator y relay de dos versiones). Todo en un contenedor privilegiado y desechable.
# Uso: ATENEA_ONE_OLD_TAG=v0.1.42 tests/network-lab/nat/run-e2e-mixed.sh
set -euo pipefail
cd "$(dirname "$0")/../../.."
OLD_TAG=${ATENEA_ONE_OLD_TAG:-v0.1.42}
OLD=$(mktemp -d "${TMPDIR:-/tmp}/atenea-one-old.XXXXXX")
trap 'git worktree remove --force "$OLD" >/dev/null 2>&1 || rm -rf "$OLD"' EXIT
git worktree add --detach "$OLD" "$OLD_TAG" >/dev/null
docker run --rm --pull=never --privileged \
  -v "$PWD":/src:ro -v "$OLD":/old:ro -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/cache/target \
  -w /src atenea-one-lab bash tests/network-lab/nat/e2e-mixed.sh
