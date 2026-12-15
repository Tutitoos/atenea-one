#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# ADR-042, versión de retirada: Compose lee solo ATENEA_ONE_*. Las ATENEA_* de 0.1.45 se ignoran: solas no resuelven (falta
# la obligatoria ATENEA_ONE_RUNTIME_DIR) y junto a las nuevas no cambian nada. Solo `docker compose config`: no arranca nada.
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
# Valores distintos de los de operador: si Compose los leyera, la resolución cambiaría.
stale=(ATENEA_RUNTIME_DIR=/opt/ignorada ATENEA_BIND_IP=198.51.100.99 ATENEA_PROXY_SUBNET=198.51.100.0/28)
render() { # $1 = prefijo de las variables de operador; el resto son variables extra
  local prefix=$1 v
  shift
  local vars=("${common[@]}" "$@")
  for v in "${operator[@]}"; do vars+=("$prefix$v"); done
  env -i PATH="$PATH" HOME="$HOME" "${vars[@]}" docker compose --project-directory "$prod" "${files[@]}" config
  env -i PATH="$PATH" HOME="$HOME" "${vars[@]}" docker compose -f infra/ansible/relay-compose/compose.yaml config
}
new=$(render ATENEA_ONE_)
grep -q 192.0.2.10 <<<"$new" || { echo 'las variables de operador no llegaron a Compose' >&2; exit 1; }
[ "$(render ATENEA_ONE_ "${stale[@]}")" = "$new" ] || { echo 'las variables ATENEA_* antiguas cambian la resolución de Compose' >&2; exit 1; }
if env -i PATH="$PATH" HOME="$HOME" "${common[@]}" "${stale[@]}" docker compose --project-directory "$prod" "${files[@]}" config >/dev/null 2>&1; then
  echo 'Compose resuelve solo con las variables ATENEA_* antiguas' >&2
  exit 1
fi
# El proyecto pasa a atenea-one, pero los volúmenes conservan el nombre que les dio 0.1.45 (proyecto atenea): con otro
# nombre, Compose crearía volúmenes vacíos y la pila arrancaría sin base de datos.
names() { # $@ = ficheros
  local vars=("${common[@]}") v
  for v in "${operator[@]}"; do vars+=("ATENEA_ONE_$v"); done
  env -i PATH="$PATH" HOME="$HOME" "${vars[@]}" docker compose --project-directory "$prod" "$@" config --format json |
    python3 -c 'import json, sys; c = json.load(sys.stdin); print(c["name"], *sorted(v["name"] for v in c.get("volumes", {}).values()))'
}
want='atenea-one atenea_alloy-data atenea_atenea-state atenea_caddy-data atenea_grafana-data atenea_loki-data atenea_pg-socket atenea_pgbackrest-repo atenea_pgdata atenea_prometheus-data'
got=$(names "${files[@]}")
[ "$got" = "$want" ] || { echo "volúmenes distintos de 0.1.45: $got" >&2; exit 1; }
got=$(names -f infra/ansible/relay-compose/compose.yaml)
[ "$got" = atenea-one-relay ] || { echo "proyecto del relay: $got" >&2; exit 1; }
# bootstrap.sh avisa de la variable antigua antes de tocar nada. Su copia en un directorio temporal, con un runtime ya
# existente, se detiene con código 2 sin efectos; la variable nueva no se define, porque entonces no hay aviso.
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/deploy/compose/prod/.runtime"
cp "$prod/bootstrap.sh" "$t/deploy/compose/prod/"
rc=0
aviso=$(env -i PATH="$PATH" HOME="$HOME" ATENEA_RUNTIME_DIR=/opt/ignorada bash "$t/deploy/compose/prod/bootstrap.sh" 2>&1) || rc=$?
[ "$rc" = 2 ] || { echo "bootstrap.sh debía detenerse con código 2 y salió con $rc" >&2; exit 1; }
grep -qxF 'aviso: ATENEA_RUNTIME_DIR se ignora desde la versión de retirada: usa ATENEA_ONE_RUNTIME_DIR' <<<"$aviso" \
  || { echo "falta el aviso de ATENEA_RUNTIME_DIR: $aviso" >&2; exit 1; }
echo 'compose-env: ok'
