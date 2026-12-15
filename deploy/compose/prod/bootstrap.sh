#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Solo estación administrativa: la raíz se genera offline y jamás se monta en servicios.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
# Una ATENEA_<X> de 0.1.45 sin su ATENEA_ONE_<X> se ignora y se avisa (ADR-042, versión de retirada).
for v in ${!ATENEA_@}; do
  n=ATENEA_ONE_${v#ATENEA_}
  [[ $v == ATENEA_ONE_* || -n ${!n:-} ]] || echo "aviso: $v se ignora desde la versión de retirada: usa $n" >&2
done
RUNTIME=${ATENEA_ONE_RUNTIME_DIR:-$ROOT/deploy/compose/prod/.runtime}
[[ "$RUNTIME" = /* ]] || { echo 'ATENEA_ONE_RUNTIME_DIR debe ser absoluto' >&2; exit 2; }
[[ ! -e "$RUNTIME" ]] || { echo 'El directorio runtime ya existe; no se sobrescriben claves' >&2; exit 2; }
mkdir -m 700 -p "$RUNTIME"
TOOLS_IMAGE=${TOOLS_IMAGE:-atenea-one/tools:local}
export PANEL_HOST=${PANEL_HOST:-panel.stack.test}
export RELAY_HOST=${RELAY_HOST:-relay.stack.test}
CADDY_IMAGE=caddy:2.10-alpine@sha256:4c6e91c6ed0e2fa03efd5b44747b625fec79bc9cd06ac5235a779726618e530d
# El hash bcrypt lo genera Caddy; la contraseña existe únicamente en el runtime privado.
docker run --rm --user 0 -v "$RUNTIME:/runtime" -v "$ROOT:/src:ro" \
  -e PANEL_HOST -e RELAY_HOST -e ATENEA_ONE_CA_DAYS -e ATENEA_ONE_CERT_DAYS -e ATENEA_ONE_DEX_EMAIL -e ATENEA_ONE_RELAY_NAME \
  atenea-one-panel-lab python3 /src/deploy/compose/prod/bootstrap.py
# Por la entrada estándar, nunca como argumento (visible en /proc/<pid>/cmdline y en `docker inspect`). El fichero no
# acaba en salto de línea y `caddy hash-password` lee una línea completa: se añade y Caddy lo quita antes de cifrar.
HASH=$({ docker run --rm --user 0 -v "$RUNTIME:/runtime:ro" atenea-one-panel-lab cat /runtime/offline/dex-password; echo; } \
  | docker run --rm -i "$CADDY_IMAGE" caddy hash-password)
docker run --rm --user 0 -v "$RUNTIME:/runtime" -e DEX_HASH="$HASH" atenea-one-panel-lab python3 -c 'import os,pathlib; p=pathlib.Path("/runtime/secrets/dex.yaml"); p.chmod(0o600); p.write_text(p.read_text().replace("BCRYPT_RUNTIME",os.environ["DEX_HASH"])); os.chown(p,65532,65532); p.chmod(0o400)'
unset HASH
docker run --rm --user 0 -v "$RUNTIME:/runtime" "$TOOLS_IMAGE" root-init --out /runtime/offline/root.key > "$RUNTIME/config/root.pub"
RELAY_PUB=$(docker run --rm --user 0 -v "$RUNTIME:/runtime:ro" -e ATENEA_ONE_COORD_RELAY_SIGNING_KEY_FILE=/runtime/secrets/relay-signing.hex --entrypoint /usr/local/bin/atenea-one-coordinator "$TOOLS_IMAGE" --print-relay-key)
docker run --rm --user 0 -v "$RUNTIME:/runtime" -v "$ROOT:/src:ro" -e RELAY_PUB="$RELAY_PUB" -e PANEL_HOST -e RELAY_HOST -e ATENEA_ONE_RELAY_NAME atenea-one-panel-lab python3 /src/deploy/compose/prod/bootstrap.py config
for entry in CONTROL_PLANE:control-plane COORDINATOR:coordinator RELAY:relay; do
  variable=${entry%%:*}; service=${entry#*:}
  printf '%s_IMAGE=%s\n' "$variable" "$(docker image inspect "atenea-one/$service:local" --format '{{.Id}}')" >> "$RUNTIME/stack.env"
done
printf 'ATENEA_ONE_RUNTIME_DIR=%s\nPANEL_HOST=%s\nRELAY_HOST=%s\nCADDY_TLS=%s\n' "$RUNTIME" "$PANEL_HOST" "$RELAY_HOST" "${CADDY_TLS:-internal}" >> "$RUNTIME/stack.env"
chmod 600 "$RUNTIME/stack.env"
echo "Bootstrap listo: $RUNTIME/stack.env (CA privada solo laboratorio; raíz en offline/)"
