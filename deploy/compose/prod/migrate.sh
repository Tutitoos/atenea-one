#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Ejecutar antes de arrancar/reemplazar control-plane, nunca con el rol de aplicación.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ENV_FILE=${1:?Uso: migrate.sh /ruta/stack.env}
set -a
source "$ENV_FILE"
set +a
# Con COMPOSE_FILE (overlays del operador o de un laboratorio) se usan esos ficheros; si no, el de producción.
files=(-f "$HERE/compose.yaml")
[[ -z ${COMPOSE_FILE:-} ]] || files=()
docker compose --env-file "$ENV_FILE" "${files[@]}" run --rm --no-deps \
  -v "${ATENEA_ONE_RUNTIME_DIR:-$ATENEA_RUNTIME_DIR}/secrets/migration-database-url:/run/secrets/migration-database-url:ro" \
  -e ATENEA_ONE_CP_DATABASE_URL_FILE=/run/secrets/migration-database-url -e ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app \
  -e ATENEA_CP_DATABASE_URL_FILE=/run/secrets/migration-database-url -e ATENEA_CP_APPLICATION_ROLE=atenea_app \
  control-plane --migrate # los dos nombres: la imagen anterior solo lee ATENEA_* (ADR-042)
