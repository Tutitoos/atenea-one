#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Laboratorio del spike de iOS: igual que android-lab.sh, pero la configuración del "móvil" se deja en
# `apps/ios/SpikeConfig/` (ignorada por git), de donde `ios-build.sh --scheme` la mete en la app.
#
#   ATENEA_LAB_HOST=<IP de este PC en la red del iPhone> scripts/mobile/ios-lab.sh [DIR]
#
# Orden: este script (genera la config) -> ios-build.sh --scheme AteneaSpike -> instalar -> encender el
# interruptor. La config vale una hora desde que se genera: si pasa, vuelve a empezar por este script.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/mobile/lib-mobile.sh
source scripts/mobile/lib-mobile.sh
# shellcheck source=scripts/mobile/lab-lib.sh
source scripts/mobile/lab-lib.sh

require_tool cargo "instala Rust"
: "${ATENEA_LAB_HOST:?define ATENEA_LAB_HOST con la IP de este PC en la red del iPhone}"
port=${ATENEA_LAB_PORT:-51931}
dir=${1:-$(mktemp -d)}
out=apps/ios/SpikeConfig

lab_generate "$dir" "$ATENEA_LAB_HOST" "$port"

rm -rf "$out"
mkdir -p "$out"
chmod 700 "$out"
for f in phone/noise.key phone/identity.key config.bin mobile.toml; do
  cp "$dir/$f" "$out/$(basename "$f")"
  chmod 600 "$out/$(basename "$f")"
done
log "configuración en $out; par de prueba escuchando en 0.0.0.0:$port (abre el UDP $port en el cortafuegos)"
lab_peer "$dir" "$port"
