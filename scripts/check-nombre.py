#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""El nombre técnico es `atenea-one` (ADR-042): no aparecen nombres `atenea` nuevos.

Cuenta, por fichero, `atenea` y `ATENEA_` que no sigan de `-one`, `_one`, `.one` ni `_ONE`, y falla si encuentra
alguno. Lo que se queda para siempre está en `scripts/nombre-permitidos.txt`, con su motivo.
Uso: check-nombre.py [--self-test]
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ALLOWED = ROOT / "scripts" / "nombre-permitidos.txt"
NAME = re.compile(r"(?<![a-z])atenea(?![-_.]?one(?![a-z]))|ATENEA_(?!ONE(?![A-Z]))")
def count(text: str, tokens: list[str]) -> int:
    for token in tokens:
        text = text.replace(token, "")
    return len(NAME.findall(text))


def allowed() -> tuple[list[str], list[str]]:
    tokens, paths = [], []
    for line in ALLOWED.read_text().splitlines():
        kind, _, value = line.partition(" ")
        if kind == "token":
            tokens.append(value)
        elif kind == "ruta":
            paths.append(value)
    return tokens, paths


def counts() -> dict[str, int]:
    tokens, paths = allowed()
    files = subprocess.check_output(["git", "ls-files", "-co", "--exclude-standard"], cwd=ROOT, text=True).splitlines()
    found = {}
    for f in files:
        path = ROOT / f
        if any(f.startswith(p) for p in paths) or path.is_symlink() or not path.is_file():
            continue
        try:
            text = path.read_text()
        except UnicodeDecodeError:
            continue
        if n := count(text, tokens):
            found[f] = n
    return found


def self_test() -> None:
    assert count("atenea atenea-cli ATENEA_CP_X /etc/atenea", []) == 4
    assert count("atenea-one atenea_one_core ATENEA_ONE_X atenea.one ai-atenea-one", []) == 0
    assert count("atenea-oneself atenea_onex ATENEA_ONEX", []) == 3
    assert count("Atenea One, AteneaOne, ATENEA-DESKTOP-VERSION-FLAG-1", []) == 0
    assert count("one.atenea.spike ALPN atenea-relay/2", ["one.atenea.", "atenea-relay/2"]) == 0
    print("check-nombre: autoprueba ok")


def main() -> int:
    if "--self-test" in sys.argv:
        self_test()
        return 0
    found = counts()
    tokens = allowed()[0]
    for f in sorted(found):
        lines = [str(i) for i, line in enumerate((ROOT / f).read_text().splitlines(), 1) if count(line, tokens)]
        print(
            f"{f}:{','.join(lines)}: {found[f]} nombres `atenea`; usa `atenea-one` o, si debe quedarse, añádelo con su "
            "motivo a scripts/nombre-permitidos.txt (ADR-042)",
            file=sys.stderr,
        )
    if found:
        return 1
    print("check-nombre: ok")
    return 0


sys.exit(main())
