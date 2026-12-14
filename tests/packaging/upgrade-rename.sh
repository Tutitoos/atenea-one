#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# ADR-042, versión de retirada, con systemd y dpkg reales, en su propio contenedor (run.sh): el .deb 0.1.45 publicado
# con la heredada y dos redes (una parada) → la de transición (/transition/atenea.deb) → esta versión → vuelta a la de
# transición → esta versión otra vez.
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

# 0.1.45 → transición: el punto de partida de esta versión.
dpkg -i /transition/atenea.deb
for dir in /etc/atenea /var/lib/atenea; do [ -L "$dir" ] || fail "la transición no dejó el enlace $dir"; done
for unit in atenea-one-agent.service "atenea-one-network@$net_a.service"; do active "$unit"; done
inactive "atenea-one-network@$net_b.service"
echo 'Transición sobre 0.1.45: OK'

# retired <fase>: lo que deja esta versión, con la heredada y A en marcha y la identidad de siempre.
retired() {
    # shellcheck disable=SC2016 # formato de dpkg-query
    [ "$(dpkg-query -W -f '${Status}' atenea-one)" = 'install ok installed' ] || fail "$1: atenea-one no está instalado"
    # shellcheck disable=SC2016
    if [ "$(dpkg-query -W -f '${Status}' atenea 2>/dev/null)" = 'install ok installed' ]; then fail "$1: sigue instalado atenea"; fi
    for path in /etc/atenea /var/lib/atenea /run/atenea /usr/bin/atenea /usr/lib/tmpfiles.d/atenea-one.conf; do
        if [ -e "$path" ] || [ -L "$path" ]; then fail "$1: queda $path"; fi
    done
    if grep -lE '"/(etc|var/lib|run)/atenea/' /etc/atenea-one/agent.toml /var/lib/atenea-one/networks/*/device/agent.toml; then
        fail "$1: quedan rutas antiguas en un agent.toml"
    fi
    if find /etc/systemd/system -name 'atenea-network@*' -o -name 'atenea-agent.service*' | grep -q .; then
        fail "$1: quedan dropins o habilitaciones de las unidades anteriores"
    fi
    [ "$(getent group atenea-one | cut -d: -f3)" = "$gid" ] || fail "$1: el grupo cambió de GID"
    identity /var/lib/atenea-one | diff /tmp/identity.before - || fail "$1: cambió la identidad del dispositivo"
    for unit in atenea-one-agent.service "atenea-one-network@$net_a.service"; do
        active "$unit"
        systemctl is-enabled --quiet "$unit" || fail "$1: $unit no quedó habilitada"
    done
    online /run/atenea-one/status.sock
    online "/run/atenea-one/${net_a: -8}/status.sock"
}

# Transición → retirada: sin enlaces, alias ni nombres anteriores; mismas redes en marcha y B parada.
dpkg -i /tmp/new.deb
retired 'transición → retirada'
inactive "atenea-one-network@$net_b.service"
if systemctl is-enabled --quiet "atenea-one-network@$net_b.service"; then fail 'B quedó habilitada'; fi
# La red parada arranca sin volver a unirse.
atenea-one network --backend system up "$net_b"
active "atenea-one-network@$net_b.service"
online "/run/atenea-one/${net_b: -8}/status.sock"
echo 'Transición → retirada: OK'

# Vuelta a la transición con dpkg -i (Conflicts/Replaces): las tres siguen en marcha.
dpkg -i /transition/atenea.deb
for unit in atenea-one-agent.service "atenea-one-network@$net_a.service" "atenea-one-network@$net_b.service"; do
    active "$unit"
    systemctl is-enabled --quiet "$unit" || fail "$unit no quedó habilitada al volver"
done
online /run/atenea-one/status.sock
online "/run/atenea-one/${net_b: -8}/status.sock"
identity /var/lib/atenea-one | diff /tmp/identity.before - || fail 'cambió la identidad al volver'
echo 'Vuelta a la transición: OK'

# Y otra vez a la retirada.
dpkg -i /tmp/new.deb
retired 'retirada tras volver'
active "atenea-one-network@$net_b.service"
online "/run/atenea-one/${net_b: -8}/status.sock"
echo 'Retirada tras volver a la transición: OK'
