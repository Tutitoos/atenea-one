#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# ADR-042 con systemd y dpkg reales, en su propio contenedor (run.sh): el .deb 0.1.45 publicado con la heredada y
# dos redes (una parada) → esta versión → vuelta a 0.1.45 → esta versión otra vez.
set -euo pipefail
export LC_ALL=C SYSTEMD_COLORS=0
cd /src
fail() { echo "FALLO: $*" >&2; journalctl --no-pager -n 80; exit 1; }
[ "$(cat /proc/1/comm)" = systemd ] || fail 'systemd no es PID 1'
tool=/cache/target/release/atenea-one
net_a=00112233-4455-6677-8899-aabb00000001
net_b=00112233-4455-6677-8899-aabb00000002
legacy_net=00112233445566778899aabbccddeeff
bash packaging/deb/build.sh /cache/target/release 0.7.0 "$(dpkg --print-architecture)" /tmp/new.deb
dpkg -i /old/atenea.deb
# shellcheck disable=SC2016 # formato de dpkg-query
[ "$(dpkg-query -W -f '${Version}' atenea)" = 0.1.45 ] || fail 'no es el paquete 0.1.45'

umask 077
mkdir /tmp/authority
"$tool" root-init --out /tmp/authority/root.key > /tmp/authority/root.pub
# config <id-hex> <device-dir> <salida> <ip>: configuración firmada sin pares; basta para que la red quede vigente.
config() {
    local issuer=/tmp/authority/$1
    [ -d "$issuer" ] || "$tool" issuer-init --root /tmp/authority/root.key --network-id "$1" --serial 1 --out-dir "$issuer" >/dev/null
    printf 'network_id = "%s"\ndevice_bundle = "%s/bundle.bin"\nvalidity_secs = 3600\ntunnel_addrs = ["%s"]\nnetwork_prefixes = ["%s/24"]\n' \
        "$1" "$2" "$4" "${4%.*}.0" > "$issuer.spec.toml"
    "$tool" issue --issuer-key "$issuer/issuer.key" --issuer-cert "$issuer/issuer.cert" --spec "$issuer.spec.toml" --out "$3"
}
device() { "$tool" device-init --dir "$1" | awk -F= '$1 == "device_id" {print $2}'; }
agent_toml() { # <interfaz> <puerto> <run> <device> <config> <estado> <id-hex> <device-id>
    cat <<EOF
interface = "$1"
listen = "0.0.0.0:$2"
ipc_socket = "$3/control.sock"
status_socket = "$3/status.sock"
status_gid = $(getent group atenea | cut -d: -f3)
noise_key_file = "$4/noise.key"
identity_key_file = "$4/identity.key"
config_file = "$5"
state_dir = "$6"
network_id = "$7"
device_id = "$8"
trust_anchor = "$(cat /tmp/authority/root.pub)"
EOF
}
# Heredada (ADR-013 §10) en marcha y habilitada.
id=$(device /var/lib/atenea/device)
config "$legacy_net" /var/lib/atenea/device /var/lib/atenea/config.bin 10.77.0.1
agent_toml atenea0 51820 /run/atenea /var/lib/atenea/device /var/lib/atenea/config.bin /var/lib/atenea/state "$legacy_net" "$id" > /etc/atenea/agent.toml
systemctl enable --now atenea-agent.service
# Dos redes con la CLI de 0.1.45; B se para antes de actualizar.
n=1
for net in "$net_a" "$net_b"; do
    dir=/var/lib/atenea/networks/$net
    mkdir -p "$dir"
    id=$(device "$dir/device")
    config "${net//-/}" "$dir/device" "$dir/device/config.bin" "10.77.$n.1"
    python3 - "$dir/network.json" "$net" "atenea$n" "$((51820 + n))" "$id" "$n" <<'PY'
import json, sys
path, net, iface, port, device, created = sys.argv[1:]
open(path, 'w').write(json.dumps(dict(
    network_id=net, name='sintetica-' + net[-8:], server='192.0.2.1', url='https://192.0.2.1',
    root_anchor_fingerprint='00' * 32, device_id=device, device_fingerprint='00' * 32,
    interface=iface, listen_port=int(port), created=int(created), join_status='aprobada')))
PY
    agent_toml "atenea$n" "$((51820 + n))" "/run/atenea/${net: -8}" "$dir/device" "$dir/device/config.bin" "$dir/device/state" "${net//-/}" "$id" > "$dir/device/agent.toml"
    atenea network --backend system up "$net"
    n=$((n + 1))
done
atenea network --backend system down "$net_b"

online() { # <socket>: la red tiene configuración vigente (con la CLI de esta versión: 0.1.45 no trae atenea-one)
    for ((i=0; i<50; i++)); do
        if "$tool" status --socket "$1" 2>/dev/null | python3 -c 'import json, sys; sys.exit(json.load(sys.stdin)["config"]["lease_active"] is not True)'; then return; fi
        sleep 0.2
    done
    fail "sin configuración vigente en $1"
}
active() { systemctl is-active --quiet "$1" || fail "$1 no está activa"; }
inactive() { if systemctl is-active --quiet "$1"; then fail "$1 sigue activa"; fi; }
for unit in atenea-agent.service "atenea-network@$net_a.service"; do active "$unit"; done
inactive "atenea-network@$net_b.service"
online /run/atenea/status.sock
online "/run/atenea/${net_a: -8}/status.sock"
identity() { (cd "$1" && find . -type f \( -name '*.key' -o -name bundle.bin \) -print0 | sort -z | xargs -0 sha256sum); }
identity /var/lib/atenea > /tmp/identity.before
gid=$(getent group atenea | cut -d: -f3)

