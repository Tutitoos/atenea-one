#!/usr/bin/env bash
# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Retroceso v0.1.45 → v0.1.44 con las migraciones 0022–0025 aplicadas (`login_failures`, token CSRF derivado y cuatro
# índices). No ejecuta down migrations: el binario anterior debe arrancar, sin `--migrate`, sobre un esquema 1–25 que no
# conoce. Se mide que la 0.1.44 conserva las conexiones y las configuraciones firmadas; que las sesiones que la 0023
# dejó sin token CSRF no escriben (hay que iniciar sesión de nuevo) pero un inicio de sesión real en la 0.1.44 vuelve a
# escribir; que `--migrate` de la 0.1.44 rechaza la base sin tocarla; y que al volver a subir todo sigue usable.
#
# N es el tag v0.1.44 y N+1 el tag v0.1.45, la primera versión con la 0022–0025 (`ATENEA_ONE_NEXT_REF` admite otra revisión con el mismo número de migraciones). Compila los dos control
# plane en el anfitrión y usa solo PostgreSQL 17 en Docker, con datos sintéticos y los binarios reales.
# Requiere docker, cargo, python3 y un openssl con Ed25519.
set -euo pipefail
ROOT=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "$ROOT"
umask 077
START=$SECONDS
RUN="atenea-rollback-0045-$$"
PREVIOUS_TAG=${ATENEA_ONE_PREVIOUS_TAG:-v0.1.44}
NEXT_REF=${ATENEA_ONE_NEXT_REF:-v0.1.45}
TMP=$(mktemp -d "${TMPDIR:-/tmp}/atenea-rollback-0045.XXXXXX")
TMP=$(cd "$TMP" && pwd -P)
PG=$RUN-pg
PORT=${ATENEA_ONE_ROLLBACK_PG_PORT:-54182}
CP_PORT=${ATENEA_ONE_ROLLBACK_CP_PORT:-54183}
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
POSTGRES_IMAGE=postgres:17@sha256:b8faeff7712663c2773a190181e1246e37e364b887611c04658c28b44e2408fe
CP_PID=
cleanup() {
  local rc=$?
  trap - EXIT
  local passed=0
  if [ -f "$TMP/checks" ]; then passed=$(wc -l < "$TMP/checks" | tr -d " "); fi
  printf "%s comprobaciones; pasan %s; fallan %s\n" "$((passed + (rc != 0)))" "$passed" "$((rc != 0))"
  if [ -n "$CP_PID" ]; then kill "$CP_PID" >/dev/null 2>&1 || true; fi
  docker rm -fv "$PG" >/dev/null 2>&1 || true
  for tree in previous next; do
    if [ -d "$TMP/$tree" ]; then git worktree remove --force "$TMP/$tree"; fi
  done
  rm -rf "$TMP"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

docker info >/dev/null
PREVIOUS=$(git rev-parse "$PREVIOUS_TAG^{commit}")
NEXT=$(git rev-parse "$NEXT_REF^{commit}")
git worktree add --detach "$TMP/previous" "$PREVIOUS"
git worktree add --detach "$TMP/next" "$NEXT"
set -- "$TMP/previous"/apps/control-plane/migrations/*.sql
[ "$#" -eq 21 ]
set -- "$TMP/next"/apps/control-plane/migrations/*.sql
[ "$#" -eq 25 ]
printf 'N %s commit=%s; N+1 %s commit=%s\n' "$PREVIOUS_TAG" "$PREVIOUS" "$NEXT_REF" "$NEXT"

# Un directorio de compilación por revisión (ver rollback-0019.sh).
mkdir -p "$TMP/bin"
build() {
  local out=$TARGET/rollback-0045/$(basename "$1") p=atenea-one-
  # Las revisiones anteriores al renombrado (ADR-042) llaman a sus paquetes atenea-*.
  grep -q '^name = "atenea-one-control-plane"' "$1/apps/control-plane/Cargo.toml" || p=atenea-
  (cd "$1" && CARGO_TARGET_DIR=$out nice -n 19 cargo build --locked -j 2 -p "${p}control-plane" "${@:3}")
  cp "$out/debug/${p}control-plane" "$2" # binario = paquete en ambas eras
}
build "$TMP/previous" "$TMP/bin/n"
build "$TMP/next" "$TMP/bin/n1" -p atenea-one-cli # NEXT es el árbol actual, ya renombrado
cp "$TARGET/rollback-0045/next/debug/atenea-one" "$TMP/bin/atenea-one"
cmp -s "$TMP/bin/n" "$TMP/bin/n1" && { echo 'N y N+1 son el mismo binario' >&2; exit 1; }
printf 'N sha256=%s\nN+1 sha256=%s\n' "$(shasum -a 256 "$TMP/bin/n" | cut -c1-64)" "$(shasum -a 256 "$TMP/bin/n1" | cut -c1-64)"

# Secretos exclusivos de esta ejecución, nunca fixtures ni salida.
rnd() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }
PG_PASSWORD=$(rnd); APP_PASSWORD=$(rnd); SESSION_TOKEN=$(rnd); CSRF_TOKEN=$(rnd); ISSUER_SEED=$(rnd); WRAP_KEY=$(rnd)
ACCOUNT_PASSWORD=$(rnd)
docker run -d --name "$PG" -p "127.0.0.1:$PORT:5432" \
  -e "POSTGRES_PASSWORD=$PG_PASSWORD" -e POSTGRES_DB=atenea "$POSTGRES_IMAGE" >/dev/null
for ((i=0; i<60; i++)); do
  if docker exec "$PG" pg_isready -U postgres -d atenea >/dev/null 2>&1; then break; fi
  sleep 1
done
docker exec "$PG" pg_isready -U postgres -d atenea >/dev/null
printf '%s\n' "$ISSUER_SEED" > "$TMP/issuer.key"
printf '%s\n' "$WRAP_KEY" > "$TMP/wrap.key"

sql() { docker exec -i "$PG" psql -X -U postgres -d atenea -v ON_ERROR_STOP=1 -At "$@"; }
# N+1 (bin/n1) lee ATENEA_ONE_CP_*; las versiones anteriores al renombrado, ATENEA_CP_* (ADR-042).
cp_vars() { # $1 = binario; $2 = URL de la base de datos
  local p=ATENEA_CP
  if [[ $1 == "$TMP/bin/n1" ]]; then p=ATENEA_ONE_CP; fi
  cp_env=("${p}_ISSUER_KEY_FILE=$TMP/issuer.key" "${p}_LISTEN=127.0.0.1:$CP_PORT"
    "${p}_PUBLIC_URL=https://control.example.invalid" "${p}_APPLICATION_ROLE=atenea_app"
    "${p}_ROOT_WRAP_KEY_FILE=$TMP/wrap.key" "${p}_REGISTRATION_OPEN=true" "${p}_DATABASE_URL=$2"
    RUST_LOG=atenea_one_control_plane=info)
}
migrate() { cp_vars "$1" "postgres://postgres:$PG_PASSWORD@127.0.0.1:$PORT/atenea"; env "${cp_env[@]}" "$1" --migrate; }
start() {
  cp_vars "$1" "postgres://atenea_app:$APP_PASSWORD@127.0.0.1:$PORT/atenea"
  env "${cp_env[@]}" "$1" > "$TMP/cp.log" 2>&1 &
  CP_PID=$!
  sleep 1
  kill -0 "$CP_PID"
}
stop() { kill "$CP_PID"; wait "$CP_PID" 2>/dev/null || true; CP_PID=; }
versions_to() { local v=1 out=1; while [ "$v" -lt "$1" ]; do v=$((v + 1)); out="$out,$v"; done; printf '%s' "$out"; }
check_versions() {
  local actual
  actual=$(sql -c 'SELECT string_agg(version::text,'"'"','"'"' ORDER BY version) FROM _sqlx_migrations WHERE success')
  [ "$actual" = "$1" ] || { printf 'Migraciones inesperadas: %s\n' "$actual" >&2; return 1; }
}
ok() { printf 'PASS %s\n' "$1"; printf '.\n' >> "$TMP/checks"; }
expect_sql() { [ "$(sql -c "$1")" = "$2" ]; ok "$3"; }
checksums() { sql -c "SELECT string_agg(version::text||':'||encode(checksum,'hex'),',' ORDER BY version) FROM _sqlx_migrations WHERE version<=$1"; }

printf '\nFASE 1: N %s, migraciones 1–21 y siembra\n' "$PREVIOUS_TAG"
migrate "$TMP/bin/n"
check_versions "$(versions_to 21)"
ok 'N: historial 1–21 exitoso'
HISTORY=$(checksums 21)
sql -v app_password="$APP_PASSWORD" -v session="$SESSION_TOKEN" -v csrf="$CSRF_TOKEN" <<'SQL'
ALTER ROLE atenea_app PASSWORD :'app_password';
INSERT INTO users(id,oidc_issuer,oidc_subject,email,display_name) VALUES
('00000000-0000-0000-0000-000000000001','https://rollback.invalid','owner','owner@example.invalid','Propietario sintético');
INSERT INTO sessions(id,user_id,csrf_hash,csrf_token,expires_at) VALUES (sha256(:'session'::bytea),'00000000-0000-0000-0000-000000000001',sha256(:'csrf'::bytea),:'csrf',now()+interval '8 hours');
SQL
cat > "$TMP/probe.py" <<'PY'
import hashlib, json, os, pathlib, subprocess, sys, time, urllib.error, urllib.request
stage = sys.argv[1]
p = pathlib.Path(os.environ['PROBE_DIR'])
state_path = p/'state.json'
s = json.loads(state_path.read_text()) if state_path.exists() else {}
base = os.environ['PROBE_BASE']
LOGIN = 'ana@example.invalid'
PASSWORD = os.environ['PROBE_PASSWORD']
def ck(value, label):
    if not value:
        raise AssertionError(stage + ': ' + label)
    with (p/'checks').open('a') as out: out.write('.\n')
    print('PASS '+stage+': '+label, flush=True)
def cli(*args):
    return subprocess.check_output([os.environ['PROBE_CLI'], *args], stderr=subprocess.PIPE).decode().strip()
def derived(token):
    """Token CSRF de N+1: sha256("atenea-csrf-v1:" + cookie)."""
    return hashlib.sha256(b'atenea-csrf-v1:'+token.encode()).hexdigest()
def call(method, path, body=None, session=None, csrf=None, device=None, raw=False):
    """Devuelve (estado, cabeceras, cuerpo) sin lanzar por un 4xx/5xx."""
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else b'')
    headers = {'Content-Type': 'application/octet-stream' if raw else 'application/json'}
    if session:
        headers['Cookie'] = ('atenea_one_session' if stage in ('nuevo', 'login', 'reupgrade') else 'atenea_session')+'='+s['tok'][session]
    if csrf:
        headers['X-CSRF-Token'] = csrf
    if device:
        ts, nonce = str(int(time.time())), os.urandom(16).hex()
        key = bytes.fromhex((p/device/'identity.key').read_text().strip())
        (p/'key.der').write_bytes(bytes.fromhex('302e020100300506032b657004220420')+key)
        message = b'atenea-one/api-auth/v1\0'+f'{method}\n{path}\n{ts}\n{nonce}\n'.encode()+hashlib.blake2s(data).digest()
        (p/'message').write_bytes(message)
        sig = subprocess.check_output(['openssl','pkeyutl','-sign','-rawin','-keyform','DER','-inkey',str(p/'key.der'),'-in',str(p/'message')], stderr=subprocess.PIPE).hex()
        headers = {'Authorization':f"AtDevice v1 device={s[device].replace('-','')}, ts={ts}, nonce={nonce}, sig={sig}", 'Content-Type':'application/json'}
    request = urllib.request.Request(base+path, data=data if method != 'GET' else None, headers=headers, method=method)
    try:
        with urllib.request.urlopen(request, timeout=20) as r:
            return r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()
def admin():
    """Sesión que administra la red: la de la cuenta local (la sembrada por SQL no tiene contraseña para volver a entrar)."""
    return 's4' if stage == 'retroceso' and 's4' in s['tok'] else 's2'
def req(path, body=None, method=None, device=None, raw=False, session=None, csrf=None):
    """Petición que debe salir bien. Con cookie, el token CSRF es el de la etapa salvo que se pase otro."""
    session = session or admin()
    method = method or ('POST' if body is not None else 'GET')
    if not device and csrf is None:
        csrf = csrf_of(session)
    code, _, result = call(method, path, body, None if device else session, csrf, device, raw)
    if code >= 400:
        raise RuntimeError(f'{stage} {method} {path}: HTTP {code} {result[:80]!r}')
    return result if raw else (json.loads(result) if result else None)
def csrf_of(session):
    """N+1 deriva el token de la cookie; N usa el guardado al crear la sesión."""
    return derived(s['tok'][session]) if stage in ('nuevo', 'login', 'reupgrade') else s['csrf'][session]
def status_of(path, body=None, method=None, **kw):
    method = method or ('POST' if body is not None else 'GET')
    session = kw.get('session', 's1')
    csrf = kw['csrf'] if 'csrf' in kw else csrf_of(session)
    return call(method, path, body, session, csrf)[0]
def cookie_of(headers):
    # ADR-042: las versiones anteriores al renombrado emiten atenea_session; N+1, atenea_one_session. Se aceptan ambas.
    for h in headers.get_all('Set-Cookie') or []:
        name, _, rest = h.partition('=')
        if name in ('atenea_one_session', 'atenea_session') and not rest.startswith(';'):
            return rest.split(';')[0]
    return None
def local(path, password):
    return call('POST', '/auth/local/'+path, {'login': LOGIN, 'password': password})
for attempt in range(60):
    try:
        urllib.request.urlopen(base+'/healthz', timeout=5).read(); break
    except Exception:
        if attempt == 59: raise
        time.sleep(1)
ck(True, 'healthz responde')
def enroll(name, net):
    cli('device-init','--dir',str(p/name))
    token=req(net+'/enrollment-tokens',{'ttl_secs':3600})['token']
    d=req('/api/v1/enroll',{'token':token,'bundle':(p/name/'bundle.bin').read_bytes().hex(),'name':'lab-'+name,'config_v3':True})
    s[name]=d['device_id']
    ck(d['status']=='pending',name+' inscrito pendiente por API')
    ck(req(net+'/devices/'+s[name]+'/approve',{})['status']=='approved',name+' aprobado')
def config(name):
    return req('/api/v1/device/config',device=name,raw=True)
def peers_in(b):
    """Pares de una configuración firmada (AOCF v1 + certificado 178 + longitud 4 + cuerpo + firma 64)."""
    body=b[187:-64]
    o=133
    for with_len in (False, True):
        n=body[o]; o+=1
        for _i in range(n):
            o+=1+(4 if body[o]==4 else 16)+(1 if with_len else 0)
    return int.from_bytes(body[o:o+2],'big')
def N(key):
    return '/api/v1/networks/'+s[key]
def autos(name):
    return sorted(req(N('auto')+'/devices/'+s[name]+'/auto-peers'))
def write_status(session, csrf=None):
    """Una escritura cualquiera con cookie: crear una organización."""
    return status_of('/api/v1/orgs', {'name': f'{stage}-{session}-{os.urandom(3).hex()}'}, csrf=csrf if csrf is not None else csrf_of(session), session=session)
if stage=='N':
    s['tok']={'s1':os.environ['UPGRADE_SESSION']}
    s['csrf']={'s1':os.environ['UPGRADE_CSRF']}
    code, headers, _ = call('POST','/auth/local/register',{'login':LOGIN,'password':PASSWORD,'display_name':'Ana sintética'})
    ck(code==201 and cookie_of(headers),'N: una cuenta local se registra y abre sesión')
    s['tok']['s2']=cookie_of(headers)
    code, _, body = call('GET','/api/v1/session',session='s2')
    s['csrf']['s2']=json.loads(body)['csrf_token']
    ck(code==200 and s['csrf']['s2'],'N: la sesión de la cuenta local trae su token CSRF guardado')
    s['org']=req('/api/v1/orgs',{'name':'rollback-org'})['id']
    root=cli('root-init','--out',str(p/'root.key')).splitlines()[-1]
    s['auto']=req('/api/v1/orgs/'+s['org']+'/networks',{'name':'auto','ipv4_cidr':'10.46.0.0/24','ipv6_cidr':'fd46::/64','root_anchor':root})['id']
    cli('issuer-cert','--root',str(p/'root.key'),'--issuer-key',os.environ['PROBE_ISSUER'],'--network-id',s['auto'].replace('-',''),'--serial','1','--valid-days','30','--out',str(p/'issuer.cert'))
    req(N('auto')+'/issuer-cert',(p/'issuer.cert').read_bytes(),'PUT',raw=True)
    for name in ('a','b','c'):
        enroll(name,N('auto'))
    req(N('auto')+'/devices/'+s['a']+'/auto-peers/'+s['c'],method='DELETE')
    ck(autos('a')==[s['b']],'N: la exclusión a–c deja a a solo con b')
    ck(peers_in(config('a'))==1 and peers_in(config('b'))==2,'N: configuraciones firmadas de a y b con 1 y 2 pares')
    ck(write_status('s1')==201 and write_status('s2')==201,'N: las dos sesiones escriben con su token guardado')
elif stage=='nuevo':
    for name in ('s1','s2'):
        code, _, body = call('GET','/api/v1/session',session=name,csrf=None)
        ck(code==200 and json.loads(body)['csrf_token']==derived(s['tok'][name]),f'N+1: la sesión {name} (creada por N) sigue viva y recibe el token derivado')
        ck(write_status(name,csrf=s['csrf'][name])==403,f'N+1: el token guardado por N en {name} ya no vale (403)')
        ck(write_status(name)==201,f'N+1: {name} escribe con el token derivado de su cookie')
    ck(autos('a')==[s['b']] and peers_in(config('a'))==1,'N+1: las conexiones de N siguen igual')
    ck(peers_in(config('b'))==2,'N+1: la configuración firmada de b sigue con 2 pares')
    for i in range(5):
        ck(local('login','incorrecta-'+str(i))[0]==401,f'N+1: contraseña errónea {i+1} de 5 rechazada con 401')
    ck(local('login',PASSWORD)[0]==429,'N+1: tras 5 fallos desde la misma IP, ni la contraseña correcta entra')
elif stage=='login':
    code, headers, _ = local('login',PASSWORD)
    s['tok']['s3']=cookie_of(headers) or ''
    ck(code==204 and s['tok']['s3'],'N+1: con el bloqueo vencido la contraseña correcta inicia sesión')
    code, _, body = call('GET','/api/v1/session',session='s3',csrf=None)
    ck(code==200 and json.loads(body)['csrf_token']==derived(s['tok']['s3']),'N+1: la sesión nueva recibe el token derivado')
    ck(write_status('s3')==201,'N+1: la sesión nueva escribe')
elif stage=='retroceso':
    ck(autos('a')==[s['b']] and autos('c')==[s['b']],'N sobre 0022–0025: las conexiones de a y c siguen iguales')
    ck(peers_in(config('a'))==1 and peers_in(config('b'))==2 and peers_in(config('c'))==1,'N: las configuraciones firmadas llevan los mismos pares (1, 2, 1)')
    ck(req('/api/v1/device/status?config_v3=true',{'paths':[]},device='b') is None,'N acepta el informe con ?config_v3=true')
    for name in ('s1','s2','s3'):
        read = call('GET','/api/v1/orgs',session=name)[0]
        session = call('GET','/api/v1/session',session=name)[0]
        write = write_status(name,csrf=derived(s['tok'][name]))
        print(f'  {name}: lectura {read}, GET /session {session}, escritura {write}', flush=True)
        ck(read==200,f'N: la sesión {name} (sin token CSRF tras la 0023) aún puede leer')
        ck(session==403,f'N: GET /session de {name} responde 403, el panel no obtiene token')
        ck(write>=400,f'N: la sesión {name} no puede escribir (hay que iniciar sesión de nuevo)')
    code, headers, _ = local('login',PASSWORD)
    s['tok']['s4']=cookie_of(headers) or ''
    ck(code==204 and s['tok']['s4'],'N: un inicio de sesión real en N sobre el esquema 1–25 funciona')
    code, _, body = call('GET','/api/v1/session',session='s4')
    s['csrf']['s4']=json.loads(body)['csrf_token']
    ck(code==200 and s['csrf']['s4'],'N: la sesión nueva trae su token CSRF')
    ck(write_status('s4')==201,'N: la sesión nueva escribe')
    enroll('d',N('auto'))
    ck(peers_in(config('d'))==3,'N: d, aprobado durante el retroceso con la sesión nueva, se conecta con a, b y c')
elif stage=='reupgrade':
    ck(autos('d')==sorted([s['a'],s['b'],s['c']]),'N+1: d conserva lo aprobado por N')
    for name in ('s1','s2','s3','s4'):
        ck(write_status(name)==201,f'N+1: la sesión {name} escribe con el token derivado, también la creada por N')
    enroll('e',N('auto'))
    ck(peers_in(config('e'))==4,'N+1: una aprobación nueva se conecta con los cuatro anteriores')
state_path.write_text(json.dumps(s))
PY
probe() {
  PROBE_DIR=$TMP PROBE_BASE="http://127.0.0.1:$CP_PORT" PROBE_CLI=$TMP/bin/atenea-one PROBE_ISSUER=$TMP/issuer.key \
    PROBE_PASSWORD=$ACCOUNT_PASSWORD UPGRADE_SESSION=$SESSION_TOKEN UPGRADE_CSRF=$CSRF_TOKEN python3 "$TMP/probe.py" "$1"
}
start "$TMP/bin/n"
probe N
stop
# Lo que no son sesiones: la 0023 solo vacía los tokens CSRF, así que el resto de los datos no puede cambiar.
cat > "$TMP/fingerprint.sql" <<'SQL'
SELECT md5(string_agg(v,E'\n' ORDER BY v)) FROM (
 SELECT to_jsonb(t)::text v FROM devices t
 UNION ALL SELECT to_jsonb(t)::text FROM networks t
 UNION ALL SELECT to_jsonb(t)::text FROM network_auto_exceptions t
 UNION ALL SELECT to_jsonb(t)::text FROM access_policies t
 UNION ALL SELECT to_jsonb(t)::text FROM ip_allocations t
 UNION ALL SELECT to_jsonb(t)::text FROM users t
 UNION ALL SELECT to_jsonb(t)::text FROM local_credentials t
 UNION ALL SELECT to_jsonb(t)::text FROM organizations t
 UNION ALL SELECT to_jsonb(t)::text FROM memberships t
) fixture;
SQL
BASELINE=$(sql < "$TMP/fingerprint.sql")
SESSIONS_BEFORE=$(sql -c "SELECT count(*) FROM sessions")
expect_sql "SELECT count(*) FROM sessions WHERE csrf_hash IS NOT NULL AND csrf_token <> ''" "$SESSIONS_BEFORE" 'N: todas las sesiones siembran su token CSRF en la base'
dump_hash() {
  docker exec "$PG" pg_dump -U postgres -d atenea --no-owner --no-privileges |
    awk '!/^\\(un)?restrict /' | shasum -a 256 | cut -c1-64
}
printf '\nFASE 2: N+1 con las migraciones 0022–0025\n'
migrate "$TMP/bin/n1"
check_versions "$(versions_to 25)"
ok 'historial 1–25 exitoso'
[ "$HISTORY" = "$(checksums 21)" ]; ok 'checksums 1–21 intactos al migrar'
[ "$BASELINE" = "$(sql < "$TMP/fingerprint.sql")" ]; ok 'redes, dispositivos, políticas, cuentas y organizaciones intactos al migrar (la 0023 solo toca sessions)'
expect_sql "SELECT count(*) FROM sessions" "$SESSIONS_BEFORE" 'ninguna sesión se borra al migrar'
expect_sql "SELECT count(*) FROM sessions WHERE csrf_hash IS NOT NULL OR csrf_token <> ''" 0 'la 0023 vacía el token CSRF de todas las sesiones'
expect_sql "SELECT count(*) FROM information_schema.tables WHERE table_name='login_failures'" 1 'la tabla login_failures existe tras la 0022'
expect_sql "SELECT count(*) FROM pg_indexes WHERE indexname IN ('access_policies_network','audit_config_issue','sessions_user','enrollment_tokens_network','enrollment_tokens_device')" 5 'los cinco índices de la 0024 y la 0025 existen'
start "$TMP/bin/n1"
probe nuevo
expect_sql "SELECT failed_attempts||':'||(locked_until > now()) FROM login_failures WHERE login='ana@example.invalid'" '5:true' 'la 0022 registra 5 fallos y el bloqueo de esa cuenta e IP'
sql -c "UPDATE login_failures SET locked_until = now() - interval '1 second'" >/dev/null
probe login
expect_sql "SELECT count(*) FROM login_failures" 0 'un inicio de sesión correcto borra el contador de fallos'
stop
printf '\nFASE 3: retroceso por binario, arranque normal N sin --migrate\n'
start "$TMP/bin/n"
probe retroceso
stop
check_versions "$(versions_to 25)"
ok 'historial 1–25 intacto tras arrancar N'
expect_sql "SELECT approval_order||':'||auto_connect_on_approval FROM devices WHERE name='lab-d'" '4:true' 'd, aprobado por N, tiene el orden 4 y el ajuste true'
printf '\nFASE 4: negativo N --migrate sobre 0022–0025\n'
BEFORE=$(dump_hash)
set +e
migrate "$TMP/bin/n" > "$TMP/negative.txt" 2>&1
NEGATIVE_RC=$?
set -e
printf 'NEGATIVO exit=%s; salida exacta:\n' "$NEGATIVE_RC"
awk '1' "$TMP/negative.txt"
[ "$NEGATIVE_RC" -ne 0 ]; ok 'N --migrate rechaza BD con 0022–0025 (código distinto de 0)'
[ "$BEFORE" = "$(dump_hash)" ]; ok 'base completa e historial no cambiaron tras el negativo'
printf '\nFASE 5: re-upgrade N+1 idempotente y persistencia\n'
BEFORE=$(dump_hash)
migrate "$TMP/bin/n1"
[ "$BEFORE" = "$(dump_hash)" ]; ok 'migración N+1 idempotente, sin cambios en la base'
check_versions "$(versions_to 25)"
ok 'historial final 1–25 exitoso'
start "$TMP/bin/n1"
probe reupgrade
stop
expect_sql "SELECT string_agg(approval_order::text,',' ORDER BY approval_order) FROM devices" '1,2,3,4,5' 'los órdenes siguen siendo 1 a 5 sin huecos ni repetidos'
printf 'PASS retroceso 0.1.45 → 0.1.44 completo en %s s; solo control plane/PostgreSQL sintéticos\n' "$((SECONDS-START))"
