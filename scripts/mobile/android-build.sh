#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Compila atenea-one-mobile para Android, genera los enlaces de Kotlin y construye el APK de depuración
# (o el de `release` con `--release`).
#
#   scripts/mobile/android-build.sh [--abis "arm64-v8a x86_64"] [--release]
#
# Necesita Rust con los targets de Android, cargo-ndk, el NDK y el SDK de Android (ANDROID_HOME,
# ANDROID_NDK_HOME) y JDK 21. `--release` minifica con R8 y firma solo si el entorno trae ATENEA_ONE_ANDROID_KEYSTORE,
# ATENEA_ONE_ANDROID_KEYSTORE_PASSWORD, ATENEA_ONE_ANDROID_KEY_ALIAS y ATENEA_ONE_ANDROID_KEY_PASSWORD; sin ellos el APK
# sale sin firmar. No sube nada.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/mobile/lib-mobile.sh
source scripts/mobile/lib-mobile.sh

abis="arm64-v8a x86_64"
variant=Debug
while [ $# -gt 0 ]; do
  case "$1" in
    --abis) abis=${2:?--abis necesita un valor}; shift ;;
    --release) variant=Release ;;
    *) log "opción desconocida: $1"; exit 2 ;;
  esac
  shift
done

require_tool cargo "instala Rust"
require_tool cargo-ndk "cargo install cargo-ndk --locked"
[ -n "${ANDROID_HOME:-}" ] && [ -d "$ANDROID_HOME" ] || { log "define ANDROID_HOME con el SDK de Android"; exit 1; }
[ -n "${ANDROID_NDK_HOME:-}" ] && [ -d "$ANDROID_NDK_HOME" ] || { log "define ANDROID_NDK_HOME con el NDK"; exit 1; }
require_tool java "instala un JDK 21"
require_tool pnpm "instala pnpm (scripts/install-pnpm.sh)"

app=apps/android/app/src/main
rm -rf "$app/jniLibs" "$app/java/uniffi"
mkdir -p "$app/jniLibs"

targets=()
for abi in $abis; do targets+=(-t "$abi"); done
log "compilando atenea-one-mobile para: $abis"
cargo ndk "${targets[@]}" -o "$app/jniLibs" build -p atenea-one-mobile --release --locked

log "generando enlaces de Kotlin"
# La librería de la que se leen los metadatos de UniFFI: cualquiera de las compiladas.
first=${abis%% *}
lib=$(find "$app/jniLibs/$first" -name 'libatenea_one_mobile.so' | head -1)
cargo run -q -p atenea-one-mobile --bin uniffi-bindgen --locked -- generate \
  --library "$lib" --language kotlin --no-format --out-dir "$app/java"

log "empaquetando la SPA (Capacitor) y construyendo el APK de $variant"
pnpm --filter @atenea-one/mobile run copy:android
(cd apps/android && ./gradlew --no-daemon -q "assemble$variant")
if [ "$variant" = Release ]; then
  apk=apps/android/app/build/outputs/apk/release/app-release.apk
  [ -f "$apk" ] || apk=apps/android/app/build/outputs/apk/release/app-release-unsigned.apk
else
  apk=apps/android/app/build/outputs/apk/debug/app-debug.apk
fi
log "listo: $apk"
echo "$apk"
