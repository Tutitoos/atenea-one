#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Ensayo de actualización (ADR-042): coordinator, relay y dos pares de la versión de transición (OLD_REF, por defecto
# v0.1.46) pasan a esta, un par vuelve atrás y otra vez adelante (ver upgrade-rename.py). Con OLD_REF=v0.1.45 ensaya el
# salto de los nombres antiguos a los nuevos. Compila los dos árboles en atenea-one-lab, sin red y con las cachés locales.
set -euo pipefail
cd "$(dirname "$0")/../.."
old_ref=${OLD_REF:-v0.1.46}
docker image inspect atenea-one-lab >/dev/null
git rev-parse -q --verify "$old_ref^{commit}" >/dev/null || git fetch -q --depth 1 origin tag "$old_ref"
tmp=$(mktemp -d)
container="atenea-one-rename-$$"
trap 'docker rm -f "$container" >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
git archive "$old_ref" | tar -x -C "$tmp"
# Un directorio de compilación por revisión: cargo decide por fechas y podría reutilizar artefactos de otro árbol.
old_target=/cache/target-old-$(git rev-parse --short=12 "$old_ref^{commit}")
# La imagen trae un solo toolchain; los dos árboles fijan otro en rust-toolchain.toml y sin red no se descargaría.
docker run --pull=never --rm --name "$container" --network none --privileged -e CARGO_NET_OFFLINE=true -e OLD_TARGET="$old_target" \
  -v "$PWD:/src:ro" -v "$tmp:/old:ro" -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry \
  -w /src atenea-one-lab bash -euc '
    export RUSTUP_TOOLCHAIN=$(rustup default | cut -d" " -f1)
    # Paquetes atenea-* hasta la 0.1.45 y atenea-one-* después.
    p=atenea-one-; grep -q "^name = \"atenea-one-cli\"" /old/apps/cli/Cargo.toml || p=atenea-
    (cd /old && CARGO_TARGET_DIR=$OLD_TARGET cargo build --release --locked -q \
      -p ${p}cli -p ${p}agent -p ${p}coordinator -p ${p}relay)
    CARGO_TARGET_DIR=/cache/target cargo build --release --locked -q \
      -p atenea-one-cli -p atenea-one-agent -p atenea-one-coordinator -p atenea-one-relay
    exec python3 tests/network-lab/upgrade-rename.py "$OLD_TARGET/release" /cache/target/release'
