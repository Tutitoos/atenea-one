#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
umask 077
mkdir -p /lab
cp -a /src/infra /src/deploy /lab/
cd /lab/infra/ansible
# Todo el material privado vive en el filesystem desechable del nodo.
age-keygen -o /lab/identity.age
export SOPS_AGE_KEY_FILE=/lab/identity.age
recipient=$(age-keygen -y "$SOPS_AGE_KEY_FILE")
ssh-keygen -q -t ed25519 -N '' -f /lab/admin
mkdir /runtime
export PANEL_HOST=panel.stack.test RELAY_HOST=relay.stack.test
python3 /src/deploy/compose/prod/bootstrap.py
image() { while read -r service digest; do [[ $service != "$1" ]] || { echo "$digest"; return; }; done < /tmp/infra-images; return 1; }
password=$(cat /runtime/offline/dex-password)
hash=$(docker run --rm --pull never --network none "$(image caddy)" caddy hash-password --plaintext "$password")
export DEX_HASH=$hash
unset password hash
python3 - <<'PY'
import os
from pathlib import Path
p = Path('/runtime/secrets/dex.yaml')
p.chmod(0o600)
p.write_text(p.read_text().replace('BCRYPT_RUNTIME', os.environ['DEX_HASH']))
p.chmod(0o400)
PY
unset DEX_HASH
docker run --rm --pull never --network none --user 0 -v /runtime:/runtime "$(image tools)" root-init --out /runtime/offline/root.key > /runtime/config/root.pub
RELAY_PUB=$(docker run --rm --pull never --network none --user 0 -v /runtime:/runtime:ro -e ATENEA_COORD_RELAY_SIGNING_KEY_FILE=/runtime/secrets/relay-signing.hex --entrypoint /usr/local/bin/atenea-one-coordinator "$(image tools)" --print-relay-key)
export RELAY_PUB
python3 /src/deploy/compose/prod/bootstrap.py config
python3 - <<'PY'
import json, shutil, yaml
from pathlib import Path
images = dict(line.split() for line in Path('/tmp/infra-images').read_text().splitlines())
images['netns'] = images['haproxy']
Path('/lab/plain.yaml').write_text(json.dumps({'files': {p.name: p.read_text() for p in Path('/runtime/secrets').iterdir()}}))
public = Path('/lab/public')
public.mkdir()
for name in ['config', 'certs']:
 shutil.copytree(Path('/runtime')/name, public/name)
vars = {'atenea_one_node_role': 'principal', 'atenea_one_admin_user': 'operador',
 'atenea_one_admin_public_key': Path('/lab/admin.pub').read_text().strip(),
 'atenea_one_ssh_sources': ['192.0.2.0/24', '2001:db8::/32'],
 'atenea_one_apt_update_cache': False,
 'atenea_one_extra_udp_ports': [51820],
 'atenea_one_secrets_source': '/lab/secrets.sops.yaml', 'atenea_one_config_source': str(public),
 'atenea_one_compose_source': '/src/deploy/compose/prod',
 'atenea_one_stack_images': {k: v for k,v in images.items() if k != 'tools'},
 'atenea_one_env': {'ATENEA_ONE_RUNTIME_DIR': '/opt/atenea-one', 'PANEL_HOST': 'panel.stack.test',
                'RELAY_HOST': 'relay.stack.test', 'CADDY_TLS': 'internal'}}
