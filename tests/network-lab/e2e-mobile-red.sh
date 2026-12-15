#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# E2E de la fase 5 del móvil (ADR-036) dentro del contenedor del laboratorio (ver run-mobile-red.sh): el núcleo
# móvil (`atenea-one-mobile`) con una configuración firmada recibe rutas aprobadas y DNS dividido de un router de
# subred real, cede ante una LAN local solapada, retira las rutas con una configuración nueva y sigue en pie al
# cambiar su dirección de origen. Sin control plane: la configuración la firma `atenea-one issue`, como en subnet/lab.sh.
# La orquesta la prueba ignorada `lab_routes_dns_conflict_and_roaming` (crates/mobile/src/ops.rs) con ficheros de señal.
set -uo pipefail

LAB=/tmp/lab
OUT=$LAB/mobile
FAILS=0
ok()   { echo "  OK   $*"; }
bad()  { echo "  FAIL $*"; FAILS=$((FAILS + 1)); }
check() { local d=$1; shift; if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi; }
expect_eq() { if [ -n "$2" ] && [ "$2" = "$3" ]; then ok "$1 ($2)"; else bad "$1: esperado '$3', obtenido '$2'"; fi; }
section() { echo; echo "== $*"; }
wait_file() { for _ in $(seq 1 "$2"); do [ -e "$OUT/$1" ] && return 0; sleep 1; done; return 1; }

section "Compilación"
cargo build --release --locked -q 2>&1 | tail -3
cargo test -p atenea-one-mobile --locked --lib --no-run -q 2>&1 | tail -3
export PATH=$CARGO_TARGET_DIR/release:$PATH
rm -rf "$LAB"; mkdir -p "$LAB/bin" "$OUT"
printf '#!/bin/sh\necho "$@" >> %s/resolvectl.log\n' "$LAB" > $LAB/bin/resolvectl; chmod +x $LAB/bin/resolvectl
export ATENEA_ONE_RESOLVECTL=$LAB/bin/resolvectl

