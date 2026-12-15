#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Funciones comunes de los scripts de compilación móvil. Se carga con `source`.

# Imprime un mensaje con prefijo; va a stderr para no mezclarse con la salida útil.
log() {
  printf '[mobile] %s\n' "$*" >&2
}

# Sale con error si falta una herramienta: `require_tool cargo "instala Rust"`.
require_tool() {
  local name="$1" hint="${2:-}"
  command -v "$name" >/dev/null 2>&1 && return 0
  log "falta '$name'${hint:+: $hint}"
  return 1
}

# --- Mac remoto (compilación de iOS) -------------------------------------------------------------

# El repositorio es público: el alias del Mac nunca se escribe aquí, siempre llega por entorno.
require_mac() {
  [ -n "${ATENEA_ONE_MAC_SSH:-}" ] && return 0
  log "define ATENEA_ONE_MAC_SSH con el alias o usuario@host del Mac (ssh sin contraseña)"
  return 1
}

# Ejecuta un comando en el Mac sin pedir nada: si hace falta una contraseña, falla.
mac() {
  ssh -o BatchMode=yes -o ConnectTimeout=10 "$ATENEA_ONE_MAC_SSH" "$@"
}

# Comprueba lo que la compilación necesita, sin tocar nada del Mac. Un mensaje por causa.
mac_preflight() {
  local free_kb
  mac true >/dev/null 2>&1 || {
    log "Mac no responde por SSH (ATENEA_ONE_MAC_SSH=$ATENEA_ONE_MAC_SSH)"
    return 1
  }
  mac 'command -v xcodebuild >/dev/null 2>&1' || {
    log "falta xcodebuild en el Mac: instala Xcode y acepta su licencia"
    return 1
  }
  mac '. "$HOME/.cargo/env" 2>/dev/null; command -v rustc >/dev/null 2>&1' || {
    log "falta Rust en el Mac (rustup)"
    return 1
  }
  free_kb=$(mac "df -k '$MAC_WORK_PARENT' | awk 'NR==2 {print \$4}'" 2>/dev/null || echo 0)
  [ "${free_kb:-0}" -ge 5242880 ] 2>/dev/null || {
    log "menos de 5 GiB libres en $MAC_WORK_PARENT del Mac"
    return 1
  }
}

# Un único build a la vez: `mkdir` es atómico. Se libera al salir, también ante un error.
with_lock() {
  mac "mkdir '$MAC_LOCK'" 2>/dev/null || {
    log "otra compilación de iOS está en curso (bloqueo $MAC_LOCK en el Mac)"
    return 1
  }
  trap 'mac "rmdir \"$MAC_LOCK\"" >/dev/null 2>&1 || true' EXIT
}

# Copia al Mac solo lo versionado (sin target/, node_modules ni secretos sin rastrear).
sync_tree() {
  mac "rm -rf '$MAC_WORK' && mkdir -p '$MAC_WORK'"
  git ls-files -z | rsync -a --from0 --files-from=- -e 'ssh -o BatchMode=yes -o ConnectTimeout=10' \
    ./ "$ATENEA_ONE_MAC_SSH:$MAC_WORK/"
}
