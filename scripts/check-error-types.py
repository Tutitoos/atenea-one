#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Un `pub enum`/`pub struct` de `crates/` llamado `*Error` implementa `Display` y `std::error::Error`.

Convention: ejemplo `crates/crypto/src/vault.rs` (`VaultError`). Un error público sin esos `impl` no se puede mostrar
ni encadenar con `?` hacia `Box<dyn Error>`. Las apps quedan fuera: su `ApiError` es el cuerpo de una respuesta HTTP. Los tipos anteriores a la regla están en `scripts/error-types-baseline.txt`
(`ruta:Tipo`) y esa lista solo puede encogerse: el script falla si un tipo de la lista ya cumple.
Uso: check-error-types.py [--root DIR]
"""
import argparse
import re
import subprocess
import sys
from pathlib import Path

DECLARATION = re.compile(r"^pub (?:enum|struct) (\w+Error)\b", re.M)


def missing(text: str, name: str) -> bool:
    """`True` si falta `impl Display for Name` o `impl Error for Name` en el mismo fichero."""
    display = re.search(rf"impl(?:<[^>]*>)?\s+(?:std::|core::)?(?:fmt::)?Display\s+for\s+{name}\b", text)
    error = re.search(rf"impl(?:<[^>]*>)?\s+(?:std::|core::)?(?:error::)?Error\s+for\s+{name}\b", text)
    return not (display and error)


def broken_units(root: Path) -> set[str]:
    tracked = subprocess.check_output(["git", "ls-files", "*.rs"], cwd=root, text=True).split()
    files = [f for f in tracked if f.startswith("crates/") and "/src/" in f]
    units = set()
    for path in files:
        text = (root / path).read_text()
        units |= {f"{path}:{name}" for name in DECLARATION.findall(text) if missing(text, name)}
    return units


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    root = parser.parse_args().root
    lines = (root / "scripts" / "error-types-baseline.txt").read_text().splitlines()
    baseline = {line.strip() for line in lines if line.strip() and not line.startswith("#")}
    broken = broken_units(root)
    for unit in sorted(broken - baseline):
        print(f"{unit.replace(':', ': `')}` no implementa Display y std::error::Error (Convention: crates/crypto/src/vault.rs)", file=sys.stderr)
    for unit in sorted(baseline - broken):
        print(f"{unit}: ya cumple; quítalo de scripts/error-types-baseline.txt (la lista solo se encoge)", file=sys.stderr)
    if broken != baseline:
        return 1
    print(f"check-error-types: ok ({len(baseline)} tipos en la lista base)")
    return 0


sys.exit(main())
