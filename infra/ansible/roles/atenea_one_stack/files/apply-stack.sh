#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Aplica la distribución ya copiada en el nodo, de principio a fin y sin depender de la sesión SSH que lo lanzó: Ansible lo
# ejecuta como trabajo async. Si esa sesión entra por la red de Atenea y un reinicio la corta (incidente del 2026-12-14,
# docs/operations/v0.1.46.md §6), el nodo termina igual y Ansible espera reconectando.
# Uso: apply-stack.sh DIRECTORIO PLAZO_SALUD PAPEL RECREAR(yes|no)
set -eu
dir=$1
timeout=$2
role=$3
recreate=$4
dc() { docker compose --project-directory "$dir" "$@"; }

existing=$(dc ps --all -q)
if [ "$role" != relay ]; then
    echo 'apply-stack: PostgreSQL y migraciones'
    dc up -d --wait --wait-timeout "$timeout" postgres
    # Migrador efímero con credencial separada.
    dc run --rm --no-deps \
        -v "$dir/secrets/migration-database-url:/run/secrets/migration-database-url:ro" \
        -e ATENEA_ONE_CP_DATABASE_URL_FILE=/run/secrets/migration-database-url \
        -e ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app \
        control-plane --migrate
fi
echo 'apply-stack: arrancando la distribución'
dc up -d --wait --wait-timeout "$timeout"
# copy sustituye cada fichero de forma atómica (inodo nuevo) y los contenedores siguen montando el antiguo; Compose no
# recrea nada si su definición no cambia. Se recrean todos juntos para reunir netns/HAProxy/relay.
if [ -n "$existing" ] && [ "$recreate" = yes ]; then
    echo 'apply-stack: recreando servicios para que vean los ficheros reemplazados'
    dc up -d --force-recreate --wait --wait-timeout "$timeout"
fi
echo 'apply-stack: terminado'
