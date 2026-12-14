#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Ensayo del cambio de nombre (ADR-042): coordinator, relay y dos pares de 0.1.45 pasan a N, un par vuelve a 0.1.45 y
# otra vez a N (ver upgrade-rename.py). Compila los dos árboles en atenea-one-lab, sin red y con las cachés locales.
set -euo pipefail
cd "$(dirname "$0")/../.."
old_ref=${OLD_REF:-v0.1.45}
docker image inspect atenea-one-lab >/dev/null
git rev-parse -q --verify "$old_ref^{commit}" >/dev/null || git fetch -q --depth 1 origin tag "$old_ref"
tmp=$(mktemp -d)
container="atenea-one-rename-$$"
trap 'docker rm -f "$container" >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
git archive "$old_ref" | tar -x -C "$tmp"
# La imagen trae un solo toolchain; los dos árboles fijan otro en rust-toolchain.toml y sin red no se descargaría.
docker run --pull=never --rm --name "$container" --network none --privileged -e CARGO_NET_OFFLINE=true \
  -v "$PWD:/src:ro" -v "$tmp:/old:ro" -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry \
  -w /src atenea-one-lab bash -euc '
    export RUSTUP_TOOLCHAIN=$(rustup default | cut -d" " -f1)
    (cd /old && CARGO_TARGET_DIR=/cache/target-0145 cargo build --release --locked -q \
      -p atenea-cli -p atenea-agent -p atenea-coordinator -p atenea-relay)
    CARGO_TARGET_DIR=/cache/target cargo build --release --locked -q \
      -p atenea-one-cli -p atenea-one-agent -p atenea-one-coordinator -p atenea-one-relay
    exec python3 tests/network-lab/upgrade-rename.py /cache/target-0145/release /cache/target/release'
