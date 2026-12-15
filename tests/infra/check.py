#!/usr/bin/env python3
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
"""Aserciones sobre Docker y nftables reales del nodo desechable."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

role = sys.argv[1]
if role == 'migrated':
    # ADR-042, versión de retirada: lo que deja N+1 al converger sobre un principal con el enlace de transición de N.
    assert not Path('/opt/atenea').is_symlink() and not Path('/opt/atenea').exists() and Path('/opt/atenea-one').is_dir()
    assert not Path('/etc/systemd/system/atenea-stack.service').exists()
    unit = subprocess.run(['systemctl', 'is-enabled', 'atenea-one-stack.service'], capture_output=True, text=True)
    assert unit.stdout.strip() == 'enabled', unit
    tables = {t['table']['name'] for t in json.loads(subprocess.check_output(['nft', '-j', 'list', 'tables'], text=True))['nftables'] if 'table' in t}
    assert 'atenea_one_host' in tables and 'atenea_host' not in tables, tables
    for gone, kept in [('/etc/sudoers.d/atenea', '/etc/sudoers.d/atenea-one'),
                       ('/etc/ssh/sshd_config.d/00-atenea.conf', '/etc/ssh/sshd_config.d/00-atenea-one.conf')]:
        assert not Path(gone).exists() and Path(kept).exists(), (gone, kept)
    projects = {p['Name'] for p in json.loads(subprocess.check_output(['docker', 'compose', 'ls', '--all', '--format', 'json'], text=True))}
    assert projects == {'atenea-one'}, projects
    postgres = subprocess.check_output(['docker', 'compose', '--project-directory', '/opt/atenea-one', 'ps', '-q', 'postgres'], text=True).strip()
    mounts = {m.get('Name') for m in json.loads(subprocess.check_output(['docker', 'inspect', postgres], text=True))[0]['Mounts']}
    assert 'atenea_pgdata' in mounts, mounts
    print('PASS migrated: sin enlace /opt/atenea, unidad, tabla, sudoers, sshd, proyecto Compose y volumen de 0.1.45')
    sys.exit(0)
relay = role == 'relay'
root = Path('/opt/atenea-one-relay' if relay else '/opt/atenea-one')
if len(sys.argv) == 3:
    text = Path(sys.argv[2]).read_text()
    assert re.search(r'localhost\s+:.*changed=0\s+unreachable=0\s+failed=0', text), text

relay_config = tomllib.loads((root/'config/relay.toml').read_text())
relay_id = relay_config['relay_id']
assert re.fullmatch('[0-9a-f]{32}', relay_id) and int(relay_id, 16) != 0
source_config = tomllib.loads(Path('/lab/public/config/relay.toml').read_text())
assert relay_id == source_config['relay_id']
if relay:
    assert relay_id != Path('/runtime/config/relay-id').read_text().strip()
else:
    coordinator_config = tomllib.loads((root/'config/coordinator.toml').read_text())
    assert coordinator_config['relays'][0]['relay_id'] == relay_id
    assert relay_id == Path('/runtime/config/relay-id').read_text().strip()

base = ['docker', 'compose', '--project-directory', str(root)]
ids = subprocess.check_output(base + ['ps', '--all', '-q'], text=True).split()
containers = json.loads(subprocess.check_output(['docker', 'inspect', *ids], text=True))
expected = {'relay', 'stun'} if relay else {'netns', 'haproxy', 'caddy', 'postgres', 'dex', 'control-plane', 'coordinator', 'relay'}
# El servicio efímero que entrega el volumen a Caddy (UID 99) termina con 0; no es un servicio de larga vida.
init = [c for c in containers if c['Config']['Labels']['com.docker.compose.service'] == 'caddy-data-init']
assert len(init) == (0 if relay else 1), init
assert all(c['State']['Status'] == 'exited' and c['State']['ExitCode'] == 0 for c in init), init
containers = [c for c in containers if c not in init]
assert {c['Config']['Labels']['com.docker.compose.service'] for c in containers} == expected
assert all(c['State'].get('Health', {}).get('Status') == 'healthy' for c in containers)
assert len(containers) == len(expected)
config = json.loads(subprocess.check_output(base + ['config', '--format', 'json'], text=True))
for container in containers:
    service = container['Config']['Labels']['com.docker.compose.service']
    reference = config['services'][service]['image']
    digest = subprocess.check_output(['docker', 'image', 'inspect', reference, '--format', '{{.Id}}'], text=True).strip()
    assert container['Image'] == digest, (service, container['Image'], digest)
if not relay:
    by_service = {c['Config']['Labels']['com.docker.compose.service']: c for c in containers}
    owner = by_service['netns']
    assert set(owner['HostConfig']['PortBindings']) == {'443/tcp', '443/udp'}
    for service in ('haproxy', 'relay'):
        assert by_service[service]['HostConfig']['NetworkMode'] == 'container:'+owner['Id']
        assert not by_service[service]['HostConfig']['PortBindings']
    # Caddy no corre como root y su volumen de datos es suyo (lo entrega caddy-data-init).
    assert by_service['caddy']['Config']['User'] == '99:99', by_service['caddy']['Config']['User']
    caddy_uid = subprocess.check_output(['docker', 'exec', by_service['caddy']['Id'], 'stat', '-c', '%u:%g', '/data'], text=True).strip()
    assert caddy_uid == '99:99', caddy_uid
ports = set()
for container in containers:
    for key, bindings in container['NetworkSettings']['Ports'].items():
        for binding in bindings or []:
            ports.add((key.split('/')[1], int(binding['HostPort'])))
assert ports == ({('tcp', 443), ('udp', 443), ('udp', 3478), ('udp', 3479)} if relay else {('tcp', 80), ('tcp', 443), ('udp', 443), ('udp', 3478), ('udp', 3479)}), ports
rules = json.loads(subprocess.check_output(['nft', '-j', 'list', 'table', 'inet', 'atenea_one_host'], text=True))['nftables']
chains = [r['chain'] for r in rules if 'chain' in r]
assert all(c['policy'] == 'drop' for c in chains if c['name'] in ['input', 'forward'])
allowed = {'tcp': set(), 'udp': set()}
for entry in rules:
    for expr in entry.get('rule', {}).get('expr', []):
        match = expr.get('match', {})
        payload = match.get('left', {}).get('payload', {})
        if payload.get('field') == 'dport':
            value = match['right']
            allowed[payload['protocol']].update(value['set'] if isinstance(value, dict) else [value])
# El principal del ensayo abre además el UDP 51820 (atenea_one_extra_udp_ports); el relay conserva los de siempre.
assert allowed == {'tcp': {22, 443} if relay else {22, 80, 443}, 'udp': {443, 3478, 3479} if relay else {443, 3478, 3479, 51820}}, allowed
for secret in (root / 'secrets').iterdir():
    stat = secret.stat()
    assert stat.st_mode & 0o777 == 0o400, secret
    assert stat.st_uid == stat.st_gid == (999 if secret.name in ['postgres-password', 'postgres-init.sql'] else 65532), secret
for directory in ['config', 'certs']:
    assert (root / directory).stat().st_mode & 0o777 == 0o755, directory
    for public in (root / directory).iterdir():
        assert public.stat().st_mode & 0o777 == 0o644, public
if relay:
    assert {p.name for p in (root / 'secrets').iterdir()} == {'relay.key'}
text = subprocess.check_output(['sshd', '-T'], text=True)
for setting in ['permitrootlogin no', 'passwordauthentication no', 'kbdinteractiveauthentication no', 'allowtcpforwarding no']:
    assert setting in text, setting
print(f'PASS {role}: {len(expected)} healthy; docker ps/inspect y nftables puertos exactos; secretos 0400/UID; SSH; idempotencia si se solicita')
