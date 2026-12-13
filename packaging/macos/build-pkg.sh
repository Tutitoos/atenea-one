#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Solo construye: no instala, no crea interfaces y no requiere sudo.
set -eu
repo=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
bins=${ATENEA_ONE_BIN_DIR:-"$repo/target/release"}
out="$repo/target/macos-package"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT HUP INT TERM
root="$work/root"
# Lo que se ejecuta como root va bajo /Library (root:wheel), nunca bajo /usr/local (puede ser de un usuario).
mkdir -p "$root/Library/Atenea One/bin" "$root/private/etc/paths.d" "$root/Library/LaunchDaemons" "$work/scripts"
for bin in atenea-one atenea-one-agent; do
    install -m 0755 "$bins/$bin" "$root/Library/Atenea One/bin/$bin"
done
# Alias de la versión de transición (ADR-042): el mismo binario, que avisa de que el nombre se retirará.
ln -s atenea-one "$root/Library/Atenea One/bin/atenea"
install -m 0755 "$repo/packaging/macos/atenea-uninstall.sh" "$root/Library/Atenea One/bin/atenea-uninstall.sh"
install -m 0755 "$repo/packaging/macos/atenea-launchd.sh" "$root/Library/Atenea One/bin/atenea-launchd.sh"
install -m 0644 "$repo/packaging/macos/atenea-network.sh" "$root/Library/Atenea One/bin/atenea-network.sh"
install -m 0644 "$repo/packaging/macos/one.atenea.agent.plist" "$root/Library/LaunchDaemons/one.atenea.agent.plist"
install -m 0755 "$repo/packaging/macos/postinstall" "$repo/packaging/macos/migrate-names" "$work/scripts/"
install -m 0644 /dev/stdin "$root/private/etc/paths.d/atenea-one" <<'EOF'
/Library/Atenea One/bin
EOF
mkdir -p "$root/usr/local/share/atenea"
python3 "$repo/scripts/release/build-info.py" > "$root/usr/local/share/atenea/BUILD-INFO.json"
version=${ATENEA_ONE_VERSION:-0.1.0}
case "$(uname -m)" in arm64) arch=arm64 ;; x86_64) arch=amd64 ;; *) echo 'Arquitectura no admitida' >&2; exit 2 ;; esac
pkg="$out/atenea-cli-$version-macos-$arch.pkg"
pkgbuild --root "$root" --scripts "$work/scripts" --identifier one.atenea.client --version "$version" --install-location / --ownership recommended "$work/component.pkg"
productbuild --package "$work/component.pkg" "$pkg"
printf '%s\n' "$pkg"
