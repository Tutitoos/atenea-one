#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# El modo release de tests/packaging usa Debian/systemd precargado, sin apt.
set -euo pipefail
dist=$(cd "$1" && pwd)
commit=$2
name="atenea-one-release-install-$$"
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT
docker run -d --pull never --network none --name "$name" --privileged --cgroupns=host \
    --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
    -v /sys/fs/cgroup:/sys/fs/cgroup:rw -v "$dist:/release:ro" \
    --entrypoint /sbin/init atenea-one-infra:local >/dev/null
for ((i=0; i<60; i++)); do
    if docker exec "$name" systemctl show --property=Version --value >/dev/null 2>&1; then break; fi
    sleep 1
done
docker exec -e EXPECTED_COMMIT="$commit" "$name" bash -c '
    set -euo pipefail
    # Esta base de infraestructura carece de resolved (el paquete solo lo sugiere), no se descarga.
    dpkg -i /release/atenea-one-cli-*-linux-"$(dpkg --print-architecture)".deb
    [ "$(dpkg-query -W -f='"'"'${X-Atenea-Commit}'"'"' atenea-one)" = "$EXPECTED_COMMIT" ]
    version=$(python3 -c "import json; print(json.load(open(\"/release/release-manifest.json\"))[\"version\"])")
    [ "$(atenea-one --version)" = "atenea-one $version ($EXPECTED_COMMIT)" ]
    [ ! -e /usr/bin/atenea ] # la versión de retirada no instala el alias (ADR-042)
    [ "$(atenea-one-agent --version)" = "atenea-one-agent $version ($EXPECTED_COMMIT)" ]
    systemd-analyze verify /usr/lib/systemd/system/atenea-one-agent.service
    ! systemctl is-active --quiet atenea-one-agent
    ! systemctl is-enabled --quiet atenea-one-agent
    echo "PASS .deb instalado en Debian con systemd; versión y commit del manifiesto"
'
