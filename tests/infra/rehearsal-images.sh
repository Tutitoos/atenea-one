#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Construye, sin red, imágenes control-plane/coordinator/relay de UNA revisión (worktree) sobre las bases
# atenea/<servicio>:local ya existentes (solo sustituye binarios e identidad, como scripts/release/build-local.sh,
# sin su `cargo metadata`, que exige fuentes de otras plataformas ausentes de la caché).
# Uso: rehearsal-images.sh <worktree> <etiqueta>   -> atenea-one-rehearsal/<servicio>:<etiqueta>
set -euo pipefail
src=$(cd "${1:?Uso: rehearsal-images.sh <worktree> <etiqueta>}" && pwd -P)
tag=${2:?etiqueta}
[[ $tag =~ ^[a-z0-9][a-z0-9.-]*$ ]]
commit=$(git -C "$src" rev-parse HEAD)
version=$(python3 -c 'import sys, tomllib; print(tomllib.load(open(sys.argv[1] + "/apps/cli/Cargo.toml", "rb"))["package"]["version"])' "$src")
epoch=$(git -C "$src" show -s --format=%ct HEAD)
for image in atenea-one-lab atenea-one/control-plane:local atenea-one/coordinator:local atenea-one/relay:local; do
    docker image inspect "$image" >/dev/null
done
work=$(mktemp -d /private/tmp/atenea-rehearsal-images.XXXXXX)
trap 'rm -rf "$work"' EXIT
docker run --rm --pull never --network none \
    -v "$src:/src:ro" -v "$work:/out" \
    -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry \
    -e ATENEA_ONE_BUILD_COMMIT="$commit" -e ATENEA_BUILD_COMMIT="$commit" -e ATENEA_ONE_VERSION="$version" -e SOURCE_DATE_EPOCH="$epoch" \
    -e RUSTUP_TOOLCHAIN=1.99.1 -e CARGO_BUILD_JOBS=2 -e CARGO_TARGET_DIR=/cache/target \
    --entrypoint bash atenea-one-lab -c '
        set -euo pipefail
        mkdir /tmp/build && cd /tmp/build
        cp -R /src/Cargo.toml /src/Cargo.lock /src/crates /src/apps .
        # Cargo decide por mtimes: dos revisiones no deben reutilizar artefactos de la otra.
        find crates apps -name "*.rs" -exec touch {} +
        # Las revisiones anteriores a ADR-042 llaman atenea-* a sus paquetes y binarios; se copian con el nombre nuevo.
        p=atenea-one; grep -q "^name = \"atenea-one\"" apps/cli/Cargo.toml || p=atenea
        cargo build --release --locked --offline -p atenea-one-cli -p atenea-one-control-plane -p atenea-one-coordinator -p atenea-one-relay 2>/dev/null \
            || cargo build --release --locked --offline -p atenea-cli -p atenea-control-plane -p atenea-coordinator -p atenea-relay
        for name in "" -control-plane -coordinator -relay; do
            [ "$(/cache/target/release/$p$name --version)" = "$p$name $ATENEA_ONE_VERSION ($ATENEA_ONE_BUILD_COMMIT)" ]
            cp /cache/target/release/$p$name /out/atenea-one$name
            echo "$p$name" > /out/atenea-one$name.prefix
        done
    '
for service in control-plane coordinator relay; do
    mkdir "$work/$service"
    cp "$work/atenea-one-$service" "$work/$service/"
    [ "$service" = relay ] || cp "$work/atenea-one" "$work/$service/"
    {
        echo "FROM atenea-one/$service:local"
        echo "LABEL org.opencontainers.image.revision=$commit"
        echo "COPY atenea-one-$service /usr/local/bin/atenea-one-$service"
        [ "$service" = relay ] || echo "COPY atenea-one /usr/local/bin/atenea-one"
    } > "$work/$service/Dockerfile"
    ref="atenea-one-rehearsal/$service:$tag"
    docker build --pull=false --network none -q -t "$ref" "$work/$service" >/dev/null
    reported=$(docker run --rm --pull never --network none "$ref" --version)
    [ "$reported" = "$(cat "$work/atenea-one-$service.prefix") $version ($commit)" ] || { echo "versión inesperada en $ref: $reported" >&2; exit 1; }
    echo "$service $ref $reported"
done
