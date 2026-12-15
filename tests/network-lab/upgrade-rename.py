# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Ensayo de actualización entre dos revisiones (ADR-042) dentro de atenea-one-lab; lo lanza upgrade-rename.sh.

Coordinator, relay y dos pares de la revisión anterior (OLD) con el camino directo bloqueado, para que el tráfico pase
por el relay. Se actualizan a la actual (NEW) el servidor (coordinator y relay) y después los pares, con los mismos
ficheros y claves; un par vuelve a la anterior y otra vez a la actual. En cada paso a y b se alcanzan por el túnel y lo
hacen por el relay. La anterior puede llevar los nombres de 0.1.45 (`atenea`, `ATENEA_*`) o los nuevos.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

OLD, NEW = Path(sys.argv[1]), Path(sys.argv[2])
LAB = Path('/tmp/lab')
LAB.mkdir()
processes = {}
checks = 0


def run(*args, **kw):
    return subprocess.check_output([str(a) for a in args], text=True, **kw).strip()


def ok(text):
    global checks
    checks += 1
    print('PASS ' + text, flush=True)


def fail(text):
    for name in ('coord', 'relay', 'a', 'b'):
        log = LAB / (name + '.log')
        if log.exists():
            print(f'--- {name}.log', *log.read_text().splitlines()[-15:], sep='\n', file=sys.stderr)
    sys.exit('FAIL ' + text)


# Prefijo de binarios y variables de cada revisión: hasta la 0.1.45, `atenea`/`ATENEA_`; después, los nuevos.
OLD_RENAMED = (OLD / 'atenea-one').exists()


def binary(version, name=''):
    renamed = version == 'new' or OLD_RENAMED
    base = 'atenea-one' if renamed else 'atenea'
    return (NEW if version == 'new' else OLD) / (base + ('-' + name if name else ''))


def cli(version):
    return binary(version)


def service_env(version, prefix, values):
    name = 'ATENEA_ONE_' if version == 'new' or OLD_RENAMED else 'ATENEA_'
    return {name + prefix + k: v for k, v in values.items()}


def start_service(name, version, service, prefix, values):
    stop_service(name)
    exe = binary(version, service)
    processes[name] = subprocess.Popen(['ip', 'netns', 'exec', 'inet', str(exe)],
                                       env=os.environ | service_env(version, prefix, values),
                                       stdout=open(LAB / (name + '.log'), 'a'), stderr=subprocess.STDOUT)


def stop_service(name):
    p = processes.pop(name, None)
    if p:
        p.terminate()
        p.wait(10)


peer_version = {}


def peer_up(name, version):
    if name in peer_version:
        run(cli(peer_version[name]), 'down', '--socket', LAB / (name + '.sock'))
        for _ in range(50):
            if not (LAB / (name + '.sock')).exists():
                break
            time.sleep(0.2)
    run('ip', 'netns', 'exec', name, cli(version), 'up', '--config', LAB / (name + '.toml'), '--log', LAB / (name + '.log'))
    peer_version[name] = version


def status(name):
    return json.loads(run(cli(peer_version[name]), 'status', '--socket', LAB / (name + '.sock')))


