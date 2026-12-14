#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de ADR-034 dentro del contenedor del laboratorio (ver run-e2e.sh): una red con el ajuste de conexiones automáticas
# DESACTIVADO y tres dispositivos aprobados en manual (sin pares). Control plane real + PostgreSQL + Dex + tres agentes
# reales. Comprueba la vista previa, `stale_preview`, la acción, la exclusión conservada, el ajuste de la red intacto,
# la idempotencia y la entrada de auditoría.
set -uo pipefail

LAB=/tmp/lab
TOOLS=$PWD/tests/network-lab/tools.py
CP=$PWD/tests/network-lab/cp.py
export CP_URL=http://192.0.2.254:8080 CP_JAR=$LAB/cp.cookies
FAILS=0
ok()   { echo "  OK   $*"; }
bad()  { echo "  FAIL $*"; FAILS=$((FAILS + 1)); }
check() { local d=$1; shift; if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi; }
expect_eq() { if [ -n "$2" ] && [ "$2" = "$3" ]; then ok "$1 ($2)"; else bad "$1: esperado '$3', obtenido '$2'"; fi; }
api()   { python3 "$CP" api "$@"; }
field() { python3 "$TOOLS" field "$LAB/$1.sock" "$2"; }
section() { echo; echo "== $*"; }
uuid_of() { python3 -c "import uuid,sys;print(uuid.UUID(sys.argv[1]))" "$1"; }

section "Compilación"
cargo build --release --locked -q 2>&1 | tail -3
BIN=$CARGO_TARGET_DIR/release
export PATH=$BIN:$PATH
rm -rf "$LAB"; mkdir -p "$LAB"

section "Infraestructura: PostgreSQL, Dex y control plane"
ADMIN_URL=postgres://postgres:pg@postgres/atenea
for _ in $(seq 1 60); do psql "$ADMIN_URL" -qc 'select 1' >/dev/null 2>&1 && break; sleep 1; done
check "PostgreSQL responde" psql "$ADMIN_URL" -qc 'select 1'
for _ in $(seq 1 60); do python3 -c "import urllib.request;urllib.request.urlopen('http://dex:5556/dex/.well-known/openid-configuration',timeout=2)" 2>/dev/null && break; sleep 1; done
check "Dex responde" python3 -c "import urllib.request;urllib.request.urlopen('http://dex:5556/dex/.well-known/openid-configuration',timeout=2)"

ip link add br0 type bridge && ip link set br0 up && ip addr add 192.0.2.254/24 dev br0
i=0
for n in a b c; do
  i=$((i + 1))
  ip netns add $n
  ip link add va-$n type veth peer name v$n
  ip link set v$n netns $n
  ip link set va-$n master br0 up
  ip -n $n link set lo up
  ip -n $n addr add 192.0.2.$i/24 dev v$n
  ip -n $n link set v$n up
done

psql "$ADMIN_URL" -qc "CREATE ROLE atenea_app LOGIN PASSWORD 'app-pass'" >/dev/null
python3 -c "import secrets;print(secrets.token_hex(32))" > $LAB/issuer.key; chmod 600 $LAB/issuer.key
export ATENEA_ONE_CP_PUBLIC_URL=$CP_URL
export ATENEA_ONE_CP_OIDC_ISSUER=http://dex:5556/dex
export ATENEA_ONE_CP_OIDC_CLIENT_ID=atenea-one-control-plane
export ATENEA_ONE_CP_OIDC_CLIENT_SECRET=dev-only-secret-not-for-production
export ATENEA_ONE_CP_OIDC_REDIRECT_URL=$CP_URL/auth/callback
export ATENEA_ONE_CP_ISSUER_KEY_FILE=$LAB/issuer.key
export ATENEA_ONE_CP_CONFIG_VALIDITY_SECS=40
export ATENEA_ONE_CP_DEV_INSECURE_COOKIES=true
export ATENEA_ONE_CP_LISTEN=0.0.0.0:8080
ATENEA_ONE_CP_DATABASE_URL=$ADMIN_URL ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app atenea-one-control-plane --migrate > $LAB/migrate.log 2>&1
check "migraciones aplicadas con el rol de aplicación limitado" test $? -eq 0
export ATENEA_ONE_CP_DATABASE_URL=postgres://atenea_app:app-pass@postgres/atenea
atenea-one-control-plane > $LAB/cp.log 2>&1 & CPPID=$!
for _ in $(seq 1 30); do python3 -c "import urllib.request;urllib.request.urlopen('$CP_URL/healthz',timeout=2)" 2>/dev/null && break; sleep 1; done
check "control plane en /healthz" python3 -c "import urllib.request;urllib.request.urlopen('$CP_URL/healthz',timeout=2)"

