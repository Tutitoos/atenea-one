#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de la fase 4 del móvil (ADR-036) dentro del contenedor del laboratorio (ver run-e2e.sh): el núcleo móvil
# (`atenea-one-mobile`, el mismo código que van a usar las apps) se une a una red con control plane real, se aprueba
# desde el panel de laboratorio, levanta el túnel por canales (sin TUN del sistema) y hace ping a un agente real.
# Al final imprime el JSON del núcleo como `FIXTURE <nombre> <json>` para validarlo con los esquemas de la SPA.
# La URL del código es http://127.0.0.1 (el código real exige https; el núcleo móvil solo admite http en loopback).
set -uo pipefail

LAB=/tmp/lab
OUT=$LAB/mobile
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
cargo test -p atenea-one-mobile --locked --lib --no-run -q 2>&1 | tail -3
BIN=$CARGO_TARGET_DIR/release
export PATH=$BIN:$PATH
rm -rf "$LAB"; mkdir -p "$LAB" "$OUT"

section "Infraestructura: PostgreSQL, Dex y control plane"
ADMIN_URL=postgres://postgres:pg@postgres/atenea
for _ in $(seq 1 60); do psql "$ADMIN_URL" -qc 'select 1' >/dev/null 2>&1 && break; sleep 1; done
check "PostgreSQL responde" psql "$ADMIN_URL" -qc 'select 1'
for _ in $(seq 1 60); do python3 -c "import urllib.request;urllib.request.urlopen('http://dex:5556/dex/.well-known/openid-configuration',timeout=2)" 2>/dev/null && break; sleep 1; done

ip link add br0 type bridge && ip link set br0 up && ip addr add 192.0.2.254/24 dev br0
ip netns add a
ip link add va-a type veth peer name va
ip link set va netns a
ip link set va-a master br0 up
ip -n a link set lo up
ip -n a addr add 192.0.2.1/24 dev va
ip -n a link set va up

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
check "migraciones aplicadas" test $? -eq 0
export ATENEA_ONE_CP_DATABASE_URL=postgres://atenea_app:app-pass@postgres/atenea
atenea-one-control-plane > $LAB/cp.log 2>&1 & CPPID=$!
for _ in $(seq 1 30); do python3 -c "import urllib.request;urllib.request.urlopen('$CP_URL/healthz',timeout=2)" 2>/dev/null && break; sleep 1; done
check "control plane en /healthz" python3 -c "import urllib.request;urllib.request.urlopen('$CP_URL/healthz',timeout=2)"

