#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Los crates de lógica pura no arrastran un runtime de E/S (tokio, mio, socket2) ni en dependencias transitivas.

Lo exige el diseño (protocolo, criptografía y relay-core se prueban y se fuzzean sin red) y cargo-deny no sabe
expresarlo por crate. Uso: check-pure-crates.py [--pure CRATE ...]  (por defecto, la lista de abajo).
"""
import argparse
import json
import subprocess
import sys

PURE = ["atenea-one-protocol", "atenea-one-crypto", "atenea-one-identity", "atenea-one-policies", "atenea-one-relay-core"]
IO_RUNTIMES = {"tokio", "mio", "socket2", "async-std", "smol"}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--pure", nargs="+", default=PURE)
    args = parser.parse_args()
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
    names = {p["id"]: p["name"] for p in meta["packages"]}
    graph = {n["id"]: [d["pkg"] for d in n["deps"] if any(k["kind"] != "dev" for k in d["dep_kinds"])] for n in meta["resolve"]["nodes"]}
    by_name = {names[i]: i for i in graph}
    bad = []
    for crate in args.pure:
        if crate not in by_name:
            sys.exit(f"{crate}: no es un crate del workspace")
        seen, stack = set(), [by_name[crate]]
        while stack:
            pkg = stack.pop()
            if pkg in seen:
                continue
            seen.add(pkg)
            stack.extend(graph[pkg])
        bad += [f"{crate} depende de {names[p]}" for p in seen if names[p] in IO_RUNTIMES]
    if bad:
        sys.exit("crates puros con runtime de E/S:\n  " + "\n  ".join(sorted(bad)))
    print(f"crates puros: correctos ({len(args.pure)})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