def connected(step, deadline=150):
    """a y b se alcanzan por el túnel, los dos por el relay y con tráfico en los dos sentidos."""
    began = time.monotonic()
    while time.monotonic() - began < deadline:
        pings = [subprocess.run(['ip', 'netns', 'exec', x, 'ping', '-n', '-c', '1', '-W', '1', y],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0
                 for x, y in (('a', '10.77.0.2'), ('b', '10.77.0.1'))]
        if all(pings):
            peers = [status(x)['peers'][0] for x in ('a', 'b')]
            paths = [p['path'] for p in peers]
            if all(p in ('relay-udp', 'relay-tls') for p in paths):
                ok(f'{step}: a↔b por el túnel ({"/".join(paths)}) en {time.monotonic() - began:.1f} s')
                return
        time.sleep(1)
    fail(f'{step}: a y b no se alcanzan por el relay en {deadline} s')


def keys():
    return {p.name + '/' + f: hashlib.sha256((LAB / p.name / f).read_bytes()).hexdigest()
            for p in (LAB / 'a', LAB / 'b') for f in ('noise.key', 'identity.key', 'bundle.bin')}


try:
    subprocess.run(['bash', '-euc', 'source tests/network-lab/nat/lib.sh; topo_setup home; net_block_p2p'], check=True)
    # Material criptográfico generado por la revisión anterior, como en una instalación existente.
    net = os.urandom(16).hex()
    root = run(cli('old'), 'root-init', '--out', LAB / 'root.key')
    run(cli('old'), 'issuer-init', '--root', LAB / 'root.key', '--network-id', net, '--serial', '1', '--valid-days', '30',
        '--out-dir', LAB / 'issuer')
    ids = {}
    for name in ('a', 'b'):
        info = run(cli('old'), 'device-init', '--dir', LAB / name)
        ids[name] = dict(line.split('=', 1) for line in info.splitlines())['device_id']
    run('bash', 'tests/network-lab/nat/gen-certs.sh', LAB / 'certs')
    (LAB / 'signing').write_text(os.urandom(32).hex())
    (LAB / 'signing').chmod(0o600)
    relay_id = os.urandom(16).hex()
    relay_pub = run(binary('old', 'coordinator'), '--print-relay-key',
                    env=os.environ | service_env('old', 'COORD_', {'RELAY_SIGNING_KEY_FILE': str(LAB / 'signing')}))
    coordinator = {'LISTEN': '0.0.0.0:8081', 'STUN_BIND': '0.0.0.0', 'ANCHORS': json.dumps([root]),
                   'RELAY_SIGNING_KEY_FILE': str(LAB / 'signing'),
                   'RELAYS': json.dumps([{'relay_id': relay_id, 'name': 'lab', 'udp': '198.51.100.10:443',
                                          'tls': '198.51.100.10:443', 'tls_name': 'relay.atenea.one'}])}
    relay = {'ID': relay_id, 'UDP_LISTEN': '0.0.0.0:443', 'TCP_LISTEN': '0.0.0.0:443',
             'COORDINATOR_KEYS': json.dumps([relay_pub]), 'TLS_CERT_FILE': str(LAB / 'certs/relay.pem'),
             'TLS_KEY_FILE': str(LAB / 'certs/relay.key'), 'STATUS_SOCKET': str(LAB / 'relay.sock')}
    for i, name in enumerate(('a', 'b'), 1):
        other, j = ('b', 2) if name == 'a' else ('a', 1)
        (LAB / (name + '.spec')).write_text(
            f'network_id = "{net}"\ndevice_bundle = "{LAB}/{name}/bundle.bin"\nvalidity_secs = 3600\n'
            f'tunnel_addrs = ["10.77.0.{i}"]\nnetwork_prefixes = ["10.77.0.0/24"]\n'
            f'[[peer]]\nbundle = "{LAB}/{other}/bundle.bin"\naddrs = ["10.77.0.{j}"]\n[[rule]]\nsrc = "any"\ndst = "any"\n')
        run(cli('old'), 'issue', '--issuer-key', LAB / 'issuer/issuer.key', '--issuer-cert', LAB / 'issuer/issuer.cert',
            '--spec', LAB / (name + '.spec'), '--out', LAB / (name + '.cfg'))
        # La interfaz es la de 0.1.45 (`atenea0`): las versiones siguientes la aceptan tal cual.
        (LAB / (name + '.toml')).write_text(f'''interface = "atenea0"
listen = "0.0.0.0:51820"
ipc_socket = "{LAB}/{name}.sock"
noise_key_file = "{LAB}/{name}/noise.key"
identity_key_file = "{LAB}/{name}/identity.key"
config_file = "{LAB}/{name}.cfg"
state_dir = "{LAB}/{name}.state"
network_id = "{net}"
device_id = "{ids[name]}"
trust_anchor = "{root}"
[coordinator]
url = "http://198.51.100.10:8081"
insecure_http = true
stun = ["198.51.100.10:3478", "198.51.100.10:3479"]
relay_ca_file = "{LAB}/certs/ca.pem"
''')
    before = keys()

    start_service('coord', 'old', 'coordinator', 'COORD_', coordinator)
    start_service('relay', 'old', 'relay', 'RELAY_', relay)
    peer_up('a', 'old')
    peer_up('b', 'old')
    connected('todo en la anterior')

    start_service('coord', 'new', 'coordinator', 'COORD_', coordinator)
    start_service('relay', 'new', 'relay', 'RELAY_', relay)
    connected('servidor actual, pares en la anterior')

    peer_up('a', 'new')
    connected('servidor y a en la actual, b en la anterior')
    peer_up('b', 'new')
    connected('todo en la actual')
    if keys() != before:
        fail('las claves o el bundle de un par cambiaron al actualizar')
    ok('mismas claves y bundle: nadie se ha vuelto a inscribir')

    peer_up('b', 'old')
    connected('retroceso: b vuelve a la anterior')
    peer_up('b', 'new')
    connected('b otra vez en la actual')
    for name in ('coord', 'relay'):
        if 'se ignora' in (LAB / (name + '.log')).read_text() or 'obsoleta' in (LAB / (name + '.log')).read_text():
            fail(f'{name} avisa de variables antiguas: el ensayo debía usar los nombres nuevos')
    print(f'\nACTUALIZACIÓN ENTRE REVISIONES: TODO OK ({checks} comprobaciones)', flush=True)
finally:
    for name, version in peer_version.items():
        subprocess.run([str(cli(version)), 'down', '--socket', str(LAB / (name + '.sock'))],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for name in list(processes):
        stop_service(name)