section "Entorno: m (núcleo móvil), r (router de subred) y h (VM de la LAN interna)"
ip link add br0 type bridge && ip link set br0 up
ip link add brlan type bridge && ip link set brlan up
for spec in m:1 r:2; do
  n=${spec%%:*}; i=${spec##*:}
  ip netns add $n; ip link add va-$n type veth peer name v$n; ip link set v$n netns $n
  ip link set va-$n master br0 up
  ip -n $n link set lo up; ip -n $n addr add 192.0.2.$i/24 dev v$n; ip -n $n link set v$n up
done
ip netns add h; ip -n h link set lo up
attach() { ip link add "vl-$1" type veth peer name "tmp-$1"; ip link set "tmp-$1" netns "$1"
  ip -n "$1" link set "tmp-$1" name "$2"; ip link set "vl-$1" master "$3" up; ip -n "$1" link set "$2" up; }
attach r lan0 brlan; ip -n r addr add 192.168.50.1/24 dev lan0; ip -n r -6 addr add fd50::1/64 dev lan0 nodad
attach h eth0 brlan; ip -n h addr add 192.168.50.20/24 dev eth0; ip -n h -6 addr add fd50::20/64 dev eth0 nodad
ip -n h route add default via 192.168.50.1; ip -n h -6 route add default via fd50::1
ip netns exec r sysctl -qw net.ipv4.ip_forward=1 net.ipv6.conf.all.forwarding=1

NET=00112233445566778899aabbccddeeff
VALID=40; REFRESH=10
M=$LAB/m.state
atenea-one root-init --out $LAB/root.key > $LAB/root.pub
ROOT_PUB=$(cat $LAB/root.pub)
atenea-one issuer-init --root $LAB/root.key --network-id $NET --serial 1 --valid-days 30 --out-dir $LAB/issuer > /dev/null
atenea-one device-init --dir $M > $LAB/m.info
atenea-one device-init --dir $LAB/r > $LAB/r.info

spec_mobile() { # spec_mobile [1 = con rutas y DNS | 0 = sin ellos]
  {
    echo "network_id = \"$NET\""; echo "device_bundle = \"$M/bundle.bin\""; echo "validity_secs = $VALID"
    echo 'tunnel_addrs = ["10.77.0.1", "fd77::1"]'
    echo 'network_prefixes = ["10.77.0.0/24", "fd77::/64"]'
    echo "[[peer]]"; echo "bundle = \"$LAB/r/bundle.bin\""; echo 'addrs = ["10.77.0.2", "fd77::2"]'
    echo 'endpoints = ["192.0.2.2:51820"]'
    [ "${1:-1}" = 1 ] && echo 'routes = ["192.168.50.0/24", "fd50::/64"]'
    for p in icmp icmpv6; do echo "[[rule]]"; echo 'src = "any"'; echo 'dst = "any"'; echo "proto = \"$p\""; done
    if [ "${1:-1}" = 1 ]; then
      echo "[dns]"; echo 'servers = ["10.77.0.2"]'; echo 'domains = ["lab.internal"]'
    fi
  } > $LAB/m.spec.toml
}
spec_router() {
  {
    echo "network_id = \"$NET\""; echo "device_bundle = \"$LAB/r/bundle.bin\""; echo "validity_secs = $VALID"
    echo 'tunnel_addrs = ["10.77.0.2", "fd77::2"]'
    echo 'network_prefixes = ["10.77.0.0/24", "fd77::/64"]'
    echo "[[peer]]"; echo "bundle = \"$M/bundle.bin\""; echo 'addrs = ["10.77.0.1", "fd77::1"]'
    echo "[[advertise]]"; echo 'prefix = "192.168.50.0/24"'; echo "snat = false"
    echo "[[advertise]]"; echo 'prefix = "fd50::/64"'; echo "snat = false"
    for p in icmp icmpv6; do echo "[[rule]]"; echo 'src = "any"'; echo 'dst = "any"'; echo "proto = \"$p\""; done
    echo "[dns]"; echo 'servers = ["10.77.0.2"]'; echo 'domains = ["lab.internal"]'
  } > $LAB/r.spec.toml
}
issue() { # issue <spec> <out>
  atenea-one issue --issuer-key $LAB/issuer/issuer.key --issuer-cert $LAB/issuer/issuer.cert --spec $LAB/$1.spec.toml --out $2 2>>$LAB/issue.err
}
reissue_all() { issue m $M/config.bin; issue r $LAB/r.cfg; }
spec_mobile 1; spec_router
reissue_all || { cat $LAB/issue.err; exit 1; }
cat > $LAB/r.toml <<EOF
interface = "atenea-one0"
listen = "0.0.0.0:51820"
ipc_socket = "$LAB/r.sock"
noise_key_file = "$LAB/r/noise.key"
identity_key_file = "$LAB/r/identity.key"
config_file = "$LAB/r.cfg"
state_dir = "$LAB/r.state"
network_id = "$NET"
device_id = "$(sed -n 's/^device_id=//p' $LAB/r.info)"
trust_anchor = "$ROOT_PUB"
EOF
touch $LAB/issuing
( while [ -e $LAB/issuing ]; do reissue_all; sleep $REFRESH; done ) &
ISSUER=$!
ip netns exec r atenea-one up --config $LAB/r.toml --log $LAB/r.log > /dev/null && ok "router de subred arrancado" || { bad "arranque de r"; cat $LAB/r.log; exit 1; }

section "Núcleo móvil: rutas, DNS, conflicto con la LAN local, cambio de red y retirada"
export ATENEA_ONE_E2E_OUT=$OUT ATENEA_ONE_E2E_STATE=$M ATENEA_ONE_E2E_LAN_HOST=192.168.50.20 ATENEA_ONE_E2E_ROUTER=10.77.0.2
export ATENEA_ONE_E2E_CONFIG_TOML="listen = \"0.0.0.0:51931\"
network_id = \"$NET\"
device_id = \"$(sed -n 's/^device_id=//p' $LAB/m.info)\"
trust_anchor = \"$ROOT_PUB\""
ip netns exec m cargo test -p atenea-one-mobile --locked --lib lab_routes_dns_conflict_and_roaming -- --ignored --nocapture > $LAB/mobile-test.log 2>&1 &
TESTPID=$!
wait_file routed 150 && ok "rutas aprobadas y DNS llegan a la capa nativa y hay eco de la VM de la LAN" || bad "no se alcanzó la VM por la ruta aprobada"
wait_file conflict-checked 200 && ok "una LAN local solapada deja la ruta en conflicto y al desaparecer vuelve" || bad "la prueba de conflicto no terminó"
wait_file roam 100 || bad "la prueba no llegó al cambio de red"
ip -n m addr del 192.0.2.1/24 dev vm; ip -n m addr add 192.0.2.11/24 dev vm
touch $OUT/roamed
wait_file roamed-ok 100 && ok "el túnel sobrevive al cambio de dirección de origen" || bad "el túnel no se recuperó tras el cambio de red"
[ -s $OUT/roam.ms ] && echo "       recuperación tras el cambio de red: $(cat $OUT/roam.ms) ms"
spec_mobile 0
sleep $((REFRESH + 2))
touch $OUT/retire
wait_file retired 150 && ok "una configuración sin rutas ni DNS los retira" || bad "las rutas no se retiraron"
wait $TESTPID && ok "prueba del núcleo móvil completa" || { bad "la prueba del núcleo móvil falló"; tail -40 $LAB/mobile-test.log; }
check "DNS dividido solo para lab.internal en el router (nunca '~.')" bash -c "grep -q 'lab.internal' $LAB/resolvectl.log && ! grep -qE '~\\.( |\$)|~\\.\$' $LAB/resolvectl.log"

section "Limpieza"
rm -f $LAB/issuing; kill $ISSUER 2>/dev/null
atenea-one down --socket $LAB/r.sock >/dev/null 2>&1; sleep 1
echo
if [ $FAILS -eq 0 ]; then echo "E2E MÓVIL (RED): TODO OK"; else echo "E2E MÓVIL (RED): $FAILS fallo(s)"; fi
exit $FAILS
