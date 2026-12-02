#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Compila el núcleo móvil para iOS en un Mac por SSH y lo empaqueta como XCFramework.
#
#   ATENEA_MAC_SSH=alias scripts/mobile/ios-build.sh [--check] [--scheme S] [--configuration Debug]
#
# `--check` solo comprueba que el Mac sirve. Solo compilaciones de desarrollo: no firma para
# distribución ni sube nada a TestFlight; eso es una entrega aparte con autorización expresa.
# Última línea de salida: `<ruta del artefacto en el Mac> <SHA-256>`.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/mobile/lib-mobile.sh
source scripts/mobile/lib-mobile.sh

# Solo las cambian las pruebas (`tests/mobile`); deben quedar bajo /tmp del Mac.
MAC_WORK_PARENT=${ATENEA_MAC_TMP:-/tmp}
MAC_WORK="$MAC_WORK_PARENT/atenea-ios-build"
MAC_LOCK="$MAC_WORK_PARENT/atenea-ios-build.lock"
TARGET=aarch64-apple-ios

check_only=0
scheme=""
configuration=Debug
while [ $# -gt 0 ]; do
  case "$1" in
    --check) check_only=1 ;;
    --scheme) scheme=${2:?--scheme necesita un valor}; shift ;;
    --configuration) configuration=${2:?--configuration necesita un valor}; shift ;;
    *) log "opción desconocida: $1"; exit 2 ;;
  esac
  shift
done

require_mac
require_tool ssh "instala OpenSSH"
require_tool rsync "instala rsync"
mac_preflight
if [ "$check_only" = 1 ]; then
  log "el Mac cumple el preflight (xcodebuild, Rust y espacio); no se ha compilado nada"
  exit 0
fi

with_lock
sync_tree
log "compilando atenea-mobile para $TARGET en el Mac"
mac "bash -s" <<REMOTE
set -euo pipefail
. "\$HOME/.cargo/env"
cd '$MAC_WORK'
rustup target add $TARGET >&2
cargo build -p atenea-mobile --release --target $TARGET --locked >&2
cargo run -q -p atenea-mobile --bin uniffi-bindgen --locked -- generate \
  --library target/$TARGET/release/libatenea_mobile.a --language swift --out-dir build/swift >&2
mkdir -p build/headers
cp build/swift/*.h build/headers/
cp build/swift/*.modulemap build/headers/module.modulemap
xcodebuild -create-xcframework -library target/$TARGET/release/libatenea_mobile.a \
  -headers build/headers -output build/AteneaMobile.xcframework >&2
if [ -n '$scheme' ]; then
  [ -d apps/ios ] || { echo "no hay apps/ios todavía: --scheme no aplica" >&2; exit 3; }
  (cd apps/ios && xcodebuild -scheme '$scheme' -configuration '$configuration' \
    -destination 'generic/platform=iOS' -allowProvisioningUpdates build >&2)
fi
ditto -c -k --keepParent build/AteneaMobile.xcframework build/AteneaMobile.xcframework.zip
echo "$MAC_WORK/build/AteneaMobile.xcframework.zip \$(shasum -a 256 build/AteneaMobile.xcframework.zip | cut -d' ' -f1)"
REMOTE
