#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Convenciones del repositorio que ni clippy, ni cargo-deny ni ESLint expresan (ver la tabla de AGENTS.md).

Cada regla cuenta sus infracciones por unidad (un manifiesto y una dependencia, un fichero) y las compara con
`scripts/conventions-baseline.json`: el código que ya las incumplía el día que se añadió la regla. La línea base solo
encoge: una infracción nueva falla, y una unidad de la línea base que ya no incumple también falla (hay que quitarla).
Uso: check-conventions.py [--root DIR]  (por defecto, la raíz del repositorio). Pruebas: tests/ci/conventions.py.
"""
import argparse
import json
import pathlib
import sys
import tomllib

DEP_SECTIONS = ("dependencies", "dev-dependencies", "build-dependencies")


def workspace_deps(root: pathlib.Path) -> dict[str, int]:
    """Una dependencia que el workspace ya declara se hereda con `workspace = true`, no con versión propia."""
    ws = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]
    declared = set(ws.get("dependencies", {}))
    found: dict[str, int] = {}
    for member in ws["members"]:
        manifest = tomllib.loads((root / member / "Cargo.toml").read_text())
        tables = [manifest.get(s, {}) for s in DEP_SECTIONS]
        tables += [t.get(s, {}) for t in manifest.get("target", {}).values() for s in DEP_SECTIONS]
        for table in tables:
            for name, spec in table.items():
                inherited = isinstance(spec, dict) and spec.get("workspace") is True
                if name in declared and not inherited:
                    found[f"{member} {name}"] = found.get(f"{member} {name}", 0) + 1
    return found


def uuid_v7(root: pathlib.Path) -> dict[str, int]:
    """El control plane genera ids de entidad con `Uuid::now_v7()` (docs/protocol/signed-config-v1.md), no `new_v4`.

    Solo `src/` y solo hasta el primer `#[cfg(test)]`: las pruebas usan v4 sin consecuencias.
    """
    found: dict[str, int] = {}
    for path in sorted((root / "apps/control-plane/src").rglob("*.rs")):
        production = path.read_text().split("#[cfg(test)]")[0]
        code = "\n".join(line for line in production.splitlines() if not line.lstrip().startswith("//"))
        if count := code.count("Uuid::new_v4("):
            found[path.relative_to(root).as_posix()] = count
    return found


RULES = {
    "workspace-deps": (
        workspace_deps,
        "declara la dependencia con `<nombre>.workspace = true` (versión y funciones en [workspace.dependencies] de Cargo.toml). "
        "Convención: AGENTS.md, tabla de convenciones comprobadas.",
    ),
    "uuid-v7": (
        uuid_v7,
        "usa `Uuid::now_v7()`. Si necesitas un valor aleatorio sin orden temporal (un secreto, no un id), "
        "no es un id de entidad: añade la excepción a la línea base con el motivo en el mensaje de la PR. "
        "Convención: AGENTS.md y docs/protocol/signed-config-v1.md.",
    ),
}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=pathlib.Path, default=pathlib.Path(__file__).resolve().parent.parent)
    root = parser.parse_args().root
    baseline = json.loads((root / "scripts" / "conventions-baseline.json").read_text())
    problems = []
    for rule, (check, message) in RULES.items():
        found, allowed = check(root), baseline.get(rule, {})
        for unit, count in sorted(found.items()):
            if count > allowed.get(unit, 0):
                problems.append(f"{rule}: {unit} ({count}): {message}")
        for unit, count in sorted(allowed.items()):
            if found.get(unit, 0) < count:
                problems.append(f"{rule}: {unit} ya cumple la regla: quítalo de scripts/conventions-baseline.json (la línea base solo encoge)")
    if problems:
        sys.exit("\n".join(problems))
    print(f"convenciones: correctas ({len(RULES)} reglas)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
