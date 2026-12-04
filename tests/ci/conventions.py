#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Pruebas de scripts/check-conventions.py sobre repositorios mínimos en un directorio temporal.

Cada regla: rojo (una infracción fuera de la línea base falla), verde (el código que la sigue pasa) y la línea base
solo encoge (una unidad que ya cumple falla). Sin ellas, una regla rota se vería igual que una que todos cumplen.
"""
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[2] / "scripts" / "check-conventions.py"


def repo(files: dict[str, str], baseline: dict) -> pathlib.Path:
    root = pathlib.Path(tempfile.mkdtemp())
    for name, text in {**files, "scripts/conventions-baseline.json": json.dumps(baseline)}.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return root


def run(root: pathlib.Path) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, str(SCRIPT), "--root", str(root)], capture_output=True, text=True)


def workspace(member_deps: str) -> dict[str, str]:
    return {
        "Cargo.toml": '[workspace]\nmembers = ["crates/a"]\n[workspace.dependencies]\nserde = { version = "1", features = ["derive"] }\n',
        "crates/a/Cargo.toml": f'[package]\nname = "a"\n[dependencies]\n{member_deps}\n',
    }


class WorkspaceDeps(unittest.TestCase):
    def test_rojo_version_propia_de_una_dependencia_del_workspace(self):
        out = run(repo(workspace('serde = "1"'), {}))
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("workspace-deps: crates/a serde", out.stderr)

    def test_rojo_tambien_en_dependencias_de_destino(self):
        files = workspace("")
        files["crates/a/Cargo.toml"] += '[target.\'cfg(unix)\'.dependencies]\nserde = "1"\n'
        self.assertNotEqual(run(repo(files, {})).returncode, 0)

    def test_verde_herencia_y_dependencias_que_el_workspace_no_declara(self):
        out = run(repo(workspace('serde.workspace = true\nrand = "0.9"'), {}))
        self.assertEqual(out.returncode, 0, out.stderr)

    def test_la_linea_base_tolera_lo_que_ya_incumplia(self):
        out = run(repo(workspace('serde = "1"'), {"workspace-deps": {"crates/a serde": 1}}))
        self.assertEqual(out.returncode, 0, out.stderr)

    def test_la_linea_base_solo_encoge(self):
        out = run(repo(workspace("serde.workspace = true"), {"workspace-deps": {"crates/a serde": 1}}))
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("la línea base solo encoge", out.stderr)

    def test_el_repositorio_real_pasa(self):
        out = subprocess.run([sys.executable, str(SCRIPT)], capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)


if __name__ == "__main__":
    unittest.main()
