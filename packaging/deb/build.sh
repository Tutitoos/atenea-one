#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Empaqueta binarios Linux ya compilados; no compila ni descarga nada.
set -euo pipefail
if [ "$#" -ne 4 ]; then
    echo "Uso: $0 DIRECTORIO_BINARIOS VERSION amd64|arm64 SALIDA.deb" >&2
    exit 2
fi
bin=$(cd "$1" && pwd)
version=$2
arch=$3
commit=${ATENEA_ONE_BUILD_COMMIT:-unknown}
[[ "$commit" =~ ^([0-9a-f]{40}|unknown)$ ]] || { echo 'Commit inválido' >&2; exit 2; }
output=$4
case "$arch" in amd64|arm64) ;; *) echo 'Arquitectura no admitida' >&2; exit 2 ;; esac
[[ "$version" =~ ^[0-9][a-zA-Z0-9.+:~\-]*$ ]] || { echo 'Versión Debian inválida' >&2; exit 2; }
for name in atenea-one atenea-one-agent; do
    [ -x "$bin/$name" ] || { echo "Falta el ejecutable $bin/$name" >&2; exit 1; }
done
root=$(cd "$(dirname "$0")/../.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
# El paquete sigue llamándose `atenea` hasta la versión de retirada (ADR-042), y su documentación con él. Conflicts y
# Replaces con atenea-one permiten volver de esa versión a esta con dpkg -i, como una actualización.
install -d "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/lib/atenea-one" "$stage/usr/lib/systemd/system" "$stage/usr/lib/tmpfiles.d" "$stage/usr/share/doc/atenea"
install -m 0755 "$bin/atenea-one" "$bin/atenea-one-agent" "$stage/usr/bin/"
# Alias de la versión de transición (ADR-042): el mismo binario, que avisa de que el nombre se retirará.
ln -s atenea-one "$stage/usr/bin/atenea"
install -m 0644 "$root/packaging/systemd/atenea-one-agent.service" "$root/packaging/systemd/atenea-one-network@.service" "$stage/usr/lib/systemd/system/"
install -m 0644 "$root/packaging/systemd/atenea-one-tmpfiles.conf" "$stage/usr/lib/tmpfiles.d/atenea-one.conf"
install -m 0755 "$root/packaging/systemd/network-agent" "$root/packaging/deb/migrate-names" "$stage/usr/lib/atenea-one/"
install -m 0644 "$root/packaging/deb/agent.toml.example" "$root/packaging/deb/99-atenea-router.conf.example" "$stage/usr/share/doc/atenea/"
chmod 0755 "$stage"
install -m 0644 "$root/docs/operations/instalacion-linux.md" "$root/docs/operations/router-de-subred.md" "$stage/usr/share/doc/atenea/"
for script in postinst prerm postrm; do
    install -m 0755 "$root/packaging/deb/$script" "$stage/DEBIAN/"
done
cat > "$stage/DEBIAN/control" <<EOF
Package: atenea
Version: $version
Architecture: $arch
X-Atenea-Commit: $commit
Maintainer: Equipo Atenea One <maintainers@example.invalid>
Section: net
Priority: optional
Depends: libc6 (>= 2.39), libgcc-s1, libssl3t64, systemd, passwd, nftables, iproute2, ca-certificates
Conflicts: atenea-one
Replaces: atenea-one
Suggests: systemd-resolved
Description: Agente y CLI de Atenea One
 Red privada con configuración firmada, rutas aprobadas y DNS dividido.
EOF
dpkg-deb --root-owner-group -Zxz --build "$stage" "$output"
