#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# packaging/deb/migrate-names (ADR-042) sobre una raíz temporal: sin systemd, sin root y sin tocar el equipo.
set -euo pipefail
cd "$(dirname "$0")/../.."
migrate=$PWD/packaging/deb/migrate-names
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FALLO: $*" >&2; exit 1; }
a=00112233-4455-6677-8899-aabb00000001
b=00112233-4455-6677-8899-aabb00000002

# Dropin de red tal como lo escribe la CLI: $1 id, $2 nombre (atenea|atenea-one).
dropin() {
    cat <<EOF
[Unit]
ConditionPathExists=
ConditionPathExists="/var/lib/$2/networks/$1/device/agent.toml"
[Service]
ReadWritePaths="/var/lib/$2/networks/$1/device"
RuntimeDirectory=
RuntimeDirectory=$2/${1: -8}
RuntimeDirectoryPreserve=no
ExecStart=
ExecStart=/usr/lib/$2/network-agent run $1 "/var/lib/$2/networks/$1/device/agent.toml"
EOF
}
# agent.toml de una red: $1 id, $2 nombre del estado. Los sockets siguen en /run/atenea (enlace en la transición).
agent() {
    cat <<EOF
interface = "atenea1"
ipc_socket = "/run/atenea/${1: -8}/control.sock"
noise_key_file = "/var/lib/$2/networks/$1/device/noise.key"
state_dir = '/var/lib/$2/networks/$1/device/state'
EOF
}
# Instalación sintética de 0.1.45: heredada y dos redes, A habilitada y B no.
old_install() {
    local r=$1 id
    mkdir -p "$r/etc/atenea" "$r/etc/systemd/system/multi-user.target.wants" "$r/var/lib/atenea/device"
    printf 'root:x:0:\natenea:x:998:lector\n' > "$r/etc/group"
    printf 'root:*::\natenea:!::lector\n' > "$r/etc/gshadow"
    printf 'interface = "atenea0"\nstate_dir = "/var/lib/atenea/state"\nconfig_file = "/var/lib/atenea"\nother = "/var/lib/ateneas/x"\n' > "$r/etc/atenea/agent.toml"
    printf 'clave' > "$r/var/lib/atenea/device/noise.key"
    for id in "$a" "$b"; do
        mkdir -p "$r/var/lib/atenea/networks/$id/device" "$r/etc/systemd/system/atenea-network@$id.service.d"
        agent "$id" atenea > "$r/var/lib/atenea/networks/$id/device/agent.toml"
        chmod 0600 "$r/var/lib/atenea/networks/$id/device/agent.toml"
        printf '{"network_id":"%s"}' "$id" > "$r/var/lib/atenea/networks/$id/network.json"
        dropin "$id" atenea > "$r/etc/systemd/system/atenea-network@$id.service.d/paths.conf"
    done
    ln -s "/usr/lib/systemd/system/atenea-network@.service" "$r/etc/systemd/system/multi-user.target.wants/atenea-network@$a.service"
    ln -s /usr/lib/systemd/system/atenea-agent.service "$r/etc/systemd/system/multi-user.target.wants/atenea-agent.service"
}
snapshot() { (cd "$1" && find . -printf '%p %y %l %m\n' | sort && find . -type f ! -name gshadow -exec sha256sum {} + | sort); }

# 1. Migración completa.
r=$work/completa
old_install "$r"
"$migrate" --root "$r"
[ "$(readlink "$r/etc/atenea")" = atenea-one ] || fail 'falta el enlace /etc/atenea'
[ "$(readlink "$r/var/lib/atenea")" = atenea-one ] || fail 'falta el enlace /var/lib/atenea'
[ "$(cat "$r/var/lib/atenea-one/device/noise.key")" = clave ] || fail 'el estado no se movió'
diff <(printf 'interface = "atenea0"\nstate_dir = "/var/lib/atenea-one/state"\nconfig_file = "/var/lib/atenea-one"\nother = "/var/lib/ateneas/x"\n') "$r/etc/atenea-one/agent.toml" || fail 'agent.toml principal mal reescrito'
for id in "$a" "$b"; do
    diff <(agent "$id" atenea-one) "$r/var/lib/atenea-one/networks/$id/device/agent.toml" || fail "agent.toml de $id mal reescrito"
    [ "$(stat -c %a "$r/var/lib/atenea-one/networks/$id/device/agent.toml")" = 600 ] || fail 'agent.toml perdió su modo'
    diff <(dropin "$id" atenea-one) "$r/etc/systemd/system/atenea-one-network@$id.service.d/paths.conf" || fail "dropin de $id mal traducido"
    diff <(dropin "$id" atenea) "$r/etc/systemd/system/atenea-network@$id.service.d/paths.conf" || fail 'el dropin antiguo cambió (lo usa 0.1.45 al volver)'
