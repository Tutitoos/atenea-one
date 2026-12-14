#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# packaging/deb/retire-names (ADR-042) sobre una raíz temporal: sin systemd, sin root y sin tocar el equipo.
set -euo pipefail
cd "$(dirname "$0")/../.."
retire=$PWD/packaging/deb/retire-names
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FALLO: $*" >&2; exit 1; }
a=00112233-4455-6677-8899-aabb00000001
b=00112233-4455-6677-8899-aabb00000002
# agent.toml tal como lo deja la transición: estado ya en atenea-one, sockets todavía por /run/atenea.
agent() {
    printf 'interface = "atenea1"\nipc_socket = "/run/atenea/%s/control.sock"\nstatus_socket = "/run/atenea/%s/status.sock"\n' "${1: -8}" "${1: -8}"
    printf 'noise_key_file = "%s/noise.key"\nconfig_file = "/etc/atenea/otra.bin"\n' "$2"
}
snapshot() { (cd "$1" && find . -print0 | sort -z | xargs -0 stat -c '%n %a %s %F'); }

# Raíz de la transición: enlaces, dropins y habilitación anteriores, y una red unida con --root fuera de /var/lib.
n=$work/n
units=$n/etc/systemd/system
mkdir -p "$n/etc/atenea-one" "$n/var/lib/atenea-one/networks/$a/device" "$n/run/atenea-one" "$n/srv/redes/$b/device" \
    "$units/multi-user.target.wants" "$units/atenea-network@$a.service.d" "$units/atenea-one-network@$b.service.d"
ln -s atenea-one "$n/etc/atenea"
ln -s atenea-one "$n/var/lib/atenea"
ln -s /run/atenea-one "$n/run/atenea"
agent "$a" "/var/lib/atenea/networks/$a/device" > "$n/var/lib/atenea-one/networks/$a/device/agent.toml"
chmod 0640 "$n/var/lib/atenea-one/networks/$a/device/agent.toml"
agent "$b" "/srv/redes/$b/device" > "$n/srv/redes/$b/device/agent.toml"
printf 'ipc_socket = "/run/atenea/control.sock"\n' > "$n/etc/atenea-one/agent.toml"
printf '[Unit]\nConditionPathExists=\nConditionPathExists="/srv/redes/%s/device/agent.toml"\n' "$b" > "$units/atenea-one-network@$b.service.d/paths.conf"
printf '[Service]\nExecStart=\n' > "$units/atenea-network@$a.service.d/paths.conf"
ln -s /usr/lib/systemd/system/atenea-network@.service "$units/multi-user.target.wants/atenea-network@$a.service"
ln -s /usr/lib/systemd/system/atenea-one-network@.service "$units/multi-user.target.wants/atenea-one-network@$a.service"

"$retire" --root "$n"
for path in etc/atenea var/lib/atenea run/atenea "etc/systemd/system/atenea-network@$a.service.d" \
    "etc/systemd/system/multi-user.target.wants/atenea-network@$a.service"; do
    if [ -e "$n/$path" ] || [ -L "$n/$path" ]; then fail "queda /$path"; fi
done
[ -L "$units/multi-user.target.wants/atenea-one-network@$a.service" ] || fail 'se borró la habilitación nueva'
[ -f "$units/atenea-one-network@$b.service.d/paths.conf" ] || fail 'se borró el dropin nuevo'
for config in "$n/var/lib/atenea-one/networks/$a/device/agent.toml" "$n/srv/redes/$b/device/agent.toml" "$n/etc/atenea-one/agent.toml"; do
    if grep -E '"/(etc|var/lib|run)/atenea/' "$config"; then fail "rutas antiguas en $config"; fi
done
grep -qx "ipc_socket = \"/run/atenea-one/${a: -8}/control.sock\"" "$n/var/lib/atenea-one/networks/$a/device/agent.toml" || fail 'socket no reescrito'
grep -qx "noise_key_file = \"/var/lib/atenea-one/networks/$a/device/noise.key\"" "$n/var/lib/atenea-one/networks/$a/device/agent.toml" || fail 'estado no reescrito'
grep -qx 'config_file = "/etc/atenea-one/otra.bin"' "$n/srv/redes/$b/device/agent.toml" || fail 'la red con --root no se reescribió'
grep -qx 'interface = "atenea1"' "$n/var/lib/atenea-one/networks/$a/device/agent.toml" || fail 'cambió el nombre de la interfaz'
[ "$(stat -c %a "$n/var/lib/atenea-one/networks/$a/device/agent.toml")" = 640 ] || fail 'cambió el modo del agent.toml'
snapshot "$n" > "$work/once"
"$retire" --root "$n"
snapshot "$n" | diff "$work/once" - || fail 'repetirlo cambió algo'
echo 'retire-names: transición retirada y repetible: OK'

# Raíz de la 0.1.45: estado real en la ruta antigua. Se rechaza sin tocar nada.
o=$work/o
mkdir -p "$o/var/lib/atenea/networks/$a/device" "$o/etc/atenea"
agent "$a" "/var/lib/atenea/networks/$a/device" > "$o/var/lib/atenea/networks/$a/device/agent.toml"
snapshot "$o" > "$work/before"
if "$retire" --root "$o" 2> "$work/err"; then fail 'aceptó el estado de 0.1.45'; fi
grep -q 'no migra desde la 0.1.45' "$work/err" || fail 'falta el mensaje de rechazo'
snapshot "$o" | diff "$work/before" - || fail 'el rechazo cambió algo'
# Una ruta antigua vacía (un purge a medias) no es estado: se quita.
rmdir "$o/etc/atenea"
rm -r "$o/var/lib/atenea"
mkdir "$o/var/lib/atenea"
"$retire" --root "$o"
[ ! -e "$o/var/lib/atenea" ] || fail 'queda el directorio antiguo vacío'
if "$retire" --root "$o" extra 2>/dev/null; then fail 'aceptó argumentos de más'; fi
echo 'retire-names: 0.1.45 rechazada sin cambios: OK'
