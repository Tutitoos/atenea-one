#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Aplica la distribución ya copiada en el nodo, de principio a fin y sin depender de la sesión SSH que lo lanzó: Ansible lo
# ejecuta como trabajo async. Si esa sesión entra por la red de Atenea, retirar el proyecto anterior la corta (incidente
# del 2026-12-14, docs/operations/v0.1.46.md §6); el nodo termina igual y Ansible espera reconectando.
# Uso: apply-stack.sh DIRECTORIO PLAZO_SALUD PAPEL RECREAR(yes|no)
set -eu
dir=$1
timeout=$2
role=$3
recreate=$4
dc() { docker compose --project-directory "$dir" "$@"; }

# ADR-042: los contenedores y redes del proyecto con el otro nombre ocupan los mismos puertos y la misma subred; se
# retiran con `down` (sin -v: los volúmenes tienen nombre fijo y se conservan). Igual que tasks/retire-projects.yml.
name=$(dc config --format json | python3 -c 'import json, sys; print(json.load(sys.stdin)["name"])')
others=$(docker compose ls --all --format json | python3 -c '
import json, sys
known = {"atenea", "atenea-one", "atenea-relay", "atenea-one-relay"}
print(" ".join(p["Name"] for p in json.load(sys.stdin) if p["Name"] in known and p["Name"] != sys.argv[1]))' "$name")
for project in $others; do
    echo "apply-stack: retirando el proyecto $project"
    docker compose --project-name "$project" down
done

existing=$(dc ps --all -q)
if [ "$role" != relay ]; then
    echo 'apply-stack: PostgreSQL y migraciones'
    dc up -d --wait --wait-timeout "$timeout" postgres
    # Migrador efímero con credencial separada. Los dos nombres: la imagen anterior solo lee ATENEA_* (ADR-042).
    dc run --rm --no-deps \
        -v "$dir/secrets/migration-database-url:/run/secrets/migration-database-url:ro" \
        -e ATENEA_ONE_CP_DATABASE_URL_FILE=/run/secrets/migration-database-url \
        -e ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app \
        -e ATENEA_CP_DATABASE_URL_FILE=/run/secrets/migration-database-url \
        -e ATENEA_CP_APPLICATION_ROLE=atenea_app \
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
