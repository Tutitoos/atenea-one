#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Tipografía de las apps (panel y escritorio) en rem: un `font-size` (o el tamaño de `font:`) en px ignora el tamaño de letra que la
persona eligió en su navegador. Vale también para las clases de Tailwind con tamaño arbitrario en px (`text-[13px]`) de los `.tsx`.
El espaciado, bordes y anchuras pueden seguir en px. `CHECK_CSS_ROOT` cambia el árbol."""
import os, pathlib, re, sys

root = pathlib.Path(os.environ.get("CHECK_CSS_ROOT") or pathlib.Path(__file__).resolve().parent.parent)
PX = re.compile(r"(?:^|[;{\s])(?:font-size\s*:\s*[\d.]+px|font\s*:[^;]*?\s[\d.]+px)")
TW_PX = re.compile(r"(?<![\w-])text-\[[\d.]+px\]")
bad = []
for css in sorted((root / "apps").glob("*/app/**/*.css")):
    for number, line in enumerate(css.read_text().splitlines(), 1):
        if PX.search(line):
            bad.append(f"{css.relative_to(root)}:{number}: {line.strip()}")
for tsx in sorted((root / "apps").glob("*/app/**/*.tsx")):
    for number, line in enumerate(tsx.read_text().splitlines(), 1):
        if TW_PX.search(line):
            bad.append(f"{tsx.relative_to(root)}:{number}: {line.strip()}")
if bad:
    sys.exit("Tamaños de letra en px (usa rem):\n" + "\n".join(bad))
