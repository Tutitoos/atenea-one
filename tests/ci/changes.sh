#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/ci-changes.sh` con un repositorio temporal: si las reglas de rutas fallan, la CI se
# salta en silencio las comprobaciones de plataforma que corresponden.
set -eu

here=$(cd "$(dirname "$0")/../.." && pwd)
script="$here/scripts/ci-changes.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT HUP INT TERM
cd "$work"
git init -q .
git config user.email t@example.test
git config user.name t
git config commit.gpgsign false

for f in docs/a.md apps/web/app/x.tsx apps/control-plane/src/x.rs apps/agent/src/x.rs apps/cli/src/x.rs \
    apps/desktop/src/x.rs packaging/desktop/x crates/tunnel/src/x.rs crates/windows/src/x.rs packaging/macos/x tests/macos/x.py \
    tests/windows/x.ps1 tests/network-lab/x.sh Cargo.lock rust-toolchain.toml .github/workflows/ci.yml \
    .github/workflows/release.yml scripts/install-linux-desktop-deps.sh infra/ansible/x.yml deploy/compose/prod/x \
    tests/infra/x.sh apps/control-plane/migrations/x.sql scripts/ci-changes.sh apps/android/x.kt apps/ios/x.swift \
    crates/mobile/src/x.rs scripts/mobile/x.sh; do
    mkdir -p "$(dirname "$f")"
    echo base > "$f"
done
git add -A && git commit -q -m base
fails=0
n=0

# run EVENT BEFORE BASE_SHA -> "native desktop"
run() {
    : > "$work/.out"
    EVENT=$1 BEFORE=$2 BASE_SHA=$3 SHA=HEAD GITHUB_OUTPUT="$work/.out" sh "$script"
    printf '%s %s' "$(sed -n 's/^native=//p' "$work/.out")" "$(sed -n 's/^desktop=//p' "$work/.out")"
}
# infra EVENT BEFORE BASE_SHA -> "true|false" (tercera salida: job `infra`)
run_infra() {
    : > "$work/.out"
    EVENT=$1 BEFORE=$2 BASE_SHA=$3 SHA=HEAD GITHUB_OUTPUT="$work/.out" sh "$script"
    sed -n 's/^infra=//p' "$work/.out"
}
# mobile EVENT BEFORE BASE_SHA -> "true|false" (cuarta salida: pruebas de ciclo de vida nativo)
run_mobile() {
    : > "$work/.out"
    EVENT=$1 BEFORE=$2 BASE_SHA=$3 SHA=HEAD GITHUB_OUTPUT="$work/.out" sh "$script"
    sed -n 's/^mobile=//p' "$work/.out"
}
# touch FICHERO...: modifica y confirma; deja la confirmación anterior en $prev
touch_commit() {
    prev=$(git rev-parse HEAD)
    for f in "$@"; do n=$((n + 1)); echo "$n" >> "$f"; done
    git add -A && git commit -q -m c
}
expect() { # descripción esperado obtenido
    if [ "$2" = "$3" ]; then echo "  OK   $1 ($3)"; else echo "  FAIL $1: esperado '$2', obtenido '$3'"; fails=$((fails + 1)); fi
}

for case in \
    "docs/a.md|false false" "apps/web/app/x.tsx|false false" "apps/control-plane/src/x.rs|false false" \
    "tests/network-lab/x.sh|false false" ".github/workflows/release.yml|false false" \
    "apps/agent/src/x.rs|true false" "apps/cli/src/x.rs|true false" "crates/tunnel/src/x.rs|true false" \
    "packaging/macos/x|true false" "tests/macos/x.py|true false" "tests/windows/x.ps1|true false" \
    "Cargo.lock|true false" "apps/desktop/src/x.rs|false true" "crates/windows/src/x.rs|true true" \
    "packaging/desktop/x|true true" "scripts/install-linux-desktop-deps.sh|false true" \
    "rust-toolchain.toml|true true" ".github/workflows/ci.yml|true true"; do
    file=${case%%|*}
    touch_commit "$file"
    expect "push $file" "${case##*|}" "$(run push "$prev" '')"
