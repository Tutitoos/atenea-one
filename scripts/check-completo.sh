#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Lo que CI comprueba en Linux y `scripts/check.sh` no: la integración del control plane con PostgreSQL real, `cargo deny`
# y `pnpm audit` (job `supply-chain`) y `govulncheck` sobre apps/desktop (job `desktop`). Se lanza con
# `scripts/check.sh --completo` (que antes hace todo lo de `check.sh`) o suelto. Necesita red, Docker (o
# ATENEA_ONE_TEST_DATABASE_URL) y las herramientas instaladas: si falta una, falla en vez de omitirla. Las versiones y
# banderas repiten las de .github/workflows/ci.yml.
# No cubre los jobs de macOS, Windows ni `infra`, ni el resto del de escritorio: solo corren en CI (docs/operations/ci.md).
set -euo pipefail
cd "$(dirname "$0")/.."

need() { command -v "$1" >/dev/null || { echo "falta $1: $2" >&2; exit 1; }; }
need cargo-deny 'cargo install cargo-deny --locked'
need go 'instala Go (la versión la fija apps/desktop/go.mod)'
# `check.sh --completo` lo llama primero así, para no gastar minutos de pruebas antes de descubrir que falta algo.
[ "${1:-}" = --herramientas ] && exit 0

apps/control-plane/tests/run.sh
cargo deny --all-features check advisories bans licenses sources
pnpm audit --prod
(
  cd apps/desktop
  go install golang.org/x/vuln/cmd/govulncheck@v1.9.0
  "$(go env GOPATH)/bin/govulncheck" -tags production ./...
)