inv = {'all': {'children': {'principal': {'hosts': {'localhost': {'ansible_connection': 'local'}}}, 'relays': {'hosts': {}}}, 'vars': vars}}
Path('/lab/inventory.yml').write_text(yaml.safe_dump(inv))
# ADR-042: el mismo inventario con los nombres de 0.1.45, como lo tiene un despliegue anterior. Despliega 0.1.45 y después
# lo migra N; el valor por defecto de atenea_one_stack_dir (/opt/atenea-one) recoge su /opt/atenea.
old = {k.replace('atenea_one_', 'atenea_'): v for k, v in vars.items()}
old['atenea_compose_source'] = '{{ playbook_dir }}/../../deploy/compose/prod'
old['atenea_env'] = {**{k: v for k, v in vars['atenea_one_env'].items() if k != 'ATENEA_ONE_RUNTIME_DIR'}, 'ATENEA_RUNTIME_DIR': '/opt/atenea'}
inv['all']['vars'] = old
Path('/lab/old-inventory.yml').write_text(yaml.safe_dump(inv))
PY
sops encrypt --age "$recipient" --input-type yaml --output-type yaml /lab/plain.yaml > /lab/secrets.sops.yaml
printf 'creation_rules:\n  - path_regex: .*[.]sops[.]yaml$\n    age: %s\n' "$recipient" > /lab/rotation.yaml
bash /lab/infra/secrets/rotate.sh /lab/secrets.sops.yaml /lab/rotation.yaml
sops decrypt --output-type json /lab/secrets.sops.yaml > /lab/rotated.json
python3 - <<'PY'
import json
assert json.load(open('/lab/plain.yaml')) == json.load(open('/lab/rotated.json'))
PY
for playbook in site relay upgrade; do ansible-playbook -i /lab/inventory.yml "$playbook.yml" --syntax-check; done
ansible-lint --offline --profile production -p site.yml relay.yml upgrade.yml
yamllint -c /src/tests/infra/yamllint.yml /lab/infra/ansible /lab/infra/secrets
ansible-playbook -i /lab/old-inventory.yml /old/infra/ansible/site.yml
cluster() { docker exec "$(docker compose --project-directory "$1" ps -q postgres)" psql -U postgres -tAc 'select system_identifier from pg_control_system()'; }
before=$(cluster /opt/atenea)
echo "PASS 0.1.45 desplegada (clúster $before)"
# La migración entra por SSH, y el SSH se corta al retirar el proyecto anterior hasta que el relay nuevo está sano, como
# en el piloto el 2026-12-14 (docs/operations/v0.1.46.md §6). El nodo debe terminar el cambio sin la sesión.
systemctl start ssh
python3 - <<'PY'
import yaml
from pathlib import Path
inv = yaml.safe_load(Path('/lab/old-inventory.yml').read_text())
# Otro nombre que localhost: las tareas delegadas en el controlador (descifrado SOPS) siguen siendo locales.
inv['all']['children']['principal']['hosts'] = {'nodo': {
    'ansible_connection': 'ssh', 'ansible_host': '127.0.0.1', 'ansible_user': 'operador',
    'ansible_ssh_private_key_file': '/lab/admin',
    'ansible_ssh_common_args': '-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null'}}
Path('/lab/old-ssh-inventory.yml').write_text(yaml.safe_dump(inv))
PY
# El proyecto en marcha es el de la versión anterior; el corte empieza cuando desaparece. Si se llama igual que el nuevo
# (ensayo desde una versión que ya usa atenea-one), no hay cambio de proyecto que cortar.
previous=$(docker compose ls --format json | python3 -c 'import json, sys; [p] = json.load(sys.stdin); print(p["Name"])')
if [[ $previous != atenea-one ]]; then
    bash /src/tests/infra/corte-ssh.sh "$previous" atenea-one /lab/corte.log 900 &
    corte=$!
    ansible-playbook -i /lab/old-ssh-inventory.yml site.yml
    wait "$corte"
    grep -q '^corte ' /lab/corte.log && grep -q '^vuelta ' /lab/corte.log
    echo "PASS migración por SSH con el SSH cortado $(( $(awk '/^vuelta/{print $2}' /lab/corte.log) - $(awk '/^corte/{print $2}' /lab/corte.log) )) s durante el cambio de proyecto"
else
    ansible-playbook -i /lab/old-ssh-inventory.yml site.yml
    echo 'PASS migración por SSH (sin cambio de proyecto que cortar)'
