#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Lo mismo que el job `check` de CI, salvo la integración con PostgreSQL, que CI ejecuta aparte (apps/control-plane/tests/run.sh).
# `--completo` añade además lo que CI comprueba en otros jobs de Linux: esa integración, cargo deny, pnpm audit y
# govulncheck (scripts/check-completo.sh). Los jobs de macOS, Windows, escritorio e infra solo corren en CI.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in ''|--completo) ;; *) echo "uso: scripts/check.sh [--completo]" >&2; exit 2 ;; esac
if [ "${1:-}" = --completo ]; then scripts/check-completo.sh --herramientas; fi

python3 scripts/check-headers.py
# Puente SSH para compilar iOS: lógica probada con un ssh y un rsync de mentira, sin Mac.
bash tests/mobile/ios-build-check.sh
# Las reglas que deciden qué jobs de plataforma corre la CI: si fallan, se saltan comprobaciones en silencio.
sh tests/ci/changes.sh
# Los crates de lógica pura no dependen de tokio (se prueban sin red); cargo-deny no lo expresa por crate.
sh tests/ci/pure-crates.sh
# Las reglas de clippy del workspace (unwrap, print, dbg, todo) fallan donde deben y se permiten en tests.
sh tests/ci/clippy-lints.sh
# Cada `#[allow]` de Rust lleva su motivo (AGENTS.md); la lista de excepciones previas solo se encoge.
sh tests/ci/allows.sh
# Una dependencia ya declarada en `[workspace.dependencies]` se usa con `workspace = true`; la lista previa solo se encoge.
sh tests/ci/workspace-deps.sh
# Tipografía del panel en rem (respeta el tamaño de letra del navegador).
sh tests/ci/css-units.sh
# Los errores públicos de crates/ implementan Display y std::error::Error; la lista previa solo se encoge.
sh tests/ci/error-types.sh
# Los ids de entidad del control plane son UUID v7; la lista previa solo se encoge.
sh tests/ci/uuid-v7.sh
# El nombre técnico es atenea-one (ADR-042): sin nombres antiguos nuevos; la lista previa solo se encoge.
sh tests/ci/nombre.sh
# Migración de nombres de los paquetes Linux (ADR-042) sobre una raíz temporal, sin systemd ni root.
bash tests/packaging/migrate-names.sh
# `expect(` de producción: permitidos, pero su número no puede crecer (scripts/expect-used.limit).
sh tests/ci/expect-ratchet.sh
# Enlaces e higiene de docs/audit (y la prueba del propio comprobador).
python3 scripts/audit/check-docs.py
sh tests/ci/check-docs.sh
# Manifiesto, SBOM y entorno de release (sin Docker ni red): protegen la cadena de publicación.
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/release -p 'test_*.py'

# Cargo falla en un workspace virtual sin miembros (fase 1); se omite hasta que exista el primero.
if cargo metadata --no-deps --format-version 1 --locked | grep -q '"packages":\[\]'; then
  echo "cargo: workspace sin miembros, omitido"
else
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo test --workspace --locked
  # atenea-one-windows es todo `cfg(windows)`: en Linux el clippy del workspace no lo ve. Con el target instalado se
  # comprueba aquí (clippy solo compila, no enlaza); si falta, lo cubre el job `windows` de CI.
  if rustup target list --installed 2>/dev/null | grep -q '^x86_64-pc-windows-msvc$'; then
    cargo clippy -p atenea-one-windows --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings
  else
    echo "clippy de atenea-one-windows omitido: falta el target x86_64-pc-windows-msvc (lo cubre el job windows de CI)"
  fi
fi

# Workspace de fuzz (excluido del raíz): solo se compila, con la toolchain fijada (no exige nightly ni
# cargo-fuzz). Sin esto un cambio interno puede romper los objetivos sin que nada lo detecte.
cargo check --manifest-path fuzz/Cargo.toml --bins --locked

pnpm install --frozen-lockfile
pnpm -r --if-present run lint
pnpm -r --if-present run typecheck
pnpm -r --if-present run test
pnpm --filter @atenea-one/web run build
pnpm --filter @atenea-one/site run build
pnpm --filter @atenea-one/desktop run build

if [ "${1:-}" = --completo ]; then
  scripts/check-completo.sh
fi
