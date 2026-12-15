#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba scripts/mobile/ios-build.sh con un ssh y un rsync de mentira: sin red ni Mac.
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fakes="$root/tests/mobile/fakebin"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

# Un PATH propio por caso: solo las herramientas pedidas y las del sistema que el script necesita.
# Sin /usr/bin entero, porque este equipo puede tener un rustc o un rsync reales.
make_path() {
  local dir="$work/bin.$1"
  shift
  mkdir -p "$dir"
  ln -s "$fakes/ssh" "$dir/ssh"
  ln -s "$fakes/rsync" "$dir/rsync"
  ln -s "$fakes/df" "$dir/df"
  local tool real
  for tool in bash git awk mkdir rm rmdir cat grep cut sleep dirname basename env true sed tr head ls cp date wc sort ln uname mktemp; do
    real=$(command -v "$tool") && ln -s "$real" "$dir/$tool"
  done
  for tool in "$@"; do ln -s "$fakes/tool" "$dir/$tool"; done
  echo "$dir"
}

# run_case NOMBRE PATH [VAR=valor ...]: deja la salida en $work/out$TAG y el código en $code. Dos casos a la
# vez usan TAG distinta para no pisarse el log ni la salida.
run_case() {
  local name=$1 path=$2 t=${TAG:-}
  shift 2
  : >"$work/log$t"
  env -i HOME="$work/home" PATH="$path" FAKE_LOG="$work/log$t" \
    ATENEA_ONE_MAC_TMP="$work/mactmp" "$@" \
    bash "$root/scripts/mobile/ios-build.sh" ${ARGS:-} >"$work/out$t" 2>&1
  code=$?
}

expect() { # expect NOMBRE CONDICIÓN...: la condición es un comando
  local name=$1
  shift
  if "$@"; then echo "  ok   $name"; else echo "  FAIL $name"; fail=1; fi
}
code_is() { [ "$code" = "$1" ]; }
code_not0() { [ "$code" != 0 ]; }
out_has() { grep -q -- "$1" "$work/out"; }
log_has() { grep -q -- "$1" "$work/log"; }
log_lacks() { ! grep -q -- "$1" "$work/log"; }

mkdir -p "$work/home/.cargo" "$work/mactmp"
: >"$work/home/.cargo/env"
all=$(make_path all xcodebuild rustc rustup cargo ditto shasum)

echo "ios-build.sh"

ARGS=--check run_case sin-variable "$all"
expect "sin ATENEA_ONE_MAC_SSH falla" code_not0
expect "sin ATENEA_ONE_MAC_SSH nombra la variable" out_has ATENEA_ONE_MAC_SSH

ARGS=--check run_case mac-caido "$all" ATENEA_ONE_MAC_SSH=mac FAKE_SSH_DOWN=1
expect "ssh caído falla" code_not0
expect "ssh caído dice 'Mac no responde'" out_has "Mac no responde"
expect "ssh caído no lanza rsync" log_lacks rsync

ARGS=--check run_case sin-xcode "$(make_path nox rustc cargo)" ATENEA_ONE_MAC_SSH=mac
expect "sin xcodebuild falla" code_not0
expect "sin xcodebuild lo nombra" out_has xcodebuild

ARGS=--check run_case sin-rust "$(make_path norust xcodebuild)" ATENEA_ONE_MAC_SSH=mac
expect "sin Rust falla" code_not0
expect "sin Rust lo nombra" out_has Rust

ARGS=--check run_case poco-disco "$all" ATENEA_ONE_MAC_SSH=mac FAKE_FREE_KB=1000
expect "poco disco falla" code_not0
expect "poco disco lo dice" out_has "GiB libres"

ARGS=--check run_case todo-bien "$all" ATENEA_ONE_MAC_SSH=mac
expect "--check con todo correcto sale con 0" code_is 0
expect "--check no ejecuta xcodebuild" log_lacks "^xcodebuild"
expect "--check no copia el árbol" log_lacks rsync

ARGS=--bogus run_case opcion "$all" ATENEA_ONE_MAC_SSH=mac
expect "una opción desconocida sale con 2" code_is 2

ARGS="--scheme x;y" run_case valor-peligroso "$all" ATENEA_ONE_MAC_SSH=mac
expect "un --scheme con caracteres peligrosos sale con 2" code_is 2
expect "un --scheme peligroso no llega a ejecutar xcodebuild" log_lacks "^xcodebuild"

ARGS="--scheme Atenea" run_case esquema "$(make_path esquema xcodebuild rustc rustup cargo ditto shasum pnpm)" ATENEA_ONE_MAC_SSH=mac
expect "--scheme prepara la SPA con pnpm" log_has "^pnpm --filter @atenea-one/mobile run copy:ios"
expect "--scheme copia el paquete de Capacitor al Mac" log_has "capacitor/ios"

# Dos compilaciones a la vez: la primera se queda en `cargo` dos segundos; la segunda debe fallar por el bloqueo.
(TAG=.p ARGS="" run_case primera "$all" ATENEA_ONE_MAC_SSH=mac FAKE_CARGO_SLEEP=2) &
first=$!
sleep 1
TAG=.s ARGS="" run_case segunda "$all" ATENEA_ONE_MAC_SSH=mac
second_code=$code
wait "$first"
expect "la segunda compilación falla" [ "$second_code" != 0 ]
expect "la segunda dice que hay otra en curso" grep -q "en curso" "$work/out.s"
expect "la primera llegó a compilar" grep -q "^cargo" "$work/log.p"
expect "el bloqueo se libera al terminar la primera" [ ! -e "$work/mactmp/atenea-one-ios-build.lock" ]

exit "$fail"
