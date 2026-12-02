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