# 0.1.45 → transición: rutas y unidades nuevas, mismas redes en marcha, B parada.
dpkg -i /tmp/new.deb
for dir in /etc/atenea /var/lib/atenea; do [ "$(readlink "$dir")" = atenea-one ] || fail "falta el enlace $dir"; done
[ "$(readlink /run/atenea)" = /run/atenea-one ] || fail 'falta el enlace /run/atenea'
[ "$(getent group atenea-one | cut -d: -f3)" = "$gid" ] || fail 'el grupo cambió de GID'
if getent group atenea >/dev/null; then fail 'queda el grupo atenea'; fi
identity /var/lib/atenea-one | diff /tmp/identity.before - || fail 'cambió la identidad del dispositivo'
for unit in atenea-one-agent.service "atenea-one-network@$net_a.service"; do
    active "$unit"
    systemctl is-enabled --quiet "$unit" || fail "$unit no quedó habilitada"
done
inactive "atenea-one-network@$net_b.service"
if systemctl is-enabled --quiet "atenea-one-network@$net_b.service"; then fail 'B quedó habilitada'; fi
[ -z "$(systemctl list-units --no-legend --state=active 'atenea-network@*' 'atenea-agent.service')" ] || fail 'quedan unidades antiguas activas'
# Rutas antiguas de los sockets: los scripts del operador siguen funcionando.
online "/run/atenea/${net_a: -8}/status.sock"
atenea-one status --socket "/run/atenea/${net_a: -8}/status.sock" >/dev/null || fail 'status por la ruta antigua'
online /run/atenea-one/status.sock
# La red parada arranca sin volver a unirse.
atenea-one network --backend system up "$net_b"
active "atenea-one-network@$net_b.service"
online "/run/atenea-one/${net_b: -8}/status.sock"
[ "$(atenea-one network list --json | python3 -c 'import json,sys; print(sorted(n["interface"] for n in json.load(sys.stdin)))')" = "['atenea1', 'atenea2']" ] || fail 'las redes migradas cambiaron de interfaz'
echo 'Actualización 0.1.45 → transición: rutas, grupo y unidades nuevas con las mismas redes: OK'

# Vuelta a 0.1.45: sigue en línea con la misma identidad.
dpkg -i /old/atenea.deb
for unit in atenea-agent.service "atenea-network@$net_a.service" "atenea-network@$net_b.service"; do
    active "$unit"
    systemctl is-enabled --quiet "$unit" || fail "$unit no quedó habilitada al volver"
done
if [ ! -d /var/lib/atenea ] || [ -L /var/lib/atenea ]; then fail 'el estado no volvió a /var/lib/atenea'; fi
# La CLI de 0.1.45 vuelve a gestionar sus redes (exige una ruta sin enlaces).
atenea network --backend system down "$net_b"
inactive "atenea-network@$net_b.service"
atenea network --backend system up "$net_b"
online /run/atenea/status.sock
online "/run/atenea/${net_a: -8}/status.sock"
online "/run/atenea/${net_b: -8}/status.sock"
identity /var/lib/atenea | diff /tmp/identity.before - || fail 'cambió la identidad al volver'
echo 'Vuelta a 0.1.45: OK'

# Y otra vez a la transición.
dpkg -i /tmp/new.deb
for unit in atenea-one-agent.service "atenea-one-network@$net_a.service" "atenea-one-network@$net_b.service"; do
    active "$unit"
    systemctl is-enabled --quiet "$unit" || fail "$unit no quedó habilitada al repetir"
done
online /run/atenea-one/status.sock
online "/run/atenea/${net_a: -8}/status.sock"
online "/run/atenea/${net_b: -8}/status.sock"
identity /var/lib/atenea-one | diff /tmp/identity.before - || fail 'cambió la identidad al repetir'
echo 'Actualización tras volver atrás: OK'

# La versión de retirada se llama atenea-one y sustituye a este paquete (Conflicts/Replaces): dpkg lo quita con
# `remove in-favour atenea-one`, no con `upgrade`. Simulación: este mismo paquete con ese nombre.
dpkg-deb -R /tmp/new.deb /tmp/renamed
sed -i -e 's/^Package: atenea$/Package: atenea-one/' -e '/^Conflicts:/d' -e '/^Replaces:/d' /tmp/renamed/DEBIAN/control
printf 'Conflicts: atenea\nReplaces: atenea\nProvides: atenea\n' >> /tmp/renamed/DEBIAN/control
dpkg-deb -b /tmp/renamed /tmp/renamed.deb >/dev/null
dpkg -i /tmp/renamed.deb
# shellcheck disable=SC2016 # formato de dpkg-query
if [ "$(dpkg-query -W -f '${Status}' atenea 2>/dev/null)" = 'install ok installed' ]; then fail 'sigue instalado el paquete atenea'; fi
for unit in atenea-one-agent.service "atenea-one-network@$net_a.service" "atenea-one-network@$net_b.service"; do
    active "$unit"
    systemctl is-enabled --quiet "$unit" || fail "$unit no quedó habilitada al cambiar de paquete"
done
online /run/atenea-one/status.sock
online "/run/atenea-one/${net_a: -8}/status.sock"
online "/run/atenea-one/${net_b: -8}/status.sock"
identity /var/lib/atenea-one | diff /tmp/identity.before - || fail 'cambió la identidad al cambiar de paquete'
echo 'Paquete renombrado atenea-one: mismas redes en marcha y habilitadas: OK'
