#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Conserva claves y configuración; la eliminación de identidad requiere decisión explícita.
set -eu
[ "$(id -u)" = 0 ] || { echo 'Se requiere root' >&2; exit 1; }
# No interpretar plists ajenos ni cargar código desde una ruta sustituible.
bin='/Library/Atenea One/bin'
for path in /Library '/Library/Atenea One' "$bin" "$bin/atenea-network.sh" "$bin/atenea-one-agent"; do
    [ ! -L "$path" ] || exit 78
    set -- $(/usr/bin/stat -f '%u %Sp' "$path")
    case "$1 $2" in '0 '?????-??-*) ;; *) exit 78 ;; esac
done
. "$bin/atenea-network.sh"
for plist in /Library/LaunchDaemons/one.atenea.network.*.plist; do
    [ -e "$plist" ] || continue
    if ! network_plist "$plist"; then
        echo "No se toca un plist de red no reconocido: $plist" >&2
        continue
    fi
    stop_service "$label"
    if [ -f "$config" ]; then
        "$bin/atenea-one-agent" cleanup --config "$config"
    fi
    rm -f "$plist"
    # Nunca recorrer un runtime sustituido ni borrar identidades. Si el agente murió sin limpiar, sus sockets siguen aquí.
    if trusted_dir /var/run/atenea-one && trusted_dir "$runtime"; then
        rm -f "$runtime/control.sock" "$runtime/status.sock"
        rmdir "$runtime" 2>/dev/null || :
    fi
done
config='/Library/Application Support/Atenea One/agent.toml'
stop_service one.atenea.agent
if [ -f "$config" ]; then
    "$bin/atenea-one-agent" cleanup --config "$config"
fi
# Incluye los nombres anteriores a ADR-042: /etc/paths.d/atenea y los enlaces /Library/Atenea y /var/run/atenea.
rm -f /Library/LaunchDaemons/one.atenea.agent.plist /etc/paths.d/atenea-one /etc/paths.d/atenea
rm -f "$bin/atenea-one" "$bin/atenea" "$bin/atenea-one-agent" "$bin/atenea-launchd.sh" "$bin/atenea-network.sh"
rm -f /var/run/atenea-one/control.sock /var/run/atenea-one/status.sock
rmdir /var/run/atenea-one 2>/dev/null || :
if [ -L /var/run/atenea ]; then rm -f /var/run/atenea; fi
pkgutil --forget one.atenea.client >/dev/null 2>&1 || :
rm -f "$bin/atenea-uninstall.sh"
rmdir "$bin" '/Library/Atenea One' 2>/dev/null || :
if [ -L /Library/Atenea ]; then rm -f /Library/Atenea; fi
