#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Laboratorio del spike de Android: una red efímera con un solo par (`atenea-testpeer`) en este PC y la
# configuración firmada del "móvil" copiada a la app de depuración instalada en un emulador o dispositivo.
#
#   scripts/mobile/android-lab.sh [DIR]     # deja el par en marcha; Ctrl-C para pararlo
#
# El emulador llega a este PC por 10.0.2.2; con un dispositivo real, define ATENEA_LAB_HOST con la IP de
# este PC en la red del dispositivo. Todo se genera aquí: raíz, emisor y claves son desechables y viven en DIR.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/mobile/lib-mobile.sh
source scripts/mobile/lib-mobile.sh

require_tool adb "instala platform-tools del SDK de Android"
require_tool cargo "instala Rust"
host=${ATENEA_LAB_HOST:-10.0.2.2}
# Fuera de 51820 y 51821: este equipo puede tener agentes reales escuchando ahí.
port=${ATENEA_LAB_PORT:-51931}
net=77777777777777777777777777777777
pkg=one.atenea.spike
dir=${1:-$(mktemp -d)}
mkdir -p "$dir"
chmod 700 "$dir"

cargo build -q -p atenea-cli -p atenea-testpeer --locked
bin=target/debug

"$bin/atenea" root-init --out "$dir/root.key" >"$dir/root.pub"
anchor=$(cat "$dir/root.pub")
"$bin/atenea" issuer-init --root "$dir/root.key" --network-id "$net" --serial 1 --out-dir "$dir/issuer" >/dev/null
"$bin/atenea" device-init --dir "$dir/phone" >"$dir/phone.info"
"$bin/atenea" device-init --dir "$dir/peer" >/dev/null
device_id=$(sed -n 's/^device_id=//p' "$dir/phone.info")

cat >"$dir/spec.toml" <<EOF
network_id = "$net"
device_bundle = "$dir/phone/bundle.bin"
config_version = 1
validity_secs = 3600
mtu = 1280
tunnel_addrs = ["10.77.0.2"]
network_prefixes = ["10.77.0.0/24"]
[[peer]]
bundle = "$dir/peer/bundle.bin"
addrs = ["10.77.0.1"]
endpoints = ["$host:$port"]
routes = []
[[rule]]
src = "any"
dst = "any"
EOF
"$bin/atenea" issue --issuer-key "$dir/issuer/issuer.key" --issuer-cert "$dir/issuer/issuer.cert" \
  --spec "$dir/spec.toml" --out "$dir/config.bin" >/dev/null

# Lo que `start()` no fija por sí mismo (ver MobileConfig): puerto, red, dispositivo y ancla.
cat >"$dir/mobile.toml" <<EOF
listen = "0.0.0.0:51820"
network_id = "$net"
device_id = "$device_id"
trust_anchor = "$anchor"
EOF

# Copia a la app: `run-as` entra en su directorio privado (solo apps de depuración).
adb shell "run-as $pkg mkdir -p files/atenea" || { log "instala antes la app de depuración ($pkg)"; exit 1; }
# Las claves son nuevas en cada ejecución: el estado de la red anterior haría que el motor se niegue.
adb shell am force-stop "$pkg" || true
adb shell "run-as $pkg rm -f files/atenea/state.bin files/atenea/a.sock" || true
for f in phone/noise.key:noise.key phone/identity.key:identity.key config.bin:config.bin mobile.toml:mobile.toml; do
  src=${f%%:*}
  dst=${f##*:}
  adb push "$dir/$src" "/data/local/tmp/atenea-$dst" >/dev/null
  adb shell "run-as $pkg cp /data/local/tmp/atenea-$dst files/atenea/$dst && run-as $pkg chmod 600 files/atenea/$dst && rm /data/local/tmp/atenea-$dst"
done
log "configuración copiada a la app; par de prueba escuchando en 0.0.0.0:$port"
exec "$bin/atenea-testpeer" --device-dir "$dir/peer" --agent-bundle "$dir/phone/bundle.bin" \
  --listen "0.0.0.0:$port" --own-addr 10.77.0.1 --agent-addr 10.77.0.2 \
  --network-id "$net" --count 100 --timeout-secs 3600
