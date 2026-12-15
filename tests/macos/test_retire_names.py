# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""packaging/macos/retire-names (ADR-042, retirada) sobre una raíz temporal: sin privilegios, sin launchctl y sin tocar el equipo.

Dos estados: el que deja la versión de transición (sus enlaces se quitan) y el de la 0.1.45 (estado real: se rechaza con el
mensaje del contrato y no se cambia nada). Corre en Linux y en el job `macos`. El instalador real, sobre `/`, lo prueba
smoke.py en CI."""
import os
from pathlib import Path
import plistlib
import stat
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "packaging/macos/retire-names"
NET = "77777777-7777-4777-8777-777700000001"
OLD = "Library/Application Support/Atenea"
NEW = "Library/Application Support/Atenea One"
TRANSITION_LINKS = (OLD, "Library/Atenea", "Library/Atenea One/bin/atenea", "var/run/atenea")
REFUSAL = ("Atenea One no se puede instalar directamente sobre la 0.1.45 o anterior: hay estado en "
           "/Library/Application Support/Atenea. Instale antes la versión de transición 0.1.46 y después esta.\n")
AGENT = 'ipc_socket = "/var/run/atenea/00000001/control.sock"\n'
# Red unida con `--root` fuera de App Support: su agent.toml solo lo nombra el plist (KeepAlive PathState).
EXTERNAL_CONFIG = f"/srv/redes/{NET}/device/agent.toml"
EXTERNAL = ('interface = "utun"\n'
            'ipc_socket = "/var/run/atenea/00000001/control.sock"\n'
            'status_socket = "/var/run/atenea/00000001/status.sock"\n'
            f"noise_key_file = '/srv/redes/{NET}/device/noise.key'\n"
            "identity_key_file = '/Library/Atenea/redes/identidad.key'\n")
EXTERNAL_REWRITTEN = ('interface = "utun"\n'
                      'ipc_socket = "/var/run/atenea-one/00000001/control.sock"\n'
                      'status_socket = "/var/run/atenea-one/00000001/status.sock"\n'
                      f"noise_key_file = '/srv/redes/{NET}/device/noise.key'\n"
                      "identity_key_file = '/Library/Atenea One/redes/identidad.key'\n")


class RetireNames(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "raiz"
        self.root.mkdir()

    def file(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def link(self, target, relative):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, path)

    def transition_state(self):
        """Lo que deja la versión de transición (N) tras migrar desde la 0.1.45: nombres nuevos y sus enlaces."""
        self.file(f"{NEW}/networks/{NET}/device/noise.key", "clave")
        self.file(f"{NEW}/agent.toml", AGENT.replace("/var/run/atenea/", "/var/run/atenea-one/"))
        self.file("Library/Atenea One/bin/atenea-one", "binario")
        self.link("atenea-one", "Library/Atenea One/bin/atenea")
        self.link("Atenea One", "Library/Atenea")
        self.link("Atenea One", OLD)
        (self.root / "var/run/atenea-one").mkdir(parents=True)
        self.link("atenea-one", "var/run/atenea")

    def old_install(self):
        """Estado real de la 0.1.45: el directorio antiguo con sus datos; un enlace que no debe quitarse si se rechaza."""
        self.file(f"{OLD}/networks/{NET}/device/noise.key", "clave")
        self.file(f"{OLD}/agent.toml", AGENT)
        self.file("Library/Atenea/bin/atenea", "viejo")
        self.file("Library/Atenea One/bin/atenea-one", "nuevo")
        self.link("atenea-one", "Library/Atenea One/bin/atenea")
        (self.root / "var/run/atenea/00000001").mkdir(parents=True)

    def retire(self):
        return subprocess.run(["/bin/sh", str(SCRIPT), "--root", str(self.root)], capture_output=True, text=True)

    def snapshot(self):
        """Todo el árbol sin seguir enlaces: destino de cada enlace, modo de cada directorio y contenido de cada fichero."""
        found = {}
        for directory, dirnames, filenames in os.walk(self.root):
            for name in dirnames + filenames:
                path = Path(directory, name)
                key = path.relative_to(self.root).as_posix()
                if path.is_symlink():
                    found[key] = ("enlace", os.readlink(path))
                elif path.is_dir():
                    found[key] = ("directorio", stat.S_IMODE(path.stat().st_mode))
                else:
                    found[key] = ("fichero", path.read_text())
        return found

    def test_the_links_of_the_transition_go_and_the_new_state_stays(self):
        self.transition_state()
        before = self.snapshot()
        result = self.retire()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.snapshot(), {key: value for key, value in before.items() if key not in TRANSITION_LINKS})

    def test_repeating_the_run_changes_nothing(self):
        self.transition_state()
        self.assertEqual(self.retire().returncode, 0)
        after = self.snapshot()
        self.assertEqual(self.retire().returncode, 0)
        self.assertEqual(self.snapshot(), after)

    def test_a_run_cut_halfway_is_finished_by_the_next_one(self):
        self.transition_state()
        os.unlink(self.root / OLD)
        self.assertEqual(self.retire().returncode, 0)
        for link in TRANSITION_LINKS:
            self.assertFalse(os.path.lexists(self.root / link), link)

    def test_a_dangling_link_is_removed_and_is_not_state(self):
        self.link("Atenea One", OLD)
        result = self.retire()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(os.path.lexists(self.root / OLD))

    def test_the_0145_state_is_refused_with_the_contract_message_and_nothing_changes(self):
        self.old_install()
        before = self.snapshot()
        result = self.retire()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stderr, REFUSAL)
        self.assertEqual(self.snapshot(), before)

    def test_an_empty_real_directory_is_0145_state_too(self):
        (self.root / OLD).mkdir(parents=True)
        result = self.retire()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stderr, REFUSAL)
        self.assertTrue((self.root / OLD).is_dir() and not (self.root / OLD).is_symlink())

    def test_a_real_file_where_an_alias_belongs_is_kept(self):
        self.file("Library/Atenea One/bin/atenea", "no es un enlace")
        result = self.retire()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "Library/Atenea One/bin/atenea").read_text(), "no es un enlace")

    def test_a_fresh_install_is_left_alone(self):
        self.file("Library/Atenea One/bin/atenea-one", "nuevo")
        before = self.snapshot()
        self.assertEqual(self.retire().returncode, 0)
        self.assertEqual(self.snapshot(), before)


    def network_plist(self, label, arguments, config):
        """Plist de red como el que escribe la CLI: lanzador, argumentos y la configuración en KeepAlive/PathState."""
        path = self.root / "Library/LaunchDaemons" / f"{label}.plist"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(plistlib.dumps({"Label": label, "ProgramArguments": arguments,
                                         "KeepAlive": {"PathState": {config: True}}}, fmt=plistlib.FMT_XML))

    def test_the_config_of_a_network_outside_app_support_is_rewritten_keeping_its_mode(self):
        self.file(EXTERNAL_CONFIG[1:], EXTERNAL)
        os.chmod(self.root / EXTERNAL_CONFIG[1:], 0o600)
        self.network_plist("one.atenea.network.00000001", ["/Library/Atenea One/bin/atenea-launchd.sh", NET, "/srv/redes"],
                           EXTERNAL_CONFIG)
        self.file("Library/Atenea One/bin/atenea-one", "binario")
        result = self.retire()
        self.assertEqual(result.returncode, 0, result.stderr)
        config = self.root / EXTERNAL_CONFIG[1:]
        self.assertEqual(config.read_text(), EXTERNAL_REWRITTEN)
        self.assertEqual(stat.S_IMODE(config.stat().st_mode), 0o600)

    def test_app_support_configs_with_the_old_paths_are_rewritten(self):
        self.file(f"{NEW}/networks/{NET}/device/agent.toml",
                  'ipc_socket = "/var/run/atenea/00000001/control.sock"\n'
                  f'noise_key_file = "/Library/Application Support/Atenea/networks/{NET}/device/noise.key"\n')
        self.assertEqual(self.retire().returncode, 0)
        self.assertEqual((self.root / NEW / "networks" / NET / "device" / "agent.toml").read_text(),
                         'ipc_socket = "/var/run/atenea-one/00000001/control.sock"\n'
                         f'noise_key_file = "/Library/Application Support/Atenea One/networks/{NET}/device/noise.key"\n')

    def test_a_second_run_changes_no_config(self):
        self.file(EXTERNAL_CONFIG[1:], EXTERNAL)
        self.network_plist("one.atenea.network.00000001", ["/Library/Atenea One/bin/atenea-launchd.sh", NET, "/srv/redes"],
                           EXTERNAL_CONFIG)
        self.assertEqual(self.retire().returncode, 0)
        after = self.snapshot()
        self.assertEqual(self.retire().returncode, 0)
        self.assertEqual(self.snapshot(), after)

    def test_control_configs_no_network_plist_points_to_are_left_alone(self):
        # Control: un agent.toml sin plist que lo nombre, y el de un plist con otro lanzador, no se tocan.
        self.file("srv/otra/agent.toml", EXTERNAL)
        self.file("srv/ajena/agent.toml", EXTERNAL)
        self.network_plist("one.atenea.network.ffffffff", ["/usr/bin/true", NET, "/srv/ajena"], "/srv/ajena/agent.toml")
        before = self.snapshot()
        self.assertEqual(self.retire().returncode, 0)
        self.assertEqual(self.snapshot(), before)


if __name__ == "__main__":
    unittest.main()
