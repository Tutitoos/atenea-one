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
# shellcheck source=scripts/mobile/lab-lib.sh
source scripts/mobile/lab-lib.sh

require_tool adb "instala platform-tools del SDK de Android"
require_tool cargo "instala Rust"
host=${ATENEA_LAB_HOST:-10.0.2.2}
# Fuera de 51820 y 51821: este equipo puede tener agentes reales escuchando ahí.
port=${ATENEA_LAB_PORT:-51931}
pkg=one.atenea.spike
dir=${1:-$(mktemp -d)}

lab_generate "$dir" "$host" "$port"

# Copia a la app: `run-as` entra en su directorio privado (solo apps de depuración).
adb shell "run-as $pkg mkdir -p files/atenea" || { log "instala antes la app de depuración ($pkg)"; exit 1; }
# Las claves son nuevas en cada ejecución: el estado de la red anterior haría que el motor se niegue.
adb shell am force-stop "$pkg" || true
adb shell "run-as $pkg rm -f files/atenea/state.bin files/atenea/a.sock" || true
for f in phone/noise.key:noise.key phone/identity.key:identity.key config.bin:config.bin mobile.toml:mobile.toml; do
  src=${f%%:*}
  dst=${f##*:}
  adb push "$dir/$src" "/data/local/tmp/atenea-$dst" >/dev/null
  # El borrado va aparte del `&&`: un fallo de `run-as` no debe dejar la clave en /data/local/tmp.
  adb shell "run-as $pkg cp /data/local/tmp/atenea-$dst files/atenea/$dst && run-as $pkg chmod 600 files/atenea/$dst" && copied=1 || copied=0
  adb shell "rm -f /data/local/tmp/atenea-$dst"
  [ "$copied" = 1 ] || { log "no se pudo copiar $dst a la app"; exit 1; }
done
log "configuración copiada a la app; par de prueba escuchando en 0.0.0.0:$port"
lab_peer "$dir" "$port"
