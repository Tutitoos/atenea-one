#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Comprueba el paquete que `build.sh` dejó en DIRECTORIO instalándolo de verdad y arrancando la aplicación instalada con la
# prueba de humo. SOLO para un runner desechable o un equipo de pruebas: Linux instala y desinstala con apt (sudo);
# macOS solo monta el DMG en solo lectura.
set -euo pipefail
if [ "$#" -ne 1 ]; then
    echo "Uso: $0 DIRECTORIO" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
dir=$(cd "$1" && pwd)
smoke="$root/apps/desktop/scripts/smoke.py"
case "$(uname -s)" in
    Linux)
        deb=$(ls "$dir"/atenea-one-desktop-*-linux-*.deb)
        # ADR-022: el .deb depende del cliente en la MISMA versión. Sin él, apt debe negarse a instalar...
        version=$(dpkg-deb -f "$deb" Version)
        [ "$(dpkg-deb -f "$deb" Depends | tr ',' '\n' | sed 's/^ *//' | grep -x "atenea-one (= $version)")" ] || { echo "Falta Depends: atenea-one (= $version)" >&2; exit 1; }
        if sudo apt-get install -y --no-install-recommends "$deb" > /dev/null 2>&1; then
            echo 'apt instaló la aplicación sin el cliente' >&2; exit 1
        fi
        # ... y con un cliente de otra versión también. Se instala uno ficticio (solo control; es de esta prueba, no se publica).
        stub=$(mktemp -d)
        arch=$(dpkg-deb -f "$deb" Architecture)
        mkdir -p "$stub/atenea-one/DEBIAN"
        for v in "0.0.0-prueba" "$version"; do
            printf 'Package: atenea-one\nVersion: %s\nArchitecture: %s\nMaintainer: prueba <prueba@example.invalid>\nDescription: cliente ficticio de la prueba\n' "$v" "$arch" > "$stub/atenea-one/DEBIAN/control"
            dpkg-deb --root-owner-group --build "$stub/atenea-one" "$stub/atenea-one_$v.deb" > /dev/null
        done
        sudo dpkg -i "$stub/atenea-one_0.0.0-prueba.deb" > /dev/null
        if sudo apt-get install -y --no-install-recommends "$deb" > /dev/null 2>&1; then
            echo 'apt instaló la aplicación con un cliente de otra versión' >&2; exit 1
        fi
        sudo dpkg -i "$stub/atenea-one_$version.deb" > /dev/null
        sudo apt-get install -y --no-install-recommends "$deb"
        for f in /usr/bin/atenea-one-desktop /usr/share/applications/atenea-one-desktop.desktop /usr/share/icons/hicolor/256x256/apps/atenea-one-desktop.png; do
            [ -f "$f" ] || { echo "Falta $f tras instalar" >&2; exit 1; }
        done
        grep -q '^Exec=atenea-one-desktop' /usr/share/applications/atenea-one-desktop.desktop
        # El runner no tiene bandeja ni sandbox de usuario: mismas variables que la prueba de humo de CI.
        WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 GDK_BACKEND=x11 WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1 \
            python3 "$smoke" 120 xvfb-run -a dbus-run-session -- /usr/bin/atenea-one-desktop
        sudo apt-get remove -y atenea-one-desktop atenea-one
        if [ -e /usr/bin/atenea-one-desktop ]; then echo 'El binario sigue instalado tras desinstalar' >&2; exit 1; fi
        ;;
    Darwin)
        dmg=$(ls "$dir"/atenea-one-desktop-*-macos-*.dmg)
        mount=$(mktemp -d)
        trap 'hdiutil detach -quiet "$mount" || true' EXIT
        hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mount" "$dmg"
        app="$mount/Atenea One.app"
        plutil -lint "$app/Contents/Info.plist"
        codesign --verify --deep --strict "$app"
        python3 "$smoke" 120 "$app/Contents/MacOS/atenea-one-desktop"
        ;;
    MINGW* | MSYS* | CYGWIN*)
        # Sin paquete propio: el instalador único se comprueba en CI (tests/windows) y en el job `suite-windows`.
        echo 'Windows: sin paquete de escritorio propio'
        exit 0
        ;;
    *) echo "Sistema no admitido: $(uname -s)" >&2; exit 2 ;;
esac
echo "PAQUETE: OK ($(uname -s))"