section "Red nueva: conexiones automáticas por defecto y ninguna política"
python3 "$CP" login admin@example.test password > $LAB/login.txt 2>&1
expect_eq "inicio de sesión OIDC completado" "$(cat $LAB/login.txt)" admin@example.test
[ "$(cat $LAB/login.txt)" = admin@example.test ] || { tail -20 $LAB/cp.log; exit 1; }
ORG=$(api POST /api/v1/orgs --json '{"name":"lab"}' --field id)
atenea-one root-init --out $LAB/root.key > $LAB/root.pub
ROOT_PUB=$(cat $LAB/root.pub)
NETID=$(api POST /api/v1/orgs/$ORG/networks --json "{\"name\":\"lab-auto\",\"ipv4_cidr\":\"10.78.0.0/24\",\"ipv6_cidr\":\"fd78::/64\",\"root_anchor\":\"$ROOT_PUB\"}" --field id)
[ -n "$NETID" ] && ok "red creada ($NETID)" || { bad "no se creó la red"; exit 1; }
expect_eq "la red nueva nace con conexiones automáticas" "$(api GET /api/v1/networks/$NETID --field auto_connect)" true
NETHEX=${NETID//-/}
atenea-one issuer-cert --root $LAB/root.key --issuer-key $LAB/issuer.key --network-id $NETHEX --serial 1 --valid-days 30 --out $LAB/issuer.cert
check "certificado de emisor subido" api PUT /api/v1/networks/$NETID/issuer-cert --file $LAB/issuer.cert

enroll() {  # enroll <ns>: claves, token, alta y aprobación; deja el id en DEV_<NS>
  local n=$1
  atenea-one device-init --dir $LAB/$n > $LAB/$n.info
  api POST /api/v1/networks/$NETID/enrollment-tokens --json '{"ttl_secs":600}' > $LAB/$n.token.json
  python3 -c "import json;print(json.dumps(json.load(open('$LAB/$n.token.json'))['join']))" > $LAB/$n.join.json
  atenea-one enroll --url $CP_URL --token "$(python3 -c "import json;print(json.load(open('$LAB/$n.token.json'))['token'])")" --dir $LAB/$n --name host-$n --insecure-http > $LAB/$n.enroll.txt 2>&1
  local id; id=$(uuid_of "$(sed -n 's/^device_id=//p' $LAB/$n.info)")
  api POST /api/v1/networks/$NETID/devices/$id/approve > /dev/null && ok "$n aprobado" || bad "no se aprobó $n"
  api PATCH /api/v1/networks/$NETID/devices/$id --json "{\"endpoints\":[\"192.0.2.$2:51820\"]}" >/dev/null
  eval "DEV_$(echo $n | tr a-z A-Z)=$id"
}
start_agent() {
  local n=$1
  atenea-one agent-config --join "$(cat $LAB/$n.join.json)" --dir $LAB/$n --out $LAB/$n.toml --state-dir $LAB/$n.state --config-file $LAB/$n.cfg --ipc-socket $LAB/$n.sock --insecure-http > /dev/null
  echo "interval_secs = 10" >> $LAB/$n.toml
  ip netns exec $n atenea-one up --config $LAB/$n.toml --log $LAB/$n.log > /dev/null && ok "agente $n arrancado" || { bad "arranque de $n"; cat $LAB/$n.log; }
  for _ in $(seq 1 30); do [ "$(field $n config.lease_active)" = true ] && break; sleep 1; done
  expect_eq "$n obtuvo una configuración vigente" "$(field $n config.lease_active)" true
  eval "IP_$(echo $n | tr a-z A-Z)=$(ip -n $n -4 -o addr show dev atenea-one0 | python3 -c "import sys,re;print(re.search(r'inet (\S+?)/',sys.stdin.read()).group(1))")"
}
reaches() { for _ in $(seq 1 25); do ip netns exec "$1" ping -c 1 -W 2 "$2" >/dev/null 2>&1 && return 0; done; return 1; }
unreachable() { for _ in $(seq 1 3); do ip netns exec "$1" ping -c 2 -W 2 "$2" >/dev/null 2>&1 && return 1; done; return 0; }
peers_of() { atenea-one status --socket "$LAB/$1.sock" | python3 -c "import json,sys;print(len(json.load(sys.stdin)['peers']))"; }
wait_peers() { for _ in $(seq 1 40); do [ "$(peers_of $1)" = "$2" ] && return 0; sleep 1; done; return 1; }
npol() { api GET /api/v1/networks/$NETID/policies | python3 -c "import json,sys;print(len(json.load(sys.stdin)))"; }

section "A y B con el ajuste activo y una exclusión A–B; C aprobado después con el ajuste desactivado"
enroll a 1; enroll b 2
api DELETE /api/v1/networks/$NETID/devices/$DEV_A/auto-peers/$DEV_B >/dev/null && ok "exclusión A–B registrada" || bad "no se registró la exclusión A–B"
api PATCH /api/v1/networks/$NETID --json '{"auto_connect":false}' >/dev/null
expect_eq "ajuste de la red desactivado" "$(api GET /api/v1/networks/$NETID --field auto_connect)" false
enroll c 3
start_agent a; start_agent b; start_agent c
expect_eq "sin políticas" "$(npol)" 0
check "A no alcanza a B antes de la acción" unreachable a $IP_B
check "C no alcanza a A antes de la acción" unreachable c $IP_A
check "C no alcanza a B antes de la acción" unreachable c $IP_B
expect_eq "C sin pares" "$(peers_of c)" 0

section "Vista previa (no escribe)"
PRE=$(api GET /api/v1/networks/$NETID/connect-approved)
echo "       $PRE"
pf() { python3 -c "import json,sys;v=json.loads(sys.argv[1]);print(json.dumps(v[sys.argv[2]]).strip('\"'))" "$1" "$2"; }
expect_eq "aprobados" "$(pf "$PRE" approved)" 3
expect_eq "aprobados en manual (solo C)" "$(pf "$PRE" manual_approved)" 1
expect_eq "parejas nuevas" "$(pf "$PRE" pairs_new)" 2
expect_eq "parejas totales" "$(pf "$PRE" pairs_total)" 2
expect_eq "excepciones conservadas" "$(pf "$PRE" exceptions_kept)" 1
expect_eq "applied=false" "$(pf "$PRE" applied)" false
check "la vista previa no cambió nada: C no alcanza a A" unreachable c $IP_A

section "Confirmación obsoleta"
OUT=$(api POST /api/v1/networks/$NETID/connect-approved --json '{"approved":2}' 2>&1); echo "       $OUT"
case "$OUT" in *409*stale_preview*) ok "409 stale_preview con approved=2";; *) bad "no se rechazó la confirmación obsoleta";; esac
check "sigue sin haber conexión C–A" unreachable c $IP_A

