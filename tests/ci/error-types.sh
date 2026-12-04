#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba `scripts/check-error-types.py`: pasa en el repositorio, acepta un error con Display y Error, rechaza uno sin
# ellos y rechaza una entrada de la lista base que ya cumple (la lista solo puede encogerse).
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
python3 "$root/scripts/check-error-types.py"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts" "$tmp/crates/a/src"
cp "$root/scripts/check-error-types.py" "$tmp/scripts/"
printf '# vacía\n' >"$tmp/scripts/error-types-baseline.txt"
cd "$tmp"
git init -q
check() { git add -A && python3 scripts/check-error-types.py >/dev/null 2>&1; }

cat >crates/a/src/lib.rs <<'EOF'
pub enum GoodError { A }
impl std::fmt::Display for GoodError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("a") }
}
impl std::error::Error for GoodError {}
EOF
check || { echo "rechaza un error con Display y Error" >&2; exit 1; }

printf 'pub enum BadError { A }\n' >>crates/a/src/lib.rs
if check; then echo "check-error-types.py no rechaza un error sin Display ni Error" >&2; exit 1; fi

printf 'crates/a/src/lib.rs:BadError\n' >>scripts/error-types-baseline.txt
check || { echo "no acepta una entrada de la lista base" >&2; exit 1; }
printf 'pub enum GoodError { A }\nimpl std::fmt::Display for GoodError {\n    fn fmt(&self, f: &mut std::fmt::Formatter<\x27_>) -> std::fmt::Result { f.write_str("a") }\n}\nimpl std::error::Error for GoodError {}\npub enum BadError { A }\nimpl std::fmt::Display for BadError {\n    fn fmt(&self, f: &mut std::fmt::Formatter<\x27_>) -> std::fmt::Result { f.write_str("b") }\n}\nimpl std::error::Error for BadError {}\n' >crates/a/src/lib.rs
if check; then echo "check-error-types.py acepta una entrada de la lista base que ya cumple" >&2; exit 1; fi
echo "error-types: ok"
