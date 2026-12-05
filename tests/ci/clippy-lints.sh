#!/bin/sh
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Prueba las reglas de clippy del workspace (`[workspace.lints]` de Cargo.toml y `clippy.toml`) sobre un crate
# temporal que las copia tal cual: cada macro o método prohibido debe fallar en una librería, y el mismo código
# debe pasar dentro de un test o con el `#![allow]` documentado. Sin red: el crate no tiene dependencias.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/src"
cp "$root/clippy.toml" "$tmp/clippy.toml"
cp "$root/rust-toolchain.toml" "$tmp/" 2>/dev/null || true
python3 - "$root/Cargo.toml" "$tmp/Cargo.toml" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
lints = re.search(r'^\[workspace\.lints\.rust\].*?(?=^\[workspace\.dependencies\])', src, re.S | re.M).group(0)
open(sys.argv[2], 'w').write(
    '[package]\nname = "lintprobe"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
    '[lints]\nworkspace = true\n\n[workspace]\n\n' + lints)
PY

run() { (cd "$tmp" && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$tmp/target}" cargo clippy --offline --all-targets -q -- -D warnings 2>&1); }

# Cada línea: lint esperado | código de producción que lo dispara.
while IFS='|' read -r lint code; do
  printf '%s\n' "pub fn f() { $code }" >"$tmp/src/lib.rs"
  if out=$(run); then echo "clippy no rechaza $lint en una librería" >&2; exit 1; fi
  echo "$out" | grep -q "$lint" || { echo "falló, pero no por $lint:" >&2; echo "$out" >&2; exit 1; }
  echo "  ok   rechaza $lint"
done <<'EOF'
unwrap_used|let _ = "1".parse::<u8>().unwrap();
print_stdout|println!("x");
print_stderr|eprintln!("x");
dbg_macro|dbg!(1);
todo|todo!();
unimplemented|unimplemented!();
panic|panic!("x");
disallowed_methods|let _ = std::fs::rename("a", "b");
EOF

# Las pruebas quedan exentas por clippy.toml.
cat >"$tmp/src/lib.rs" <<'EOF'
pub fn f() -> u8 { 1 }
#[cfg(test)]
mod tests {
    #[test]
    fn t() { let n: u8 = "1".parse().unwrap(); println!("{n}"); dbg!(n); if n == 0 { panic!("x"); } assert_eq!(super::f(), n); }
}
EOF
run >/dev/null || { echo "clippy rechaza código de pruebas permitido" >&2; run >&2; exit 1; }
echo "  ok   permite unwrap, panic!, println! y dbg! en tests"

# El silenciamiento en el ámbito mínimo sigue funcionando.
printf '%s\n' '#![allow(clippy::print_stdout)] // salida intencionada' 'pub fn f() { println!("x"); }' >"$tmp/src/lib.rs"
run >/dev/null || { echo "el #![allow] documentado no silencia la regla" >&2; exit 1; }
echo "  ok   el #![allow] con motivo silencia la regla"

# `#[expect]` con motivo exime el helper de reemplazo duradero y falla si deja de hacer falta (la lista solo se encoge).
printf '%s\n' '#[expect(clippy::disallowed_methods, reason = "helper")]' 'pub fn f() { let _ = std::fs::rename("a", "b"); }' >"$tmp/src/lib.rs"
run >/dev/null || { echo "#[expect] con motivo no exime rename" >&2; run >&2; exit 1; }
printf '%s\n' '#[expect(clippy::disallowed_methods, reason = "helper")]' 'pub fn f() {}' >"$tmp/src/lib.rs"
if run >/dev/null; then echo "un #[expect] ya innecesario no falla" >&2; exit 1; fi
echo "  ok   #[expect] exime rename y falla cuando sobra"

# `crates/mobile` no puede usar `[lints] workspace = true` (UniFFI genera `unsafe`) y `crates/windows` solo permite
# `unsafe` donde lo declara: su copia de las reglas de clippy no debe divergir de la del workspace.
python3 - "$root" <<'PY'
import sys, tomllib
root = sys.argv[1]
ws = tomllib.load(open(f"{root}/Cargo.toml", "rb"))["workspace"]["lints"]["clippy"]
for crate in ("mobile", "windows"):
    copy = tomllib.load(open(f"{root}/crates/{crate}/Cargo.toml", "rb"))["lints"]["clippy"]
    if ws != copy:
        sys.exit(f"crates/{crate} [lints.clippy] diverge del workspace: {copy} != {ws}")
PY
echo "  ok   crates/mobile y crates/windows repiten las reglas del workspace"
echo "clippy-lints: ok"