fi
test "$(readlink /opt/atenea)" = atenea-one
test "$(cluster /opt/atenea-one)" = "$before"
python3 /src/tests/infra/check.py migrated
echo 'PASS N con las variables de 0.1.45: /opt/atenea trasladado, mismo clúster PostgreSQL, unidad y tabla nuevas'
start=$SECONDS
ansible-playbook -i /lab/inventory.yml site.yml
echo "PASS convergencia con las variables nuevas en $((SECONDS-start)) s"
ansible-playbook -i /lab/inventory.yml site.yml | tee /lab/second.log
python3 /src/tests/infra/check.py principal /lab/second.log
# Ansible reemplaza los ficheros con un inodo nuevo: el contenedor en ejecución debe verlos tras converger.
coord=$(docker compose --project-directory /opt/atenea-one ps -q coordinator)
seen() { cat "/proc/$(docker inspect -f '{{.State.Pid}}' "$1")/root/etc/atenea/coordinator.toml"; }
started=$(docker inspect -f '{{.State.StartedAt}}' "$coord")
if seen "$coord" | grep -q regresion-fichero-reemplazado; then echo 'ERROR: marca previa inesperada' >&2; exit 1; fi
printf '# regresion-fichero-reemplazado\n' >> /lab/public/config/coordinator.toml
ansible-playbook -i /lab/inventory.yml site.yml
coord=$(docker compose --project-directory /opt/atenea-one ps -q coordinator)
seen "$coord" | grep -q regresion-fichero-reemplazado
test "$(docker inspect -f '{{.State.StartedAt}}' "$coord")" != "$started"
python3 /src/tests/infra/check.py principal
echo 'PASS fichero de configuración reemplazado visible en el contenedor tras recrearlo'
python3 /src/tests/infra/restart-docker.py
# CA interna copiada desde Caddy: verificación TLS, nunca --insecure.
caddy=$(docker compose --project-directory /opt/atenea-one ps -q caddy)
docker cp "$caddy:/data/caddy/pki/authorities/local/root.crt" /lab/caddy-root.crt
curl --fail --silent --show-error --noproxy '*' --cacert /lab/caddy-root.crt --resolve panel.stack.test:443:127.0.0.1 https://panel.stack.test/ > /lab/panel.html
test -s /lab/panel.html
echo 'PASS panel HTTPS tras HAProxy/Caddy con CA interna'
# Cabecera enviada byte a byte (no inactiva, solo lenta): Caddy debe cerrar la conexión a los 10 s (read_header) en vez
# de mantenerla y ocupar una de las conexiones de la entrada.
python3 - <<'PY'
import socket, ssl, time
ctx = ssl.create_default_context(cafile='/lab/caddy-root.crt')
s = ctx.wrap_socket(socket.create_connection(('127.0.0.1', 443)), server_hostname='panel.stack.test')
s.sendall(b'GET / HTTP/1.1\r\nHost: panel.stack.test\r\nX-Lento: ')
start = time.monotonic()
s.settimeout(0.5)
closed = None
while time.monotonic() - start < 30 and closed is None:
    try:
        if s.recv(200) == b'':
            closed = time.monotonic() - start
        else:
            closed = time.monotonic() - start  # 408 u otra respuesta: el servidor ya no espera la cabecera
    except (socket.timeout, ssl.SSLWantReadError):
        try:
            s.sendall(b'a')
        except OSError:
            closed = time.monotonic() - start
    except (OSError, ssl.SSLError):
        closed = time.monotonic() - start