section "Red con conexiones automáticas y un agente real (A)"
python3 "$CP" login admin@example.test password > $LAB/login.txt 2>&1
expect_eq "inicio de sesión OIDC completado" "$(cat $LAB/login.txt)" admin@example.test
[ "$(cat $LAB/login.txt)" = admin@example.test ] || { tail -20 $LAB/cp.log; exit 1; }
ORG=$(api POST /api/v1/orgs --json '{"name":"lab"}' --field id)
atenea-one root-init --out $LAB/root.key > $LAB/root.pub
ROOT_PUB=$(cat $LAB/root.pub)
NETID=$(api POST /api/v1/orgs/$ORG/networks --json "{\"name\":\"lab-movil\",\"ipv4_cidr\":\"10.79.0.0/24\",\"ipv6_cidr\":\"fd79::/64\",\"root_anchor\":\"$ROOT_PUB\"}" --field id)
[ -n "$NETID" ] && ok "red creada ($NETID)" || { bad "no se creó la red"; exit 1; }
NETHEX=${NETID//-/}
atenea-one issuer-cert --root $LAB/root.key --issuer-key $LAB/issuer.key --network-id $NETHEX --serial 1 --valid-days 30 --out $LAB/issuer.cert
check "certificado de emisor subido" api PUT /api/v1/networks/$NETID/issuer-cert --file $LAB/issuer.cert

token() {  # token <nombre>: crea un token de un solo uso y deja su JSON en $LAB/<nombre>.token.json
  api POST /api/v1/networks/$NETID/enrollment-tokens --json '{"ttl_secs":600}' > $LAB/$1.token.json
}
tokfield() { python3 -c "import json;print(json.load(open('$LAB/$1.token.json'))['$2'])"; }

atenea-one device-init --dir $LAB/a > $LAB/a.info
token a
python3 -c "import json;print(json.dumps(json.load(open('$LAB/a.token.json'))['join']))" > $LAB/a.join.json
atenea-one enroll --url $CP_URL --token "$(tokfield a token)" --dir $LAB/a --name host-a --insecure-http > $LAB/a.enroll.txt 2>&1
DEV_A=$(uuid_of "$(sed -n 's/^device_id=//p' $LAB/a.info)")
api POST /api/v1/networks/$NETID/devices/$DEV_A/approve > /dev/null && ok "A aprobado" || bad "no se aprobó A"
api PATCH /api/v1/networks/$NETID/devices/$DEV_A --json '{"endpoints":["192.0.2.1:51820"]}' >/dev/null
atenea-one agent-config --join "$(cat $LAB/a.join.json)" --dir $LAB/a --out $LAB/a.toml --state-dir $LAB/a.state --config-file $LAB/a.cfg --ipc-socket $LAB/a.sock --insecure-http > /dev/null
echo "interval_secs = 10" >> $LAB/a.toml
ip netns exec a atenea-one up --config $LAB/a.toml --log $LAB/a.log > /dev/null && ok "agente A arrancado" || { bad "arranque de A"; cat $LAB/a.log; }
for _ in $(seq 1 30); do [ "$(field a config.lease_active)" = true ] && break; sleep 1; done
expect_eq "A obtuvo una configuración vigente" "$(field a config.lease_active)" true
IP_A=$(ip -n a -4 -o addr show dev atenea-one0 | python3 -c "import sys,re;print(re.search(r'inet (\S+?)/',sys.stdin.read()).group(1))")

section "Núcleo móvil: alta, aprobación, túnel por canales y ping a A"
token m
export ATENEA_ONE_E2E_OUT=$OUT ATENEA_ONE_E2E_ROOT=$OUT/data ATENEA_ONE_E2E_NET=$NETHEX ATENEA_ONE_E2E_ANCHOR=$ROOT_PUB
export ATENEA_ONE_E2E_URL=http://127.0.0.1:8080 ATENEA_ONE_E2E_TOKEN=$(tokfield m token) ATENEA_ONE_E2E_PEER=$IP_A
cargo test -p atenea-one-mobile --locked --lib lab_join_approve_tunnel_and_ping -- --ignored --nocapture > $LAB/mobile-test.log 2>&1 &
TESTPID=$!
for _ in $(seq 1 120); do [ -s $OUT/joined.txt ] && break; sleep 1; done
[ -s $OUT/joined.txt ] && ok "el núcleo móvil se unió con el token ($(tr '\n' ' ' < $OUT/joined.txt | cut -c1-60)...)" || bad "el núcleo móvil no se unió"
DEV_M=$(sed -n 's/^dispositivo=//p' $OUT/joined.txt)
expect_eq "el alta queda pendiente de aprobación" "$(sed -n 's/^estado=//p' $OUT/joined.txt)" pendiente_de_aprobacion
check "el inventario muestra al dispositivo móvil" bash -c "python3 $CP api GET /api/v1/networks/$NETID/devices | grep -q '$DEV_M'"
# Con claves ya creadas: así el rechazo viene del servidor y no de un `bundle.bin` ausente.
atenea-one device-init --dir $LAB/x > /dev/null
check "el token de un solo uso no se reutiliza (lo rechaza el servidor)" bash -c "! atenea-one enroll --url $CP_URL --token '$(tokfield m token)' --dir $LAB/x --name otra --insecure-http > $LAB/x.out 2>&1 && ! grep -q 'bundle.bin' $LAB/x.out && grep -q . $LAB/x.out"
echo "       respuesta del servidor: $(tr '\n' ' ' < $LAB/x.out | cut -c1-120)"
api POST /api/v1/networks/$NETID/devices/$DEV_M/approve >/dev/null && ok "móvil aprobado en el panel" || bad "no se aprobó el móvil"
touch $OUT/approved
wait $TESTPID && ok "túnel levantado y ping al par real desde el núcleo móvil" || { bad "la prueba del núcleo móvil falló"; tail -30 $LAB/mobile-test.log; }
expect_eq "la baja revoca el dispositivo en el servidor" "$(api GET /api/v1/networks/$NETID/devices | python3 -c "import json,sys;d=[x for x in json.load(sys.stdin) if x['id']=='$DEV_M'];print(d[0]['status'] if d else 'ausente')")" revoked

section "Salida del núcleo para validarla con zod"
for f in list-pending list-running status; do echo "FIXTURE $f $(tr -d '\n' < $OUT/$f.json)"; done

section "Limpieza"
atenea-one down --socket $LAB/a.sock >/dev/null 2>&1; sleep 1
kill $CPPID 2>/dev/null
echo
if [ $FAILS -eq 0 ]; then echo "E2E MÓVIL: TODO OK"; else echo "E2E MÓVIL: $FAILS fallo(s)"; fi
exit $FAILS
