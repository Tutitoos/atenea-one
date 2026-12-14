# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""packaging/macos/migrate-names (ADR-042) sobre una raíz temporal: sin privilegios, sin launchctl y sin tocar el equipo.
Se ejecuta en Linux y en el job `macos`; la prueba con launchd real está en smoke.py."""
import os
from pathlib import Path
import plistlib
import shutil
import stat
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "packaging/macos/migrate-names"
NET = "77777777-7777-4777-8777-777700000001"
OLD = "/Library/Application Support/Atenea"
NEW = "/Library/Application Support/Atenea One"


def agent(base, run):
    return (f'interface = "utun"\nipc_socket = "{run}/00000001/control.sock"\n'
            f"noise_key_file = '{base}/networks/{NET}/device/noise.key'\nother = \"/Library/Application Support/Ateneas/x\"\n")


def plist(base, launcher):
    return {"Label": "one.atenea.network.00000001", "ProgramArguments": [launcher, NET, f"{base}/networks"],
            "KeepAlive": {"PathState": {f"{base}/networks/{NET}/device/agent.toml": True}},
            "StandardOutPath": f"{base}/networks/{NET}/device/agent.log"}


class MigrateNames(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def old_install(self, name="raiz"):
        """Instalación 0.1.45 sintética (el paquete nuevo ya dejó sus binarios en /Library/Atenea One/bin)."""
        root = Path(self.tmp.name) / name
        device = root / OLD[1:] / "networks" / NET / "device"
        device.mkdir(parents=True)
        (device / "noise.key").write_text("clave")
        (device / "agent.toml").write_text(agent(OLD, "/var/run/atenea"))
        (device / "agent.toml").chmod(0o600)
        (root / OLD[1:] / "agent.toml").write_text(agent(OLD, "/var/run/atenea"))
        daemons = root / "Library/LaunchDaemons"
        daemons.mkdir(parents=True)
        (daemons / "one.atenea.network.00000001.plist").write_bytes(
            plistlib.dumps(plist(OLD, "/Library/Atenea/bin/atenea-launchd.sh")))
        (daemons / "one.atenea.network.ffffffff.plist").write_bytes(plistlib.dumps({"Label": "ajeno"}))
        for name in ("atenea", "atenea-agent", "atenea-launchd.sh"):
            (root / "Library/Atenea/bin").mkdir(parents=True, exist_ok=True)
            (root / "Library/Atenea/bin" / name).write_text("viejo")
        (root / "Library/Atenea One/bin").mkdir(parents=True)
        (root / "etc/paths.d").mkdir(parents=True)
        (root / "etc/paths.d/atenea").write_text("/Library/Atenea/bin\n")
        (root / "var/run/atenea/00000001").mkdir(parents=True)
        return root

    def migrate(self, root, *extra):
        return subprocess.run(["/bin/sh", str(SCRIPT), *extra, "--root", str(root)], capture_output=True, text=True)

    def snapshot(self, root):
        found = {}
        for path in sorted(root.rglob("*")):
            key = str(path.relative_to(root))
            if path.is_symlink():
                found[key] = ("enlace", os.readlink(path))
            elif path.is_dir():
                found[key] = ("dir",)
            elif path.suffix == ".plist":
                found[key] = ("plist", plistlib.loads(path.read_bytes()))
            else:
                found[key] = ("fichero", stat.S_IMODE(path.stat().st_mode), path.read_text())
        return found

    def migrated(self):
        root = self.old_install()
        result = self.migrate(root)
        self.assertEqual(result.returncode, 0, result.stderr)
        return root

    def test_state_moves_and_old_paths_become_links(self):
        root = self.migrated()
        self.assertEqual(os.readlink(root / OLD[1:]), "Atenea One")
        self.assertEqual(os.readlink(root / "Library/Atenea"), "Atenea One")
        device = root / NEW[1:] / "networks" / NET / "device"
        self.assertEqual((device / "noise.key").read_text(), "clave")
        self.assertEqual((device / "agent.toml").read_text(), agent(NEW, "/var/run/atenea-one"))
        self.assertEqual(stat.S_IMODE((device / "agent.toml").stat().st_mode), 0o600)
        self.assertEqual((root / NEW[1:] / "agent.toml").read_text(), agent(NEW, "/var/run/atenea-one"))
        daemons = root / "Library/LaunchDaemons"
        self.assertEqual(plistlib.loads((daemons / "one.atenea.network.00000001.plist").read_bytes()),
                         plist(NEW, "/Library/Atenea One/bin/atenea-launchd.sh"))
        self.assertEqual(plistlib.loads((daemons / "one.atenea.network.ffffffff.plist").read_bytes()), {"Label": "ajeno"})
        self.assertFalse((root / "etc/paths.d/atenea").exists())
        self.assertFalse((root / "var/run/atenea").exists())

    def test_repeating_changes_nothing(self):
        root = self.migrated()
        before = self.snapshot(root)
        self.assertEqual(self.migrate(root).returncode, 0)
        self.assertEqual(self.snapshot(root), before)

    def test_a_run_cut_after_moving_the_state_finishes_the_same(self):
        done = self.snapshot(self.migrated())
        root = self.old_install("cortada")
        (root / OLD[1:]).rename(root / NEW[1:])
        self.assertEqual(self.migrate(root).returncode, 0)
        self.assertEqual(self.snapshot(root), done)

    def test_state_in_both_paths_stops_without_changes(self):
        root = self.old_install()
        (root / NEW[1:]).mkdir()
        (root / NEW[1:] / "agent.toml").write_text("otra")
        before = self.snapshot(root)
        for extra in ((), ("--check",)):
            result = self.migrate(root, *extra)
            self.assertEqual(result.returncode, 1)
            self.assertIn("Atenea y en /Library/Application Support/Atenea One", result.stderr)
            self.assertEqual(self.snapshot(root), before)

    def test_an_empty_old_directory_moves_and_leaves_the_link(self):
        root = Path(self.tmp.name) / "vacia"
        (root / OLD[1:]).mkdir(parents=True)
        (root / OLD[1:]).chmod(0o750)
        self.assertEqual(self.migrate(root).returncode, 0)
        self.assertEqual(os.readlink(root / OLD[1:]), "Atenea One")
        self.assertTrue((root / NEW[1:]).is_dir() and not (root / NEW[1:]).is_symlink())
        self.assertEqual(stat.S_IMODE((root / NEW[1:]).stat().st_mode), 0o750)
        before = self.snapshot(root)
        self.assertEqual(self.migrate(root).returncode, 0)
        self.assertEqual(self.snapshot(root), before)

    def test_check_alone_changes_nothing_and_a_new_install_is_left_alone(self):
        root = self.old_install()
        before = self.snapshot(root)
        self.assertEqual(self.migrate(root, "--check").returncode, 0)
        self.assertEqual(self.snapshot(root), before)
        empty = Path(self.tmp.name) / "nueva"
        (empty / "Library/Atenea One/bin").mkdir(parents=True)
        self.assertEqual(self.migrate(empty).returncode, 0)
        self.assertEqual(sorted(p.name for p in (empty / "Library").iterdir()), ["Atenea", "Atenea One"])
        shutil.rmtree(empty)


if __name__ == "__main__":
    unittest.main()
