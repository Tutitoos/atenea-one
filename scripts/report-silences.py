#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Inventario de lo que hoy se silencia: listas base, límite de `expect`, supresiones de ESLint y atributos de Rust.

Solo informa (no falla): cada lista ya falla por su cuenta si crece o si una entrada sobra. Sirve para la revisión
trimestral de docs/operations/plan-convenciones-deterministas.md (Fase 5): qué reglas se silencian más y cuáles
retirar o afinar. Uso: scripts/report-silences.py
"""
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def entries(path: Path) -> int:
    return sum(1 for line in path.read_text().splitlines() if line.strip() and not line.startswith("#"))


def tracked(*suffixes: str) -> list[Path]:
    out = subprocess.check_output(["git", "ls-files"], cwd=ROOT, text=True).splitlines()
    return [ROOT / f for f in out if f.endswith(suffixes)]


def main() -> None:
    print("Listas base (entradas):")
    for path in sorted((ROOT / "scripts").glob("*-baseline.txt")):
        print(f"  {path.name:34} {entries(path)}")
    print(f"  {'expect-used.limit':34} {(ROOT / 'scripts/expect-used.limit').read_text().strip()}")

    suppressions = json.loads((ROOT / "apps/web/eslint-suppressions.json").read_text())
    by_rule: dict[str, int] = {}
    for rules in suppressions.values():
        for rule, data in rules.items():
            by_rule[rule] = by_rule.get(rule, 0) + data["count"]
    print(f"\nESLint, eslint-suppressions.json ({len(suppressions)} ficheros):")
    for rule, n in sorted(by_rule.items(), key=lambda kv: -kv[1]):
        print(f"  {rule:34} {n}")

    patterns = {
        "#[allow]/#![allow]": r"#!?\[allow\(",
        "#[expect]/#![expect]": r"#!?\[expect\(",
        "eslint-disable": r"eslint-disable",
    }
    counts = dict.fromkeys(patterns, 0)
    for path in tracked(".rs", ".ts", ".tsx", ".js"):
        text = path.read_text(errors="ignore")
        is_js = path.suffix != ".rs"
        for name, pattern in patterns.items():
            if name.startswith("eslint") == is_js:
                counts[name] += len(re.findall(pattern, text))
    print("\nAtributos y directivas en el código (incluye pruebas):")
    for name, n in counts.items():
        print(f"  {name:34} {n}")


if __name__ == "__main__":
    main()