assert closed is not None, 'la cabecera lenta mantuvo la conexión abierta 30 s'
assert 8 <= closed <= 20, f'cerrada a los {closed:.1f} s, esperado ~10 s'
print(f'PASS cabecera lenta cerrada por Caddy a los {closed:.1f} s')
PY
# Nuevo digest real de la misma aplicación: solo metadatos de imagen, sin compilación/red.
docker create --pull never --network none --name infra-next-build "$(image coordinator)" >/dev/null
docker commit --change 'LABEL atenea.infra.upgrade=next' infra-next-build atenea-one-infra-next >/dev/null
docker rm infra-next-build >/dev/null
next=$(docker image inspect atenea-one-infra-next --format '{{.Id}}')
test "$next" != "$(image coordinator)"
# La distribución llega con modo 0600 (árbol del controlador creado con umask 077): el rol debe dejarla legible.
cp -r /src/deploy/compose/prod /lab/dist-next
printf '# ensayo-distribucion-nueva\n' >> /lab/dist-next/haproxy.cfg
chmod 600 /lab/dist-next/*
python3 - "$next" <<'PY'
import sys, yaml
from pathlib import Path
inv = yaml.safe_load(Path('/lab/inventory.yml').read_text())
inv['all']['vars']['atenea_one_stack_images']['coordinator'] = sys.argv[1]
inv['all']['vars']['atenea_one_backup_verified'] = True
inv['all']['vars']['atenea_one_compose_source'] = '/lab/dist-next'
Path('/lab/upgrade.yml').write_text(yaml.safe_dump(inv))
PY
ansible-playbook -i /lab/upgrade.yml upgrade.yml
python3 /src/tests/infra/check.py principal
test "$(stat -c %a /opt/atenea-one/haproxy.cfg /opt/atenea-one/Caddyfile /opt/atenea-one/compose.yaml | sort -u)" = 644
echo 'PASS distribución 0600 en el controlador desplegada como 0644'
cp /opt/atenea-one/compose.override.yaml /lab/previous-map
cp /opt/atenea-one/.env /lab/previous-env
# Todo lo que el rol sobrescribe salvo secretos: contenido, permisos y propietario.
deployed() { (cd /opt/atenea-one && find . -path ./secrets -prune -o -type f -exec stat -c '%a %u:%g %n' {} + -exec sha256sum {} + | sort); }
in_haproxy() { cat "/proc/$(docker inspect -f '{{.State.Pid}}' "$(docker compose --project-directory /opt/atenea-one ps -q haproxy)")/root/usr/local/etc/haproxy/haproxy.cfg"; }
deployed > /lab/previous-files
# Caddy existe localmente pero no puede arrancar como coordinator; falla salud, no pull.
# El intento fallido trae además distribución y configuración distintas, que el rescue debe deshacer.
cp -r /lab/dist-next /lab/dist-fail
printf '# ensayo-distribucion-fallida\n' >> /lab/dist-fail/haproxy.cfg
cp -r /lab/public /lab/public-fail
printf '# ensayo-configuracion-fallida\n' >> /lab/public-fail/config/relay.toml
python3 - "$(image caddy)" <<'PY'
import sys, yaml
from pathlib import Path
inv = yaml.safe_load(Path('/lab/upgrade.yml').read_text())
inv['all']['vars']['atenea_one_stack_images']['coordinator'] = sys.argv[1]
inv['all']['vars']['atenea_one_stack_health_timeout'] = 25
inv['all']['vars']['atenea_one_compose_source'] = '/lab/dist-fail'
inv['all']['vars']['atenea_one_config_source'] = '/lab/public-fail'
Path('/lab/failure.yml').write_text(yaml.safe_dump(inv))
PY
if ansible-playbook -i /lab/failure.yml upgrade.yml | tee /lab/failure.log; then
 echo 'ERROR: upgrade forzado debía fallar' >&2; exit 1
fi
python3 - <<'PY'
from pathlib import Path
text = Path('/lab/failure.log').read_text()
assert 'rollback al mapa de digests anterior saludable' in text, text
assert 'El stack no alcanzó salud' in text, text
PY
cmp /lab/previous-map /opt/atenea-one/compose.override.yaml
cmp /lab/previous-env /opt/atenea-one/.env
deployed | diff /lab/previous-files -
in_haproxy | grep -q ensayo-distribucion-nueva
if in_haproxy | grep -q ensayo-distribucion-fallida; then echo 'ERROR: HAProxy sigue con la distribución fallida' >&2; exit 1; fi
python3 /src/tests/infra/check.py principal
echo 'PASS upgrade feliz y upgrade fallido con rollback a mapa, distribución, configuración y permisos anteriores'
if [ -f /tmp/infra-next-images ]; then
  # Ensayo entre dos revisiones reales (N = imágenes con que convergió el nodo; N+1 = /tmp/infra-next-images).
  # 1) baseline N, 2) testigos, 3) upgrade que falla DESPUÉS de migrar y rescue a N, 4) reintento correcto.
  # Por defecto 0.1.5 → 0.1.6 (migración 0008). Para otro par: INFRA_N_MIGRATIONS, INFRA_N_ROLES e
  # INFRA_NEXT_MIGRATIONS; p. ej. 0.1.25 → 0.1.26 (migración 0011): 1,…,10, 2 y 1,…,11.
  next_migrations=${INFRA_NEXT_MIGRATIONS:-1,2,3,4,5,6,7,8}
  next_image() { while read -r service digest; do [[ $service != "$1" ]] || { echo "$digest"; return; }; done < /tmp/infra-next-images; return 1; }
  stack() { docker compose --project-directory /opt/atenea-one "$@"; }
  running() { docker inspect -f '{{.Image}}' "$(stack ps -q "$1")"; }
  sql() { stack exec -T postgres psql -U postgres -d atenea -At "$@"; }
  versions() { sql -c 'SELECT string_agg(version::text, '"','"' ORDER BY version) FROM _sqlx_migrations WHERE success'; }
  fingerprint() { sql -c "SELECT md5(string_agg(id::text||oidc_subject||email, ',' ORDER BY id)) FROM users"; }
  roles() { sql -c "SELECT count(*) FROM information_schema.columns WHERE table_name IN ('devices','enrollment_tokens') AND column_name='role'"; }
  expect() { [ "$2" = "$3" ] || { echo "ERROR $1: esperado '$3', obtenido '$2'" >&2; exit 1; }; echo "PASS $1"; }
  # Imágenes anteriores a ADR-042 tienen el binario con el nombre antiguo.
  commit_of() { local c; c=$(stack ps -q "$1"); docker exec "$c" "/usr/local/bin/atenea-one-$1" --version 2>/dev/null || docker exec "$c" "/usr/local/bin/atenea-$1" --version; }
  inventory() { # fichero, control-plane, coordinator, relay
    python3 - "$@" <<'PY'
import sys, yaml
from pathlib import Path
inv = yaml.safe_load(Path('/lab/inventory.yml').read_text())
v = inv['all']['vars']
v['atenea_one_stack_images'].update({'control-plane': sys.argv[2], 'coordinator': sys.argv[3], 'relay': sys.argv[4]})
v['atenea_one_backup_verified'] = True
v['atenea_one_stack_health_timeout'] = 40
Path(sys.argv[1]).write_text(yaml.safe_dump(inv))
PY
  }
  ansible-playbook -i /lab/inventory.yml site.yml
  for s in control-plane coordinator relay; do expect "N: $s con la imagen de la revisión anterior" "$(running "$s")" "$(image "$s")"; done
  expect "N: historial de migraciones ${INFRA_N_MIGRATIONS:-1,2,3,4,5,6,7}" "$(versions)" "${INFRA_N_MIGRATIONS:-1,2,3,4,5,6,7}"
  expect "N: columnas role (${INFRA_N_ROLES:-0})" "$(roles)" "${INFRA_N_ROLES:-0}"
  if [ -n "${INFRA_N_COMMIT:-}" ]; then
    expect 'N: control-plane informa el commit anterior' "$(commit_of control-plane | sed 's/.*(\(.*\))/\1/')" "$INFRA_N_COMMIT"
  fi
  sql -c "INSERT INTO users(id,oidc_issuer,oidc_subject,email,display_name) VALUES ('00000000-0000-0000-0000-000000000001','https://rehearsal.invalid','owner','owner@example.invalid','Propietario sintético'),('00000000-0000-0000-0000-000000000007','https://rehearsal.invalid','member','member@example.invalid','Miembro sintético')" >/dev/null
  witness=$(fingerprint)
  [ -n "$witness" ] && echo 'PASS testigos de datos sembrados en N'
  cp /opt/atenea-one/compose.override.yaml /lab/rehearsal-previous-map
  cp /opt/atenea-one/.env /lab/rehearsal-previous-env
  # Fallo tras migrar: control-plane N+1 migra y arranca; el coordinator es Caddy y no llega a healthy.
  inventory /lab/rehearsal-fail.yml "$(next_image control-plane)" "$(image caddy)" "$(image relay)"
  if ansible-playbook -i /lab/rehearsal-fail.yml upgrade.yml | tee /lab/rehearsal-fail.log; then
    echo 'ERROR: el upgrade forzado debía fallar' >&2; exit 1
  fi
  python3 - <<'PY'
from pathlib import Path
text = Path('/lab/rehearsal-fail.log').read_text()
assert 'rollback al mapa de digests anterior saludable' in text, text
assert 'El stack no alcanzó salud' in text, text
PY
  echo 'PASS el upgrade forzado falló y ejecutó el rescue'
  cmp /lab/rehearsal-previous-map /opt/atenea-one/compose.override.yaml
  cmp /lab/rehearsal-previous-env /opt/atenea-one/.env
  echo 'PASS rescue restauró mapa de digests y entorno byte a byte'
  python3 /src/tests/infra/check.py principal
  for s in control-plane coordinator relay; do expect "rescue: $s vuelve a la imagen de la revisión anterior" "$(running "$s")" "$(image "$s")"; done
  expect "rescue: historial $next_migrations (el rescue no deshace migraciones)" "$(versions)" "$next_migrations"
  expect 'rescue: columnas role presentes bajo el binario anterior' "$(roles)" 2
  expect 'rescue: datos sembrados intactos' "$(fingerprint)" "$witness"
  if [ -n "${INFRA_N_COMMIT:-}" ]; then
    expect 'rescue: control-plane en ejecución es el de la revisión anterior' "$(commit_of control-plane | sed 's/.*(\(.*\))/\1/')" "$INFRA_N_COMMIT"
  fi
  # Reintento correcto con la migración ya aplicada (debe ser idempotente).
  inventory /lab/rehearsal-next.yml "$(next_image control-plane)" "$(next_image coordinator)" "$(next_image relay)"
  ansible-playbook -i /lab/rehearsal-next.yml upgrade.yml
  python3 /src/tests/infra/check.py principal
  for s in control-plane coordinator relay; do expect "N+1: $s con la imagen nueva" "$(running "$s")" "$(next_image "$s")"; done
  expect "N+1: historial $next_migrations" "$(versions)" "$next_migrations"
  expect 'N+1: datos sembrados intactos' "$(fingerprint)" "$witness"
  if [ -n "${INFRA_NEXT_COMMIT:-}" ]; then
    for s in control-plane coordinator relay; do expect "N+1: $s informa el commit nuevo" "$(commit_of "$s" | sed 's/.*(\(.*\))/\1/')" "$INFRA_NEXT_COMMIT"; done
  fi
  curl --fail --silent --show-error --noproxy '*' --cacert /lab/caddy-root.crt --resolve panel.stack.test:443:127.0.0.1 https://panel.stack.test/ >/dev/null
  echo 'PASS N+1: panel HTTPS tras el upgrade'
  echo 'PASS ensayo N -> fallo tras migrar -> rescue a N -> N+1 con coordinator y relay reales'
fi
# ADR-018: overlays opcionales con Ansible y Compose reales, en dos etapas independientes.
#  1) union-codigo.yaml: solo la conectividad del código (STUN y CA pública). No abre ningún listener interno.
#  2) anclas-remotas.yaml: además, el listener interno de raíces que el coordinator consulta; NO debe alcanzarse
#     por Caddy ni publicarse en el nodo.
stack() { docker compose --project-directory /opt/atenea-one "$@"; }
python3 - <<'PY'
import json, subprocess, yaml
from pathlib import Path
plain = json.loads(Path('/lab/plain.yaml').read_text())
plain['files']['anchors-token'] = 'token-interno-de-ensayo-0123456789abcdef'
Path('/lab/union-plain.yaml').write_text(json.dumps(plain))
inv = yaml.safe_load(Path('/lab/inventory.yml').read_text())
v = inv['all']['vars']
next_images = Path('/tmp/infra-next-images')
if next_images.exists():  # ensayo entre revisiones: los overlays solo existen en la revisión nueva
    v['atenea_one_stack_images'].update(dict(line.split() for line in next_images.read_text().splitlines()))
v['atenea_one_backup_verified'] = True
base = '/opt/atenea-one/compose.yaml:/opt/atenea-one/compose.override.yaml'
v['atenea_one_env'].update({'ATENEA_ONE_STUN_HOST': 'relay.stack.test', 'COMPOSE_FILE': f'{base}:/opt/atenea-one/union-codigo.yaml'})
Path('/lab/union.yml').write_text(yaml.safe_dump(inv))
v['atenea_one_secrets_source'] = '/lab/union-secrets.sops.yaml'
v['atenea_one_env']['COMPOSE_FILE'] = f'{base}:/opt/atenea-one/union-codigo.yaml:/opt/atenea-one/anclas-remotas.yaml'
Path('/lab/anclas.yml').write_text(yaml.safe_dump(inv))
PY
sops encrypt --age "$recipient" --input-type yaml --output-type yaml /lab/union-plain.yaml > /lab/union-secrets.sops.yaml
docker run --rm --pull never --network none --user 0 -v /lab:/lab "$(image tools)" root-init --out /lab/second-root.key > /lab/second-root.pub
second_root=$(tr -d '[:space:]' < /lab/second-root.pub)
# Etapa 1: solo la conectividad. El secreto y `anchors_source` NO existen todavía.
ansible-playbook -i /lab/union.yml site.yml
python3 /src/tests/infra/check.py principal
echo 'PASS overlay union-codigo: ocho servicios sanos y los puertos publicados no cambian'
cp_ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "atenea-one_backend").IPAddress}}' "$(stack ps -q control-plane)")
python3 - "$cp_ip" <<'PY'
import socket, sys
try:
    socket.create_connection((sys.argv[1], 8082), timeout=3).close()
except OSError:
    print('PASS solo conectividad: no hay listener interno (8082 cerrado en la red backend)')
else:
    sys.exit('ERROR: el 8082 responde sin el overlay de anclas remotas')
PY
curl --fail --silent --noproxy '*' --cacert /lab/caddy-root.crt --resolve panel.stack.test:443:127.0.0.1 https://panel.stack.test/api/v1/relay-ca > /lab/relay-ca-served.pem
expect_ca=$(openssl x509 -in /opt/atenea-one/certs/ca.pem -outform DER | sha256sum | cut -c1-64)
[ "$(openssl x509 -in /lab/relay-ca-served.pem -outform DER | sha256sum | cut -c1-64)" = "$expect_ca" ] || { echo 'ERROR: la CA servida no es la del relay' >&2; exit 1; }
echo 'PASS GET /api/v1/relay-ca por HAProxy/Caddy sirve la CA del relay (mismo SHA-256, sin sesión)'
# Etapa 2: además, las anclas remotas (secreto + anchors_source en la fuente de configuración).
printf '\n[anchors_source]\nurl = "http://control-plane:8082/internal/v1/root-anchors"\nsecret_file = "/run/secrets/anchors-token"\ninterval_secs = 5\n' >> /lab/public/config/coordinator.toml
ansible-playbook -i /lab/anclas.yml site.yml
python3 /src/tests/infra/check.py principal
echo 'PASS overlays union-codigo + anclas-remotas: ocho servicios sanos, solo los puertos esperados publicados, secreto 0400/UID'
# Una red con una raíz que el coordinator NO tiene en su configuración estática.
stack exec -T postgres psql -U postgres -d atenea -At -c "INSERT INTO organizations(id,name) VALUES ('00000000-0000-0000-0000-0000000000a1','org ensayo union'); INSERT INTO networks(id,org_id,name,ipv4_cidr,ipv6_cidr,root_anchor) VALUES ('00000000-0000-0000-0000-0000000000b1','00000000-0000-0000-0000-0000000000a1','red ensayo union','10.99.0.0/24','fd99::/64',decode('$second_root','hex'))" >/dev/null
sleep 12
cp_ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "atenea-one_backend").IPAddress}}' "$(stack ps -q control-plane)")
python3 - "$cp_ip" "$second_root" <<'PY'
import json, sys, urllib.error, urllib.request
ip, root = sys.argv[1:]
url = f'http://{ip}:8082/internal/v1/root-anchors'
def get(token):
    req = urllib.request.Request(url, headers={'Authorization': f'Bearer {token}'} if token else {})
    try:
        with urllib.request.urlopen(req, timeout=5) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()
status, body = get('token-interno-de-ensayo-0123456789abcdef')
assert status == 200 and {'network_id': '000000000000000000000000000000b1', 'root_anchor': root} in json.loads(body)['anchors'], (status, body)
for bad in (None, 'otro-token-distinto-0123456789'):
    status, body = get(bad)
    assert status == 401 and 'anchors' not in body, (bad, status, body)
print('PASS listener interno: 200 con el secreto, 401 sin él o con otro, desde la red backend')
PY
# Por el camino público (HAProxy/Caddy) la ruta interna no existe, ni siquiera con el secreto correcto.
public=$(curl --silent --noproxy '*' --cacert /lab/caddy-root.crt --resolve panel.stack.test:443:127.0.0.1 -H 'Authorization: Bearer token-interno-de-ensayo-0123456789abcdef' -w '\n%{http_code}' https://panel.stack.test/internal/v1/root-anchors)
if grep -q anchors <<<"$public" || grep -q "$second_root" <<<"$public"; then echo "ERROR: la ruta interna se sirve por el camino público: $public" >&2; exit 1; fi
echo 'PASS /internal/v1/root-anchors no responde por HAProxy/Caddy (probado con el secreto correcto)'
# El coordinator la consultó y no avisó de fallos.
logs=$(stack logs --no-log-prefix coordinator 2>&1)
grep -q 'anclas remotas actualizadas' <<<"$logs" || { echo "ERROR: el coordinator no actualizó las anclas: $logs" >&2; exit 1; }
if grep -q 'se conserva la última lista' <<<"$logs"; then echo "ERROR: el coordinator avisó de fallos: $logs" >&2; exit 1; fi
echo 'PASS el coordinator lee las raíces del control plane sin avisos'
systemctl disable --now atenea-one-stack.service
docker compose --project-directory /opt/atenea-one down -v
# Mismo nodo desechable, sin representar otro proveedor; reutiliza solo certificado/clave relay.
python3 - <<'PY'
import json, secrets, yaml
from pathlib import Path
inv = yaml.safe_load(Path('/lab/inventory.yml').read_text())
inv['all']['children'] = {'relays': {'hosts': {'localhost': {'ansible_connection': 'local'}}}}
v = inv['all']['vars']
v.update(atenea_one_node_role='relay', atenea_one_stack_dir='/opt/atenea-one-relay', atenea_one_secrets_source='/lab/relay.sops.yaml')
v.pop('atenea_one_extra_udp_ports')  # el relay comprueba el comportamiento por defecto (solo 443, 3478 y 3479)
v['atenea_one_env']['ATENEA_ONE_RUNTIME_DIR'] = '/opt/atenea-one-relay'
v['atenea_one_stack_images'] = {'relay': v['atenea_one_stack_images']['relay'], 'stun': v['atenea_one_stack_images']['coordinator']}
p = Path('/lab/public/config/relay.toml')
primary_id = Path('/runtime/config/relay-id').read_text().strip()
secondary_id = secrets.token_hex(16)
assert secondary_id != primary_id and int(secondary_id, 16) != 0
p.write_text(p.read_text().replace(f'relay_id = "{primary_id}"', f'relay_id = "{secondary_id}"').replace('127.0.0.1:8443', '0.0.0.0:443').replace('proxy_protocol = true', 'proxy_protocol = false'))
Path('/lab/public/config/relay-id').write_text(secondary_id)
Path('/lab/public/config/stun.toml').write_text('listen = "127.0.0.1:8081"\nstun_bind = "0.0.0.0"\nstun_ports = [3478, 3479]\nanchors = ["' + Path('/runtime/config/root.pub').read_text().strip() + '"]\n')
Path('/lab/relay-inventory.yml').write_text(yaml.safe_dump(inv))
Path('/lab/relay-plain.yaml').write_text(json.dumps({'files': {'relay.key': Path('/runtime/secrets/relay.key').read_text()}}))
PY
sops encrypt --age "$recipient" --input-type yaml --output-type yaml /lab/relay-plain.yaml > /lab/relay.sops.yaml
ansible-playbook -i /lab/relay-inventory.yml relay.yml
ansible-playbook -i /lab/relay-inventory.yml relay.yml | tee /lab/relay-second.log
python3 /src/tests/infra/check.py relay /lab/relay-second.log
cd /lab/infra/tofu
tofu fmt -check -recursive
cd examples/local
tofu init -input=false
tofu validate
tofu plan -input=false -out=/lab/local.plan
printf '\nINFRA OK: stack real, migraciones, HTTPS, digests, upgrade/rollback, relay+STUN, secretos e idempotencia.\n'
