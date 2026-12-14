#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de versiones mixtas (dentro del contenedor, ver run-e2e-mixed.sh): como e2e-relay.sh, pero con agentes, coordinator
# y relay de DOS versiones (la anterior en /old, compilada del tag, y la del árbol actual en /src). Para cada
# combinación fuerza directo, relay UDP y relay TLS y comprueba integridad y ausencia de fallos de autenticación.
# Las configuraciones firmadas las emite siempre el `atenea-one` actual (en producción las emite el control plane nuevo).
set -uo pipefail

LAB=/tmp/lab
ROOT=$PWD
TOOLS=$ROOT/tests/network-lab/tools.py
FAILS=0
ok()   { echo "  OK   $*"; }
bad()  { echo "  FAIL $*"; FAILS=$((FAILS + 1)); }
section() { echo; echo "== $*"; }
cnt() { local v; v=$(field "$1" "counters.$2"); [ "$v" = error ] && v=0; echo "$v"; }
field() { python3 "$TOOLS" field "$LAB/$1.sock" "$2" 2>/dev/null || echo error; }
expect_eq() { if [ -n "$2" ] && [ "$2" = "$3" ]; then ok "$1 ($2)"; else bad "$1: esperado '$3', obtenido '$2'"; fi; }

section "Compilación"
cargo build --release --locked -q 2>&1 | tail -3
NEW=$CARGO_TARGET_DIR/release
( cd /old && CARGO_TARGET_DIR=/cache/target-old cargo build --release --locked -q 2>&1 | tail -3 )
OLD=/cache/target-old/release
export PATH=$NEW:$PATH
source "$ROOT/tests/network-lab/nat/lib.sh"
trap 'topo_teardown 2>/dev/null; kill $(jobs -p) 2>/dev/null' EXIT

rm -rf "$LAB"; mkdir -p "$LAB"
NET=00112233445566778899aabbccddeeff
VALID=240; REFRESH=20

atenea-one root-init --out $LAB/root.key > $LAB/root.pub
ROOT_PUB=$(cat $LAB/root.pub)
atenea-one issuer-init --root $LAB/root.key --network-id $NET --serial 1 --valid-days 30 --out-dir $LAB/issuer > /dev/null
for n in a b; do atenea-one device-init --dir $LAB/$n > $LAB/$n.info; done
devid() { sed -n 's/^device_id=//p' $LAB/$1.info; }
bash tests/network-lab/nat/gen-certs.sh $LAB/certs > /dev/null