done
wants=$r/etc/systemd/system/multi-user.target.wants
[ "$(readlink "$wants/atenea-one-network@$a.service")" = "/usr/lib/systemd/system/atenea-one-network@.service" ] || fail 'A no quedó habilitada'
[ "$(readlink "$wants/atenea-one-agent.service")" = /usr/lib/systemd/system/atenea-one-agent.service ] || fail 'la heredada no quedó habilitada'
[ ! -e "$wants/atenea-one-network@$b.service" ] || fail 'B quedó habilitada'
[ -z "$(find "$wants" -name 'atenea-network@*' -o -name atenea-agent.service)" ] || fail 'quedan habilitaciones antiguas'
grep -qx 'atenea-one:x:998:lector' "$r/etc/group" || fail 'el grupo no se renombró conservando GID y miembros'
! grep -q '^atenea:' "$r/etc/group" || fail 'queda el grupo atenea'
done_state=$(snapshot "$r")

# 2. Repetir no cambia nada.
"$migrate" --root "$r"
[ "$(snapshot "$r")" = "$done_state" ] || fail 'la segunda ejecución cambió algo'

# 3. Cortada tras mover /etc/atenea y antes de enlazarlo: repetir la completa igual que la de una vez.
r=$work/cortada
old_install "$r"
mv -T "$r/etc/atenea" "$r/etc/atenea-one"
"$migrate" --root "$r"
[ "$(snapshot "$r")" = "$done_state" ] || fail 'la migración cortada no terminó igual'

# 4. Tras volver a 0.1.45 (prerm): /var/lib/atenea real y /var/lib/atenea-one enlace; repetir deja lo mismo.
r=$work/vuelta
cp -a "$work/completa" "$r"
rm "$r/var/lib/atenea"
mv -T "$r/var/lib/atenea-one" "$r/var/lib/atenea"
ln -s atenea "$r/var/lib/atenea-one"
"$migrate" --root "$r"
[ "$(snapshot "$r")" = "$done_state" ] || fail 'tras volver atrás no se migró igual'

# 5. Estado real en las dos rutas: código 1 y nada cambia.
r=$work/doble
old_install "$r"
mkdir -p "$r/var/lib/atenea-one/device"
printf 'otra' > "$r/var/lib/atenea-one/device/noise.key"
before=$(snapshot "$r")
code=0
"$migrate" --root "$r" 2> "$work/doble.err" || code=$?
[ "$code" = 1 ] || fail "código $code con estado en las dos rutas"
grep -qF '/var/lib/atenea y en /var/lib/atenea-one' "$work/doble.err" || fail 'el mensaje no nombra las dos rutas'
[ "$(snapshot "$r")" = "$before" ] || fail 'con estado doble cambió algo'

# 5b. Directorio antiguo vacío (equipo sin configuración): pasa a la ruta nueva y deja el enlace, como el que tiene estado.
r=$work/vacio
mkdir -p "$r/etc/atenea" "$r/var/lib/atenea"
chmod 750 "$r/etc/atenea"
"$migrate" --root "$r"
for dir in etc var/lib; do
    [ "$(readlink "$r/$dir/atenea")" = atenea-one ] || fail "vacío: falta el enlace /$dir/atenea"
    [ -d "$r/$dir/atenea-one" ] && [ ! -L "$r/$dir/atenea-one" ] || fail "vacío: /$dir/atenea-one no es un directorio"
done
[ "$(stat -c %a "$r/etc/atenea-one")" = 750 ] || fail 'vacío: el directorio perdió su modo'
before=$(snapshot "$r")
"$migrate" --root "$r"
[ "$(snapshot "$r")" = "$before" ] || fail 'vacío: la segunda ejecución cambió algo'

# 6. Instalación nueva (nada que migrar) y argumentos inválidos.
mkdir -p "$work/nueva/etc"
"$migrate" --root "$work/nueva"
[ -z "$(find "$work/nueva" -mindepth 2)" ] || fail 'una instalación nueva no debe crear nada'
code=0
"$migrate" --raiz x 2>/dev/null || code=$?
[ "$code" = 2 ] || fail 'argumentos inválidos aceptados'
echo 'migrate-names: migración, repetición, corte y estado doble: OK'
