#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# ADR-042: esta versión no se instala sobre la 0.1.45 (run.sh, contenedor propio). Con el paquete instalado lo impide
# Breaks antes de ejecutar nada; con el paquete quitado y su estado en disco, preinst. En los dos casos nada cambia.
set -euo pipefail
export LC_ALL=C SYSTEMD_COLORS=0
cd /src
fail() { echo "FALLO: $*" >&2; exit 1; }
bash packaging/deb/build.sh /cache/target/release 0.7.0 "$(dpkg --print-architecture)" /tmp/new.deb
dpkg -i /old/atenea.deb
install -d -m 0700 /var/lib/atenea/networks/sintetica
printf 'estado sintético\n' > /var/lib/atenea/networks/sintetica/marca
printf '# agent.toml sintético\n' > /etc/atenea/agent.toml
snapshot() { find /etc/atenea /var/lib/atenea -print0 | sort -z | xargs -0 stat -c '%n %a %U %s'; }
snapshot > /tmp/before
not_installed() {
    # shellcheck disable=SC2016 # formato de dpkg-query
    if [ "$(dpkg-query -W -f '${Status}' atenea-one 2>/dev/null)" = 'install ok installed' ]; then fail "$1: atenea-one quedó instalado"; fi
}

if dpkg -i /tmp/new.deb > /tmp/install.log 2>&1; then fail 'se instaló sobre el paquete 0.1.45'; fi
grep -q 'atenea-one breaks atenea' /tmp/install.log || { cat /tmp/install.log; fail 'no lo rechazó Breaks'; }
not_installed 'con 0.1.45 instalada'
# shellcheck disable=SC2016
[ "$(dpkg-query -W -f '${Version}' atenea)" = 0.1.45 ] || fail 'cambió el paquete 0.1.45'
snapshot | diff /tmp/before - || fail 'cambió el estado de 0.1.45'
echo 'Rechazo con el paquete 0.1.45 instalado: OK'

dpkg -r atenea
snapshot > /tmp/before
if dpkg -i /tmp/new.deb > /tmp/install.log 2>&1; then fail 'se instaló sobre el estado de 0.1.45'; fi
grep -q 'Instale antes la versión de transición 0.1.46' /tmp/install.log || { cat /tmp/install.log; fail 'falta el mensaje de preinst'; }
not_installed 'con el estado de 0.1.45'
snapshot | diff /tmp/before - || fail 'cambió el estado de 0.1.45 tras el rechazo de preinst'
echo 'Rechazo con el estado de 0.1.45 en disco: OK'
