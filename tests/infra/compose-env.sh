#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# ADR-042: en la versión de transición, Compose resuelve igual con las variables de operador antiguas (ATENEA_*) que
# con las nuevas (ATENEA_ONE_*). Solo `docker compose config`: no arranca nada ni necesita imágenes.
set -euo pipefail
cd "$(dirname "$0")/../.."
prod=deploy/compose/prod
files=(-f "$prod/compose.yaml" -f "$prod/observability.yaml" -f "$prod/union-codigo.yaml" -f "$prod/anclas-remotas.yaml"
  -f "$prod/backup.yaml")
digest=sha256:0000000000000000000000000000000000000000000000000000000000000000
common=(PANEL_HOST=panel.example.test RELAY_HOST=relay.example.test CADDY_TLS=internal
  "CONTROL_PLANE_IMAGE=cp@$digest" "COORDINATOR_IMAGE=coord@$digest" "RELAY_IMAGE=relay@$digest")
operator=(RUNTIME_DIR=/opt/runtime BIND_IP=192.0.2.10 PROXY_SUBNET=172.30.90.0/28 PROXY_DYNAMIC_RANGE=172.30.90.8/29
  CADDY_PROXY_IP=172.30.90.2 HAPROXY_PROXY_IP=172.30.90.3 "BACKUP_IMAGE=backup@$digest" SECRETS_DIR=/opt/secrets
  GRAFANA_HOST=grafana.example.test STUN_HOST=stun.example.test)
render() { # $1 = prefijo de las variables de operador
  local vars=("${common[@]}") v
  for v in "${operator[@]}"; do vars+=("$1$v"); done
  env -i PATH="$PATH" HOME="$HOME" "${vars[@]}" docker compose --project-directory "$prod" "${files[@]}" config
  env -i PATH="$PATH" HOME="$HOME" "${vars[@]}" docker compose -f infra/ansible/relay-compose/compose.yaml config
}
old=$(render ATENEA_)
new=$(render ATENEA_ONE_)
[ "$old" = "$new" ] || { diff <(printf '%s\n' "$old") <(printf '%s\n' "$new") >&2; echo 'Compose resuelve distinto con los nombres antiguos y los nuevos' >&2; exit 1; }
grep -q 192.0.2.10 <<<"$new" || { echo 'las variables de operador no llegaron a Compose' >&2; exit 1; }
echo 'compose-env: ok'
