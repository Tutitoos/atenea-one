#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Cada `#[allow(..)]` o `#![allow(..)]` de Rust lleva su motivo en una línea (AGENTS.md).

Vale `// motivo` al final de la línea, un comentario `//` en la línea de encima, o `reason = "..."`. Convention:
AGENTS.md, «Los silenciamientos van en el ámbito mínimo y con el motivo en una línea».
Los ficheros que ya incumplían la regla están en `scripts/allows-baseline.txt` y esa lista solo puede encogerse:
el script falla si un fichero de la lista ya cumple. Uso: check-allows.py [--self-test]
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASELINE = ROOT / "scripts" / "allows-baseline.txt"
ALLOW = re.compile(r"#!?\[allow\(")


def violations(text: str) -> list[int]:
    """Líneas (1-based) con un `allow` sin motivo."""
    lines = text.splitlines()
    bad = []
    for i, line in enumerate(lines):
        match = ALLOW.search(line)
        if not match or line.lstrip().startswith("//"):
            continue
        end = i
        while ")]" not in lines[end] and end + 1 < len(lines):
            end += 1
        attribute = "\n".join(lines[i : end + 1])
        has_reason = "reason =" in attribute or "//" in lines[end].split(")]", 1)[1] or (
            i > 0 and lines[i - 1].lstrip().startswith("//")
        )
        if not has_reason:
            bad.append(i + 1)
    return bad


def self_test() -> None:
    assert violations("#![allow(dead_code)]") == [1]
    assert violations("#![allow(dead_code)] // se usa por FFI") == []
    assert violations("// se usa por FFI\n#[allow(dead_code)]") == []
    assert violations('#[allow(dead_code, reason = "FFI")]') == []
    assert violations("#[allow(\n    dead_code,\n)]\nfn f() {}") == [1]
    assert violations("// #[allow(dead_code)]") == []
    print("check-allows: autoprueba ok")


def main() -> int:
    if "--self-test" in sys.argv:
        self_test()
        return 0
    baseline = {line.strip() for line in BASELINE.read_text().splitlines() if line.strip() and not line.startswith("#")}
    files = subprocess.check_output(["git", "ls-files", "*.rs"], cwd=ROOT, text=True).split()
    broken = {f for f in files if violations((ROOT / f).read_text())}
    new = sorted(broken - baseline)
    stale = sorted(baseline - broken)
    for f in new:
        lines = ", ".join(map(str, violations((ROOT / f).read_text())))
        print(f"{f}:{lines}: `#[allow]` sin motivo; añade `// motivo` (Convention: AGENTS.md)", file=sys.stderr)
    for f in stale:
        print(f"{f}: ya cumple; quítalo de scripts/allows-baseline.txt (la lista solo se encoge)", file=sys.stderr)
    if new or stale:
        return 1
    print(f"check-allows: ok ({len(baseline)} ficheros en la lista base)")
    return 0


sys.exit(main())
