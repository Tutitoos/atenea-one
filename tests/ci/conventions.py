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


class UuidV7(unittest.TestCase):
    SRC = "apps/control-plane/src/orgs.rs"

    def files(self, body: str) -> dict[str, str]:
        return {**workspace("serde.workspace = true"), self.SRC: body}

    def test_rojo_new_v4_en_produccion(self):
        out = run(repo(self.files("fn f() { let id = Uuid::new_v4(); }"), {}))
        self.assertNotEqual(out.returncode, 0)
        self.assertIn(f"uuid-v7: {self.SRC}", out.stderr)

    def test_verde_now_v7_comentarios_y_pruebas(self):
        body = "// antes: Uuid::new_v4()\nfn f() { Uuid::now_v7(); }\n#[cfg(test)]\nmod t { fn g() { Uuid::new_v4(); } }\n"
        out = run(repo(self.files(body), {}))
        self.assertEqual(out.returncode, 0, out.stderr)

    def test_la_linea_base_tolera_y_solo_encoge(self):
        base = {"uuid-v7": {self.SRC: 1}}
        self.assertEqual(run(repo(self.files("fn f() { Uuid::new_v4(); }"), base)).returncode, 0)
        stale = run(repo(self.files("fn f() { Uuid::now_v7(); }"), base))
        self.assertNotEqual(stale.returncode, 0)
        self.assertIn("la línea base solo encoge", stale.stderr)


if __name__ == "__main__":
    unittest.main()
