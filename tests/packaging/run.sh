#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Requiere Docker Linux con cgroup v2; no ejecutar sobre el host Proxmox.
# El ensayo de actualización usa el .deb 0.1.45 publicado: ATENEA_ONE_PACKAGING_OLD_DEB o, si falta, se descarga
# con gh una vez (comprobado contra SHA256SUMS de la misma versión).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
if [ "${1:-}" = "--release" ]; then
    exec bash "$root/tests/release/install-deb.sh" "$2" "$3"
fi
name="atenea-one-packaging-$$"
image=${ATENEA_ONE_PACKAGING_IMAGE:-atenea-one-packaging}
cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
}
trap cleanup EXIT
[ "$(docker info --format '{{.CgroupVersion}}')" = 2 ] || { echo 'Se requiere cgroup v2' >&2; exit 1; }
old_deb=${ATENEA_ONE_PACKAGING_OLD_DEB:-}
if [ -z "$old_deb" ]; then
    cache=${XDG_CACHE_HOME:-$HOME/.cache}/atenea-one-rel0145
    if [ ! -f "$cache/atenea.deb" ]; then
        mkdir -p "$cache"
        gh release download v0.1.45 --repo Tutitoos/atenea-one -p atenea.deb -p SHA256SUMS -D "$cache" --clobber
    fi
    (cd "$cache" && awk '$2 == "atenea.deb"' SHA256SUMS | sha256sum -c --strict -)
    old_deb=$cache/atenea.deb
fi
old_deb=$(realpath "$old_deb")
# Reutiliza la imagen/volumen del laboratorio; no instala toolchains en el anfitrión.
docker image inspect atenea-one-lab >/dev/null
docker image inspect "$image" >/dev/null
docker volume inspect atenea-one-lab-target >/dev/null
docker volume inspect atenea-one-cargo-registry >/dev/null
docker run --rm --pull=never --network none -e CARGO_BUILD_JOBS=2 -v "$root:/src:ro" -v atenea-one-lab-target:/cache -v atenea-one-cargo-registry:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/cache/target -w /src atenea-one-lab:latest \
    cargo build --release --locked --offline -p atenea-one-cli -p atenea-one-agent
# Cada ensayo en un contenedor limpio con systemd como PID 1.
lab() {
    docker run -d --pull=never --network none --name "$name" --privileged --cgroupns=host \
        --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
        -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
        -e ATENEA_ONE_PACKAGING_NO_DNS="${ATENEA_ONE_PACKAGING_NO_DNS:-0}" \
        -v "$root:/src:ro" -v atenea-one-lab-target:/cache:ro -v "$old_deb:/old/atenea.deb:ro" "$image" /lib/systemd/systemd >/dev/null
    for ((i=0; i<60; i++)); do
        if docker exec "$name" systemctl show --property=Version --value >/dev/null 2>&1; then
            break
        fi
        sleep 1
    done
    docker exec "$name" bash "/src/tests/packaging/$1"
    cleanup
}
lab in-container.sh
lab upgrade-rename.sh
