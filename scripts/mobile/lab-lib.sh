#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Laboratorio compartido de los spikes móviles (se carga con `source`): una red efímera con un solo
# par (`atenea-testpeer`) en este PC y la configuración firmada del "móvil". Raíz, emisor y claves son
# desechables y viven en DIR. Necesita `log` de lib-mobile.sh.

LAB_NET=77777777777777777777777777777777

# lab_generate DIR HOST PORT: deja en DIR `phone/{noise.key,identity.key}`, `config.bin` y `mobile.toml`.
# HOST:PORT es donde el móvil encuentra al par; la dirección del túnel del par es 10.77.0.1.
lab_generate() {
  local dir=$1 host=$2 port=$3 bin=target/debug anchor device_id
  mkdir -p "$dir"
  chmod 700 "$dir"
  cargo build -q -p atenea-cli -p atenea-testpeer --locked
  "$bin/atenea" root-init --out "$dir/root.key" >"$dir/root.pub"
  anchor=$(cat "$dir/root.pub")
  "$bin/atenea" issuer-init --root "$dir/root.key" --network-id "$LAB_NET" --serial 1 --out-dir "$dir/issuer" >/dev/null
  "$bin/atenea" device-init --dir "$dir/phone" >"$dir/phone.info"
  "$bin/atenea" device-init --dir "$dir/peer" >/dev/null
  device_id=$(sed -n 's/^device_id=//p' "$dir/phone.info")

  cat >"$dir/spec.toml" <<EOF
network_id = "$LAB_NET"
device_bundle = "$dir/phone/bundle.bin"
config_version = 1
validity_secs = 3600
mtu = 1280
tunnel_addrs = ["10.77.0.2"]
network_prefixes = ["10.77.0.0/24"]
[[peer]]
bundle = "$dir/peer/bundle.bin"
addrs = ["10.77.0.1"]
endpoints = ["$host:$port"]
routes = []
[[rule]]
src = "any"
dst = "any"
EOF
  "$bin/atenea" issue --issuer-key "$dir/issuer/issuer.key" --issuer-cert "$dir/issuer/issuer.cert" \
    --spec "$dir/spec.toml" --out "$dir/config.bin" >/dev/null

  # Lo que `start()` no fija por sí mismo (ver MobileConfig): puerto, red, dispositivo y ancla.
  cat >"$dir/mobile.toml" <<EOF
listen = "0.0.0.0:51820"
network_id = "$LAB_NET"
device_id = "$device_id"
trust_anchor = "$anchor"
EOF
}

# lab_peer DIR PORT: deja el par de prueba en primer plano (la config vale una hora). El par sale al
# alcanzar --count respuestas de eco: alto a propósito, para que no corte las mediciones largas.
lab_peer() {
  local dir=$1 port=$2
  exec target/debug/atenea-testpeer --device-dir "$dir/peer" --agent-bundle "$dir/phone/bundle.bin" \
    --listen "0.0.0.0:$port" --own-addr 10.77.0.1 --agent-addr 10.77.0.2 \
    --network-id "$LAB_NET" --count 100000000 --timeout-secs 3600
}