section "Acción: conectar los aprobados actuales"
RES=$(api POST /api/v1/networks/$NETID/connect-approved --json '{"approved":3}'); echo "       $RES"
expect_eq "applied=true" "$(pf "$RES" applied)" true
expect_eq "parejas nuevas" "$(pf "$RES" pairs_new)" 2
check "A alcanza a C" reaches a $IP_C
check "C alcanza a A" reaches c $IP_A
check "B alcanza a C" reaches b $IP_C
check "C alcanza a B" reaches c $IP_B
check "A no alcanza a B (la exclusión se conserva)" unreachable a $IP_B
check "B no alcanza a A (la exclusión se conserva)" unreachable b $IP_A
expect_eq "el ajuste de la red sigue desactivado" "$(api GET /api/v1/networks/$NETID --field auto_connect)" false
expect_eq "sigue sin haber políticas" "$(npol)" 0

section "Idempotencia y auditoría"
RES2=$(api POST /api/v1/networks/$NETID/connect-approved --json '{"approved":3}')
expect_eq "repetirla: cero parejas nuevas" "$(pf "$RES2" pairs_new)" 0
AUD=$(api GET /api/v1/networks/$NETID/audit)
N=$(python3 -c "import json,sys;v=json.loads(sys.argv[1]);v=v.get('items',v) if isinstance(v,dict) else v;print(sum(1 for e in v if e.get('action')=='network.connect_approved'))" "$AUD")
expect_eq "una sola entrada network.connect_approved (la repetición no audita)" "$N" 1
case "$AUD" in *auto_connect_on_approval*) ok "la entrada guarda los valores anteriores";; *) bad "la auditoría no guarda los valores anteriores";; esac

section "Limpieza"
for n in a b c; do atenea-one down --socket $LAB/$n.sock >/dev/null 2>&1; done; sleep 1
kill $CPPID 2>/dev/null
echo
if [ $FAILS -eq 0 ]; then echo "E2E ADR-034: TODO OK"; else echo "E2E ADR-034: $FAILS fallo(s)"; fi
exit $FAILS