# Clave de firma de tokens (solo en el coordinator) y su pública para el relay
( umask 077; head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' > $LAB/relay-signing.hex )
export ATENEA_ONE_COORD_RELAY_SIGNING_KEY_FILE=$LAB/relay-signing.hex
RELAY_PUB=$(atenea-one-coordinator --print-relay-key)
# Audiencia creada con el material del laboratorio, nunca en start_services.
RELAY_ID=$(python3 -c 'import secrets; value = secrets.token_hex(16); assert int(value, 16) != 0; print(value)')
printf '%s\n' "$RELAY_ID" > "$LAB/relay-id"

spec() {
  cat > $LAB/$1.spec.toml <<EOF
network_id = "$NET"
device_bundle = "$LAB/$1/bundle.bin"
validity_secs = $VALID
tunnel_addrs = ["10.77.0.$2", "fd77::$2"]
network_prefixes = ["10.77.0.0/24", "fd77::/64"]
[[peer]]
bundle = "$LAB/$3/bundle.bin"
addrs = ["10.77.0.$4", "fd77::$4"]
[[rule]]
src = "any"
dst = "any"
EOF
}
issue() { atenea-one issue --issuer-key $LAB/issuer/issuer.key --issuer-cert $LAB/issuer/issuer.cert --spec $LAB/$1.spec.toml --out $LAB/$1.cfg 2>/dev/null; }
spec a 1 b 2; spec b 2 a 1

agentcfg() {
  cat > $LAB/$1.toml <<EOF
interface = "atenea-one0"
listen = "0.0.0.0:51820"
ipc_socket = "$LAB/$1.sock"
noise_key_file = "$LAB/$1/noise.key"
identity_key_file = "$LAB/$1/identity.key"
config_file = "$LAB/$1.cfg"
state_dir = "$LAB/$1.state"
network_id = "$NET"
device_id = "$(devid $1)"
trust_anchor = "$ROOT_PUB"

[coordinator]
url = "http://198.51.100.10:8081"
insecure_http = true
stun = ["198.51.100.10:3478", "198.51.100.10:3479"]
relay_ca_file = "$LAB/certs/ca.pem"
EOF
}

# Espera hasta que el camino de A y B sea $1 (máx. $2 s); imprime los segundos tardados o "no".
wait_path() {
  local want=$1 max=$2 t0=$SECONDS
  while [ $((SECONDS - t0)) -lt "$max" ]; do
    if ip netns exec a ping -c 1 -W 1 10.77.0.2 >/dev/null 2>&1 \
       && [ "$(field a peers.0.path)" = "$want" ] && [ "$(field b peers.0.path)" = "$want" ]; then
      echo $((SECONDS - t0)); return 0
    fi
    sleep 0.5
  done
  echo no; return 1
}

hs() { echo "$(cnt a handshakes_initiator)/$(cnt b handshakes_initiator)/$(cnt a handshakes_responder)/$(cnt b handshakes_responder)"; }

integrity() {  # integrity <etiqueta> <seed>
  ip netns exec b python3 "$TOOLS" tcp-server 10.77.0.2 9000 > $LAB/srv.json &
  local S=$!; sleep 0.5
  ip netns exec a python3 "$TOOLS" tcp-client 10.77.0.2 9000 1000000 $2 > $LAB/cli.json
  wait $S
  expect_eq "TCP 1 MB íntegro por $1" \
    "$(python3 -c "import json;print(json.load(open('$LAB/srv.json'))['sha256'])")" \
    "$(python3 -c "import json;print(json.load(open('$LAB/cli.json'))['sha256'])")"
}

start_services() {
  rm -rf $LAB/a.state $LAB/b.state $LAB/*.sock
  issue a; issue b
  agentcfg a; agentcfg b
  ATENEA_ONE_COORD_LISTEN="[::]:8081" ATENEA_ONE_COORD_STUN_BIND="::" ATENEA_ONE_COORD_ANCHORS="[\"$ROOT_PUB\"]" \
    ATENEA_ONE_COORD_RELAYS="[{\"relay_id\":\"$RELAY_ID\",\"name\":\"lab\",\"udp\":\"198.51.100.10:443\",\"tls\":\"198.51.100.10:443\",\"tls_name\":\"relay.atenea.one\"}]" \
    ip netns exec inet $COORD > $LAB/coord.log 2>&1 &
  ATENEA_ONE_RELAY_ID="$RELAY_ID" ATENEA_ONE_RELAY_UDP_LISTEN=0.0.0.0:443 ATENEA_ONE_RELAY_TCP_LISTEN=127.0.0.1:8443 \
    ATENEA_ONE_RELAY_COORDINATOR_KEYS="[\"$RELAY_PUB\"]" \
    ATENEA_ONE_RELAY_TLS_CERT_FILE=$LAB/certs/relay.pem ATENEA_ONE_RELAY_TLS_KEY_FILE=$LAB/certs/relay.key \
    ATENEA_ONE_RELAY_PROXY_PROTOCOL=true ATENEA_ONE_RELAY_STATUS_SOCKET=$LAB/relay.sock \
    ip netns exec inet $RELAYBIN > $LAB/relay.log 2>&1 &
  ip netns exec inet python3 tests/network-lab/nat/fake-web.py 8082 > /dev/null 2>&1 &
  sleep 1
  start_haproxy 8443 8082 || bad "no arranca HAProxy"
  ( while true; do issue a; issue b; sleep $REFRESH; done ) &
  REFRESHER=$!
  ip netns exec a $AGENT_A up --config $LAB/a.toml --log $LAB/a.log >/dev/null
  ip netns exec b $AGENT_B up --config $LAB/b.toml --log $LAB/b.log >/dev/null
}

stop_services() {
  $AGENT_A down --socket $LAB/a.sock >/dev/null 2>&1; $AGENT_B down --socket $LAB/b.sock >/dev/null 2>&1
  kill $REFRESHER 2>/dev/null
  topo_teardown
}

relay_status() { ip netns exec inet python3 - "$LAB/relay.sock" "$1" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
d = json.loads(s.makefile().readline())
for k in sys.argv[2].split("."): d = d[k]
print(d)
PY
}


ver() { "$1" --version 2>&1 | head -1; }
case_run() {  # case_run <etiqueta> <agente A> <agente B> <coordinator> <relay>
  section "Combinación: $1"
  AGENT_A=$2; AGENT_B=$3; COORD=$4; RELAYBIN=$5
  echo "       A: $(ver $AGENT_A)   B: $(ver $AGENT_B)"
  topo_setup home || { bad "no se pudo construir home"; return 1; }
  start_services
  T=$(wait_path direct 60) && ok "camino directo en ${T}s" || bad "sin camino directo (a=$(field a peers.0.path) b=$(field b peers.0.path))"
  integrity "ruta directa ($1)" 11
  HS0=$(hs)
  net_block_p2p
  T=$(wait_path relay-udp 40) && ok "relay UDP tras ${T}s del bloqueo" || bad "no pasó a relay UDP (a=$(field a peers.0.path) b=$(field b peers.0.path))"
  integrity "relay UDP ($1)" 12
  expect_eq "misma sesión Noise al cambiar de camino" "$(hs)" "$HS0"
  [ "$(relay_status traffic.udp_packets)" -gt 0 ] 2>/dev/null && ok "el relay reenvió paquetes UDP" || bad "el relay no reenvió UDP"
  net_block_udp
  T=$(wait_path relay-tls 60) && ok "relay TLS tras ${T}s del bloqueo" || bad "no pasó a relay TLS (a=$(field a peers.0.path) b=$(field b peers.0.path))"
  integrity "relay TLS ($1)" 13
  [ "$(relay_status traffic.tcp_packets)" -gt 0 ] 2>/dev/null && ok "el relay reenvió tramas TCP" || bad "el relay no reenvió TCP"
  net_unblock_all
  T=$(wait_path direct 90) && ok "directo restaurado en ${T}s" || bad "no volvió al directo"
  expect_eq "sin fallos de autenticación en A" "$(cnt a rx_auth_fail)" 0
  expect_eq "sin fallos de autenticación en B" "$(cnt b rx_auth_fail)" 0
  integrity "ruta directa recuperada ($1)" 14
  stop_services
}

case_run "A anterior, B nueva, coordinator y relay nuevos" $OLD/atenea $NEW/atenea-one $NEW/atenea-one-coordinator $NEW/atenea-one-relay
case_run "A nueva, B anterior, coordinator y relay anteriores" $NEW/atenea-one $OLD/atenea $OLD/atenea-coordinator $OLD/atenea-relay
case_run "A y B anteriores, coordinator y relay nuevos" $OLD/atenea $OLD/atenea $NEW/atenea-one-coordinator $NEW/atenea-one-relay

echo
if [ $FAILS -eq 0 ]; then echo "E2E VERSIONES MIXTAS: TODO OK"; else echo "E2E VERSIONES MIXTAS: $FAILS fallo(s)"; fi
exit $FAILS
