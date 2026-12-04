#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Los ids de entidad del control plane se crean con `Uuid::now_v7()`, no con `Uuid::new_v4()`.

Convention: docs/protocol/signed-config-v1.md fija UUID v7 para `network_id` y `device_id` (ordenables por tiempo, sin
revelar nada más). Solo se mira `apps/control-plane/src` y solo hasta el primer `#[cfg(test)]`; las pruebas usan v4.
Un valor aleatorio que no es un id de entidad entra en `scripts/uuid-v7-baseline.txt` (`ruta:n`, n = usos) con el motivo
en la PR; la lista solo puede encogerse: el script falla si una entrada ya cumple. Uso: check-uuid-v7.py [--root DIR]
"""
import argparse
import sys
from pathlib import Path

NEEDLE = "Uuid::new_v4("


def counts(root: Path) -> dict[str, int]:
    found = {}
    for path in sorted((root / "apps/control-plane/src").rglob("*.rs")):
        production = path.read_text().split("#[cfg(test)]")[0]
        code = "\n".join(line for line in production.splitlines() if not line.lstrip().startswith("//"))
        if n := code.count(NEEDLE):
            found[path.relative_to(root).as_posix()] = n
    return found


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    root = parser.parse_args().root
    lines = (root / "scripts" / "uuid-v7-baseline.txt").read_text().splitlines()
    baseline = {}
    for line in (l.strip() for l in lines if l.strip() and not l.startswith("#")):
        path, n = line.rsplit(":", 1)
        baseline[path] = int(n)
    found, bad = counts(root), False
    for path, n in sorted(found.items()):
        if n > baseline.get(path, 0):
            print(f"{path}: {n} uso(s) de {NEEDLE[:-1]}; usa `Uuid::now_v7()` (docs/protocol/signed-config-v1.md)", file=sys.stderr)
            bad = True
    for path, n in sorted(baseline.items()):
        if found.get(path, 0) < n:
            print(f"{path}: ya cumple; quítalo o bájalo en scripts/uuid-v7-baseline.txt (la lista solo se encoge)", file=sys.stderr)
            bad = True
    if bad:
        return 1
    print(f"check-uuid-v7: ok ({len(baseline)} entradas en la lista base)")
    return 0


sys.exit(main())
