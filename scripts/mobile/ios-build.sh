#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Compila el núcleo móvil para iOS en un Mac por SSH y lo empaqueta como XCFramework.
#
#   ATENEA_ONE_MAC_SSH=alias scripts/mobile/ios-build.sh [--check] [--scheme S] [--configuration Debug]
#
# `--check` solo comprueba que el Mac sirve. Solo compilaciones de desarrollo: no firma para
# distribución ni sube nada a TestFlight; eso es una entrega aparte con autorización expresa.
# Última línea de salida: `<ruta del artefacto en el Mac> <SHA-256>`.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/mobile/lib-mobile.sh
source scripts/mobile/lib-mobile.sh

# Solo las cambian las pruebas (`tests/mobile`); deben quedar bajo /tmp del Mac.
MAC_WORK_PARENT=${ATENEA_ONE_MAC_TMP:-/tmp}
MAC_WORK="$MAC_WORK_PARENT/atenea-one-ios-build"
MAC_LOCK="$MAC_WORK_PARENT/atenea-one-ios-build.lock"
TARGET=aarch64-apple-ios
TARGET_SIM=aarch64-apple-ios-sim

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
XCODEGEN_VERSION=2.49.0
XCODEGEN_SHA256=ae5598b33a19ad1e23e775d6648f97375c3529c970905f489358a21055b65e53
team=${ATENEA_ONE_TEAM_ID:-}
# La versión visible de la app y de la extensión es la del núcleo que llevan dentro.
version=$(awk -F'"' '/^version = /{print $2; exit}' crates/mobile/Cargo.toml)
# shortcut: el número de compilación es el parche (0.1.45 → 45); si se sube a TestFlight hará falta uno que crezca
# también entre versiones menores.
build=${version##*.}
[ -n "$version" ] && [ -n "$build" ] || { log "no se pudo leer la versión de crates/mobile/Cargo.toml"; exit 2; }
# Estos valores se insertan entre comillas simples en el script que corre el Mac: nada que pueda cerrarlas.
for pair in "ATENEA_ONE_TEAM_ID=$team" "ATENEA_ONE_BUNDLE_PREFIX=${ATENEA_ONE_BUNDLE_PREFIX:-}" "ATENEA_ONE_APP_VERSION=$version" "ATENEA_ONE_APP_BUILD=$build" "--scheme=$scheme" "--configuration=$configuration"; do
  case ${pair#*=} in
    *[!A-Za-z0-9._-]*) log "${pair%%=*} solo admite letras, cifras, punto, guion y guion bajo"; exit 2 ;;
  esac
done
if [ -n "$scheme" ]; then
  # La SPA y el paquete de Capacitor no viajan con `sync_tree`: se generan aquí (Node solo hace falta en este PC)
  # y se copian al Mac junto al árbol. `copy:ios` deja la SPA en App/App/public y capacitor.config.json.
  require_tool pnpm "instala pnpm (corepack enable)"
  pnpm --filter @atenea-one/mobile run copy:ios >&2
  mac "mkdir -p '$MAC_WORK/apps/mobile/node_modules/@capacitor' '$MAC_WORK/apps/ios/App/App'"
  rsync -aL -e 'ssh -o BatchMode=yes -o ConnectTimeout=10' apps/mobile/node_modules/@capacitor/ios/ "$ATENEA_ONE_MAC_SSH:$MAC_WORK/apps/mobile/node_modules/@capacitor/ios/"
  rsync -aL -e 'ssh -o BatchMode=yes -o ConnectTimeout=10' apps/ios/App/App/public apps/ios/App/App/capacitor.config.json "$ATENEA_ONE_MAC_SSH:$MAC_WORK/apps/ios/App/App/"
fi
log "compilando atenea-one-mobile para $TARGET en el Mac"
mac "bash -s" <<REMOTE
set -euo pipefail
. "\$HOME/.cargo/env"
cd '$MAC_WORK'
# Mismo mínimo que apps/ios/project.yml: así el enlazador no avisa de objetos "más nuevos" que la app.
export IPHONEOS_DEPLOYMENT_TARGET=17.0
rustup target add $TARGET $TARGET_SIM >&2
cargo build -p atenea-one-mobile --release --target $TARGET --locked >&2
cargo build -p atenea-one-mobile --release --target $TARGET_SIM --locked >&2
cargo run -q -p atenea-one-mobile --bin uniffi-bindgen --locked -- generate \
  --library target/$TARGET/release/libatenea_one_mobile.a --language swift --out-dir build/swift >&2
mkdir -p build/headers
cp build/swift/*.h build/headers/
cp build/swift/*.modulemap build/headers/module.modulemap
xcodebuild -create-xcframework -library target/$TARGET/release/libatenea_one_mobile.a \
  -headers build/headers -library target/$TARGET_SIM/release/libatenea_one_mobile.a \
  -headers build/headers -output build/AteneaOneMobile.xcframework >&2
if [ -n '$scheme' ]; then
  [ -d apps/ios ] || { echo "no hay apps/ios todavía: --scheme no aplica" >&2; exit 3; }
  # XcodeGen 2.49.0 (MIT) fijado por hash: el proyecto de Xcode no se versiona, se genera de project.yml.
  # En el directorio del usuario (0700), no en /tmp: allí cualquiera podría plantar el binario. El hash se
  # comprueba siempre sobre el zip que se va a descomprimir, no solo al descargarlo.
  xg=\$HOME/.cache/atenea-one-xcodegen-$XCODEGEN_VERSION
  mkdir -p -m 700 "\$xg"
  [ -f "\$xg/x.zip" ] || curl -fsSL -o "\$xg/x.zip" "https://github.com/yonaskolb/XcodeGen/releases/download/$XCODEGEN_VERSION/xcodegen.zip"
  [ "\$(shasum -a 256 "\$xg/x.zip" | cut -d' ' -f1)" = '$XCODEGEN_SHA256' ] || { rm -f "\$xg/x.zip"; echo "XcodeGen: hash distinto" >&2; exit 4; }
  rm -rf "\$xg/xcodegen"
  unzip -q -o "\$xg/x.zip" -d "\$xg"
  mkdir -p apps/ios/Generated
  cp build/swift/atenea_one_mobile.swift apps/ios/Generated/
  export ATENEA_ONE_TEAM_ID='$team' ATENEA_ONE_BUNDLE_PREFIX='${ATENEA_ONE_BUNDLE_PREFIX:-invalid.example}'
  export ATENEA_ONE_APP_VERSION='$version' ATENEA_ONE_APP_BUILD='$build'
  (cd apps/ios && "\$xg/xcodegen/bin/xcodegen" generate --quiet >&2)
  if [ -n '$team' ]; then signing="-allowProvisioningUpdates"; else
    echo "sin ATENEA_ONE_TEAM_ID: compilación sin firmar (solo comprueba que compila)" >&2
    signing="CODE_SIGNING_ALLOWED=NO"
  fi
  (cd apps/ios && xcodebuild -scheme '$scheme' -configuration '$configuration' \
    -destination 'generic/platform=iOS' \$signing build >&2)
fi
ditto -c -k --keepParent build/AteneaOneMobile.xcframework build/AteneaOneMobile.xcframework.zip
echo "$MAC_WORK/build/AteneaOneMobile.xcframework.zip \$(shasum -a 256 build/AteneaOneMobile.xcframework.zip | cut -d' ' -f1)"
REMOTE
