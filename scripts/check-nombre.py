#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""El nombre técnico es `atenea-one` (ADR-042): no aparecen nombres `atenea` nuevos.

Cuenta, por fichero, `atenea` y `ATENEA_` que no sigan de `-one`, `_one`, `.one` ni `_ONE`. Lo que se queda para
siempre está en `scripts/nombre-permitidos.txt`; los recuentos previos al cambio, en `scripts/nombre-baseline.txt`,
que solo se encoge: falla si un recuento sube y también si baja sin actualizar la lista (`--shrink` la actualiza).
Uso: check-nombre.py [--self-test | --shrink]
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ALLOWED = ROOT / "scripts" / "nombre-permitidos.txt"
BASELINE = ROOT / "scripts" / "nombre-baseline.txt"
NAME = re.compile(r"(?<![a-z])atenea(?![-_.]?one(?![a-z]))|ATENEA_(?!ONE(?![A-Z]))")
HEADER = (
    "# Copyright 2026 Tutitoos\n# SPDX-License-Identifier: Apache-2.0\n"
    "# <recuento> <ruta>; solo se encoge (scripts/check-nombre.py --shrink). Excepción: la compatibilidad temporal de la\n"
    "# versión de transición (ADR-042, fases 3 a 10 de renombrar-a-atenea-one) la sube a mano en su PR; la retirada la quita.\n"
)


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


def read_baseline() -> dict[str, int]:
    base = {}
    for line in BASELINE.read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            n, f = line.split(" ", 1)
            base[f] = int(n)
    return base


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
    found, base = counts(), read_baseline()
    grew = sorted(f for f, n in found.items() if n > base.get(f, 0))
    tokens = allowed()[0]
    for f in grew:
        lines = [str(i) for i, line in enumerate((ROOT / f).read_text().splitlines(), 1) if count(line, tokens)]
        print(
            f"{f}:{','.join(lines)}: {found[f]} nombres `atenea` (lista base: {base.get(f, 0)}); usa `atenea-one` "
            "o, si debe quedarse, añádelo con su motivo a scripts/nombre-permitidos.txt (ADR-042); "
            "si solo se ha movido el fichero, mueve su línea en scripts/nombre-baseline.txt",
            file=sys.stderr,
        )
    if grew:
        return 1
    shrunk = sorted(f for f, n in base.items() if found.get(f, 0) < n)
    if "--shrink" in sys.argv:
        BASELINE.write_text(HEADER + "".join(f"{n} {f}\n" for f, n in sorted(found.items())))
        print(f"check-nombre: lista base actualizada ({len(shrunk)} ficheros encogidos)")
        return 0
    for f in shrunk:
        print(f"{f}: baja de {base[f]} a {found.get(f, 0)}; ejecuta scripts/check-nombre.py --shrink", file=sys.stderr)
    if shrunk:
        return 1
    print(f"check-nombre: ok ({sum(base.values())} nombres pendientes en {len(base)} ficheros)")
    return 0


sys.exit(main())