done

# Varias confirmaciones en un solo push: basta con que una toque código nativo.
touch_commit docs/a.md
first=$prev
touch_commit apps/agent/src/x.rs
touch_commit docs/a.md
expect "push de varias confirmaciones (documentación, agente, documentación)" "true false" "$(run push "$first" '')"

# Borrar y renombrar fuera de una ruta vigilada cuentan igual.
prev=$(git rev-parse HEAD)
git rm -q apps/cli/src/x.rs && git commit -q -m rm
expect "borrar un fichero del CLI" "true false" "$(run push "$prev" '')"
prev=$(git rev-parse HEAD)
git mv apps/agent/src/x.rs docs/moved.md && git commit -q -m mv
expect "mover un fichero del agente a docs/" "true false" "$(run push "$prev" '')"

# Pull request: se compara con la base de la PR.
touch_commit docs/a.md
expect "pull_request solo documentación" "false false" "$(run pull_request '' "$prev")"
touch_commit apps/desktop/src/x.rs
expect "pull_request con escritorio" "false true" "$(run pull_request '' "$prev")"

# Ante la duda, todo.
expect "primer push (base a ceros)" "true true" "$(run push 0000000000000000000000000000000000000000 '')"
expect "push sin base" "true true" "$(run push '' '')"
expect "base que no existe" "true true" "$(run push deadbeefdeadbeefdeadbeefdeadbeefdeadbeef '')"
expect "pull_request sin base" "true true" "$(run pull_request '' '')"
expect "ejecución semanal (schedule)" "true true" "$(run schedule '' '')"
expect "ejecución manual (workflow_dispatch)" "true true" "$(run workflow_dispatch '' '')"
expect "evento desconocido" "true true" "$(run release '' '')"

# Sin cambios entre las dos confirmaciones: nada que ejecutar.
expect "sin diferencias" "false false" "$(run push "$(git rev-parse HEAD)" '')"

# Job `infra`: solo lo que toca la distribución, Ansible, OpenTofu, el ensayo o las migraciones.
for case in \
    "docs/a.md|false" "apps/web/app/x.tsx|false" "apps/control-plane/src/x.rs|false" "apps/agent/src/x.rs|false" \
    "crates/tunnel/src/x.rs|false" "tests/network-lab/x.sh|false" ".github/workflows/release.yml|false" \
    "infra/ansible/x.yml|true" "deploy/compose/prod/x|true" "tests/infra/x.sh|true" \
    "apps/control-plane/migrations/x.sql|true" ".github/workflows/ci.yml|true" "scripts/ci-changes.sh|true"; do
    file=${case%%|*}
    touch_commit "$file"
    expect "infra: push $file" "${case##*|}" "$(run_infra push "$prev" '')"
done
expect "infra: pull_request sin base" "true" "$(run_infra pull_request '' '')"
expect "infra: ejecución manual" "true" "$(run_infra workflow_dispatch '' '')"

# Job `mobile`: solo las apps móviles, su crate y sus scripts, más lo que afecta a todo.
for case in \
    "docs/a.md|false" "apps/web/app/x.tsx|false" "apps/agent/src/x.rs|false" "crates/tunnel/src/x.rs|false" \
    "apps/android/x.kt|true" "apps/ios/x.swift|true" "crates/mobile/src/x.rs|true" "scripts/mobile/x.sh|true" \
    "Cargo.lock|true" ".github/workflows/ci.yml|true"; do
    file=${case%%|*}
    touch_commit "$file"
    expect "mobile: push $file" "${case##*|}" "$(run_mobile push "$prev" '')"
done
expect "mobile: pull_request sin base" "true" "$(run_mobile pull_request '' '')"
expect "mobile: ejecución manual" "true" "$(run_mobile workflow_dispatch '' '')"

[ "$fails" -eq 0 ] && echo "RUTAS DE CI: TODO OK" || { echo "RUTAS DE CI: $fails fallo(s)"; exit 1; }
