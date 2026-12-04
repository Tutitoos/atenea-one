#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Una dependencia que ya está en `[workspace.dependencies]` se usa con `dep.workspace = true`.

Convention: la versión vive en un solo sitio (Cargo.toml raíz); repetirla en cada crate deja que diverjan en silencio
(`deny.toml` solo avisa de versiones duplicadas ya resueltas). Se permite añadir `features` además de `workspace = true`.
Las entradas anteriores a la regla están en `scripts/workspace-deps-baseline.txt` (`crate/Cargo.toml:dep`) y esa lista
solo puede encogerse: el script falla si una entrada ya cumple. Uso: check-workspace-deps.py [--root DIR]
"""
import argparse
import sys
import tomllib
from pathlib import Path

SECTIONS = ("dependencies", "dev-dependencies", "build-dependencies")


def declared(manifest: dict) -> dict:
    """Todas las tablas de dependencias del manifiesto, incluidas las de `[target.*]`."""
    tables = [manifest.get(s, {}) for s in SECTIONS]
    for target in manifest.get("target", {}).values():
        tables += [target.get(s, {}) for s in SECTIONS]
    return {name: spec for table in tables for name, spec in table.items()}


def broken_units(root: Path) -> set[str]:
    workspace = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]
    shared = set(workspace.get("dependencies", {}))
    units = set()
    for member in workspace["members"]:
        path = f"{member}/Cargo.toml"
        for name, spec in declared(tomllib.loads((root / path).read_text())).items():
            if name in shared and not (isinstance(spec, dict) and spec.get("workspace") is True):
                units.add(f"{path}:{name}")
    return units


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    root = parser.parse_args().root
    lines = (root / "scripts" / "workspace-deps-baseline.txt").read_text().splitlines()
    baseline = {line.strip() for line in lines if line.strip() and not line.startswith("#")}
    broken = broken_units(root)
    for unit in sorted(broken - baseline):
        print(f"{unit}: ya está en [workspace.dependencies]; usa `{unit.split(':')[1]}.workspace = true`", file=sys.stderr)
    for unit in sorted(baseline - broken):
        print(f"{unit}: ya cumple; quítalo de scripts/workspace-deps-baseline.txt (la lista solo se encoge)", file=sys.stderr)
    if broken != baseline:
        return 1
    print(f"check-workspace-deps: ok ({len(baseline)} entradas en la lista base)")
    return 0


sys.exit(main())
