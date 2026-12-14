# Control plane

Monolito Axum y PostgreSQL: OIDC, sesiones, organizaciones, RBAC, IPAM, enrolamiento y emisión de configuraciones firmadas. Contrato: [`control-plane-v1`](../../docs/api/control-plane-v1.md). No almacena claves privadas de dispositivos ni la clave raíz.

## Configuración y arranque

PostgreSQL 17 es la versión del entorno de integración. Termine TLS en un proxy de confianza y mantenga el puerto de PostgreSQL fuera de Internet. Registre en el proveedor OIDC el callback exacto y habilite Authorization Code; MFA corresponde al proveedor.

Puede usar un TOML indicado por `ATENEA_ONE_CP_CONFIG`; sus claves son los nombres de la tabla en minúsculas. Las variables `ATENEA_ONE_CP_*` prevalecen sobre el fichero. Las antiguas `ATENEA_CP_*` se ignoran.

| Sufijo de variable | Valor / función |
| --- | --- |
| `DATABASE_URL`, `DATABASE_URL_FILE` | URL PostgreSQL del rol de aplicación, obligatoria; alternativa por fichero de secreto |
| `LISTEN` | `127.0.0.1:8080` |
| `METRICS_LISTEN` | `127.0.0.1:9101`; `GET /metrics` en listener separado sin autenticación; nunca publicar/proxificar. [Operación](../../docs/operations/observabilidad.md) |
| `PUBLIC_URL` | URL pública que se entrega en `join` y en el código de red (debe ser `https://`, sin barra final, ≤ 100 bytes para generar el código); valor local predeterminado `http://127.0.0.1:8080` |
| `OIDC_ISSUER` | URL del emisor; discovery y JWKS validan los ID tokens |
| `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `OIDC_CLIENT_SECRET_FILE` | Cliente OIDC registrado; secreto directo o por fichero |
| `OIDC_REDIRECT_URL` | URL pública exacta de `/auth/callback` |
| `ISSUER_KEY_FILE` | Fichero regular **0400 o 0600**, sin permisos de grupo/otros, semilla hex del emisor (32 bytes) |
| `CONFIG_VALIDITY_SECS` | `300`; máximo `3600`, coherente con el lease del agente |
| `DEV_INSECURE_COOKIES` | `false`; `true` solo para HTTP local, emite aviso |
| `ENROLL_PER_MINUTE` | `10`; token bucket por IP de origen (IPv6 agrupado por /64) |
| `MAX_PENDING_JOIN_REQUESTS` | `20`; solicitudes de unión pendientes (`POST …/join-requests`) admitidas a la vez por red; la siguiente recibe `429 too_many_pending` |
| `JOIN_REQUEST_TTL_SECS` | `604800` (7 días); máximo `31536000`; las solicitudes pendientes de origen `request` más antiguas se eliminan de forma perezosa al recibir otra solicitud de la misma red. Nunca se tocan dispositivos aprobados, revocados ni pendientes creados con token |
| `LOGIN_PER_MINUTE` | `20`; intentos de `GET /auth/login` por IP cliente (IPv6 agrupado por /64; `429 rate_limited`); además máximo 10 000 flujos OIDC vigentes |
| `DEVICE_PER_MINUTE` | `30`; peticiones firmadas por minuto y dispositivo (`config`, `peers`, `status`, `routes`), comprobado tras verificar firma y antes de bloquear filas |
| `TRUSTED_PROXIES` | Lista de CIDR, p. ej. `["172.30.84.2/32"]`; vacía por defecto. Solo si el peer TCP pertenece a ella se usa `X-Real-IP` como IP cliente; en otro caso se ignora toda cabecera |
| `APPLICATION_ROLE` | Rol que recibe permisos limitados al aplicar migraciones |
| `WEB_DIR` | Opcional: directorio `apps/web/build/client`; sirve SPA y assets desde este mismo origen |

**IP cliente tras proxy.** El despliegue de referencia (HAProxy → Caddy → control plane) pasa la IP real con PROXY v2 y Caddy fija `X-Real-IP` con `header_up`, sustituyendo cualquier valor del cliente. La red interna dedicada `proxy` usa `172.30.84.0/29`: HAProxy ocupa `.3` (único origen PROXY v2 admitido por Caddy) y Caddy `.2` (único proxy admitido por el control plane). Los aliases `caddy-proxy` y `control-plane-proxy` pertenecen solo a esa red. Si el rango se solapa con el entorno, ajuste conjuntamente `ATENEA_ONE_PROXY_SUBNET`, `ATENEA_ONE_HAPROXY_PROXY_IP` y `ATENEA_ONE_CADDY_PROXY_IP` antes de actualizar el despliegue; las listas de confianza siguen esas direcciones exactas, no rangos privados completos. Fuera de compose configure `TRUSTED_PROXIES` con los peers concretos del proxy. Sin proxy confiable, todas sus peticiones comparten el cubo del peer TCP.

**IdP y MFA.** MFA corresponde al proveedor OIDC: producción exige un IdP con MFA. El Dex del ejemplo usa contraseña estática de un factor y no demuestra MFA; el control plane no comprueba `amr`/`acr`. El correo del ID token se guarda solo con `email_verified: true`; si el proveedor no lo declara o es `false`, `users.email` queda `NULL` y esa cuenta no puede añadirse a una organización por correo (sí por identificador de usuario).

**Higiene en memoria y BD.** Cachés de nonces y cubos de tasa limitadas a 65 536 entradas (al llenarse se rechaza con `429`, sin expulsar nonces vigentes). El muestreador purga cada minuto `oidc_flows` y `sessions` caducados, y las versiones de `configuration_versions` cuyo lease caducó hace más de 7 días (por lotes de 20 000 filas; siempre se conserva la última de cada dispositivo, de la que `issue` deriva la siguiente `config_version`). `config.issue` se audita como máximo una vez por dispositivo y hora; cada emisión queda en `configuration_versions`.

**Plazos.** El pool (20 conexiones) espera como máximo 5 s por una conexión libre y cada conexión del servicio lleva `lock_timeout` de 5 s y `statement_timeout` de 30 s; `--migrate` no los aplica. Un vencimiento se responde como cualquier fallo de base de datos (`500 internal`). Cada petición dispone además de 30 s desde que se leen las cabeceras, cuerpo incluido (`408 request_timeout`); el WebSocket de eventos solo queda sujeto hasta responder el `101`. El proceso no limita la lectura de cabeceras ni las conexiones inactivas (`axum::serve` no expone esos plazos).

**CIDR de red (F7).** `0004_network_cidr_private.sql` añade CHECK `NOT VALID` (privados ADR-007, IPv4 ≥ /8, IPv6 ≥ /32): se aplica a altas, sin invalidar redes existentes. Para validar las existentes (ADR-009 §7) ejecute `ALTER TABLE networks VALIDATE CONSTRAINT networks_ipv4_private` y `networks_ipv6_private`; falla sin modificar datos si hay una red fuera de rango, que debe migrarse manualmente. Mientras tanto, la emisión rechaza con `409 invalid_network_prefix` una red heredada inválida.

`DATABASE_URL_FILE` y `OIDC_CLIENT_SECRET_FILE` leen el fichero UTF-8 y eliminan únicamente CR/LF finales; un fichero vacío o ilegible impide arrancar, sin incluir su contenido en el error. La variable directa prevalece si se configura también; en contenedores configure solo `*_FILE`, con propietario UID del servicio y modo 0400.

Ejemplo sintético (no incluya secretos reales en el repositorio):

```sh
export ATENEA_ONE_CP_DATABASE_URL='postgres://atenea_app:CAMBIAR@127.0.0.1/atenea'
export ATENEA_ONE_CP_PUBLIC_URL='https://control.example.test'
export ATENEA_ONE_CP_OIDC_ISSUER='https://login.example.test'
export ATENEA_ONE_CP_OIDC_CLIENT_ID='atenea-one-control-plane'
export ATENEA_ONE_CP_OIDC_CLIENT_SECRET='CAMBIAR'
export ATENEA_ONE_CP_OIDC_REDIRECT_URL='https://control.example.test/auth/callback'
export ATENEA_ONE_CP_ISSUER_KEY_FILE='/ruta/privada/issuer.key'
RUST_LOG=info cargo run -p atenea-one-control-plane
```

`GET /healthz` comprueba la conexión a la base. Los registros no deben contener tokens, cookies, claves ni cuerpos de configuración. Use cookies seguras en producción: `HttpOnly`, `Secure`, `SameSite=Lax`; sesión absoluta de ocho horas e inactividad máxima de una hora. Para escribir con sesión, obtenga `csrf_token` de `GET /api/v1/session` y envíelo en `X-CSRF-Token`.

## Migraciones y permisos

El arranque normal **no** migra. Aplique SQLx con una conexión administrativa propietaria del esquema y `--migrate`; `APPLICATION_ROLE` concede al rol de aplicación los permisos necesarios y le quita `UPDATE`, `DELETE` y `TRUNCATE` de auditoría. No ejecute el servicio habitual como propietario ni superusuario: estos eluden la protección de permisos.

```sh
ATENEA_ONE_CP_DATABASE_URL='postgres://migrador:CAMBIAR@127.0.0.1/atenea' \
ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app \
cargo run -p atenea-one-control-plane -- --migrate
```

`--migrate` aplica las migraciones y termina, sin arrancar el servidor. Arranque después el servicio con la URL del rol limitado. El servicio rechaza roles con permisos de modificación destructiva de auditoría. El administrador de PostgreSQL debe configurar separadamente la contraseña/autenticación del rol; no publique ese secreto. Las migraciones versionadas están en `migrations/`. Haga copia y ensaye restauración antes de actualizar producción.

La **0.1.35** es el primer release con las migraciones 0015 a 0018 (la 0.1.34 llega hasta la 0014). Ensayado con `tests/stack/rollback-0018.sh` (binarios reales de la 0.1.34 y de esta versión, PostgreSQL 17 sintético; **no** con Ansible, Compose ni imágenes reales): el binario `0.1.34` arranca sobre el esquema `0018`, sirve las redes anteriores, inscribe dispositivos, crea redes propias y sigue sirviendo una red gestionada mientras su certificado valga (**no lo renueva**: caduca a los 30 días). **Con una red solo IPv4 no devuelve un error: la petición entra en pánico y corta la conexión** al listar la organización que la contiene, al leer la red y al pedir su configuración firmada (el proceso sigue vivo y sirve lo demás). Las cuentas propias no pueden entrar (404). `0.1.34 --migrate` sale con error sin cambiar nada, y volver a la 0.1.35 lo deja todo legible.

`main` aplica **0001–0018** (la 0.1.34 llega hasta la 0014; la 0015, cuentas propias de ADR-028, es posterior y aditiva: `users.personal_org_done`, `organizations.personal`, `local_credentials` y `recovery_codes`; la 0016, miembros por red e invitaciones de ADR-028: `network_members` y `network_invitations`, también aditiva; la 0017, redes gestionadas de ADR-029: `networks.root_mode` y `networks.root_wrapped`, aditiva y sin retroceso limpio si hay redes gestionadas; la 0018, direccionamiento elegible: `networks.ipv6_cidr` admite `NULL` y `ipv4_pool_start`/`ipv4_pool_end`, aditiva y sin retroceso limpio si hay redes solo IPv4, que un binario anterior no sabe leer). Según ADR-009 §7, migre **antes de desplegar el binario nuevo**, con N todavía sobre el esquema ampliado de N+1; el rollback cambia binarios, no deshace el esquema. `0005_ip_allocations_device_family.sql` añade `ip_allocations_device_family(device_id,family) INCLUDE(addr)` mediante `CREATE INDEX IF NOT EXISTS` normal dentro de la transacción SQLx. La creación bloquea brevemente las escrituras de `ip_allocations`: reserve una ventana pequeña antes del despliegue. Se conservan ambos índices únicos anteriores; no cambia IPAM ni la API. No use `CREATE INDEX CONCURRENTLY` dentro de esa transacción. `0011_configuration_versions_not_after.sql` añade `configuration_versions_not_after(not_after)` por el mismo mecanismo y con el mismo efecto: bloquea las escrituras de `configuration_versions` mientras se crea; no cambia columnas ni la API. `0012_device_versions.sql` (ADR-025) añade `devices.versions` y `devices.versions_at`, dos columnas con valor por defecto: aditiva, sin índices; el binario anterior funciona con ella. `0013_device_grants.sql` (ADR-026) crea `device_grants` y tres columnas de autoría delegada, y deja que `created_by` sea nulo en `enrollment_tokens` y `access_policies`: aditiva; el binario anterior no lee esas columnas. Su retroceso se ensayó con `tests/stack/rollback-0013.sh` (el binario de la 0.1.32 arranca sobre la `0013`; al revocar un dispositivo no borra su concesión, que queda huérfana e inocua): [guía de operación](../../docs/operations/administracion-delegada.md#retroceso). En el piloto se aplicó con la 0.1.33 y `--migrate` del binario anterior no se probó allí. `0014_device_grants_delegated.sql` (ADR-027) añade `device_grants.granted_by_device` (nulo si la concesión la dio un administrador, con borrado en cascada) y un índice parcial: aditiva; `granted_by` sigue siendo no nulo, así que el binario anterior sigue listando las concesiones delegadas. El binario anterior no ejerce `write:grants` y, al revocar a quien concedió, **no retira lo que concedió**: quedan concesiones cuyo origen ya no existe hasta que un administrador las retire. Su retroceso se ensayó con `tests/stack/rollback-0014.sh` (el binario de la 0.1.33 arranca sobre la `0014`; ver [guía de operación](../../docs/operations/administracion-delegada.md#retroceso-de-la-0014)).

La **0.1.36** añade la migración **0019** (ADR-031, conexiones automáticas): `networks.auto_connect` (desactivado en las redes existentes, activo por defecto en las nuevas), `devices.approval_order`, `devices.auto_connect_on_approval`, `devices.config_v3` y la tabla `network_auto_exceptions`. Es aditiva. Su retroceso (la 0.1.35 sobre `0019`) se ensaya en laboratorio con `tests/stack/rollback-0019.sh`: la 0.1.35 no emite las conexiones automáticas.

La **0.1.37** añade la migración **0020** (ADR-031, adenda): un disparador `BEFORE UPDATE OF status` en `devices` que, cuando un dispositivo pasa a `approved` con orden 0, le asigna el siguiente orden de su red y el ajuste `auto_connect` vigente. Cubre las aprobaciones que haga un binario anterior sobre el esquema nuevo, que antes quedaban con orden 0 y se conectaban solas al volver a subir. No cambia el comportamiento del código actual y no corrige lo aprobado antes de aplicarla. Se ensaya con `ATENEA_ONE_NEXT_REF=<revisión> tests/stack/rollback-0019.sh`. Con ella `main` aplica **0001–0020**.

## Emisor y certificado por red

1. En la estación offline, `atenea-one root-init --out /ruta/offline/root.key` crea la raíz e imprime el ancla pública. Guarde esa raíz **fuera del control plane**.
2. Prepare la semilla del emisor antes del primer arranque: en un directorio privado vacío de la estación de administración, `umask 077; openssl rand -hex 32 > issuer.key`. El RNG del sistema genera los 32 bytes; no escriba una clave a mano. Copie esta clave al servidor en un fichero 0400 (0600 también admitido), propietario del usuario del servicio, y configure `ISSUER_KEY_FILE`. Arranque el servicio, cree la organización y la red por API con el ancla pública de la raíz; obtendrá el UUID de red.
3. En la estación offline certifique esa misma clave: `atenea-one issuer-cert --root /ruta/offline/root.key --issuer-key /ruta/privada/issuer.key --network-id HEX32 --serial 1 --valid-days 30 --out /ruta/privada/issuer.cert`. `HEX32` es el UUID de red sin guiones. La raíz nunca se copia al servidor.
4. Cargue `issuer.cert` (178 bytes) por `PUT /api/v1/networks/UUID/issuer-cert`, cuerpo `application/octet-stream`, sesión admin/owner y CSRF. Se verifica red, raíz, firma y vigencia.
5. Para otra red del mismo proceso repita `issuer-cert` con la misma `issuer.key`, el nuevo UUID y un serial adecuado. `atenea-one issuer-init` también genera clave y certificado juntos cuando ya se conoce el identificador de red; no sustituya por accidente la clave del emisor de un proceso que sirve otras redes.

La emisión responde `503 issuer_unavailable` sin certificado adecuado o si este no cubre el lease completo. Renueve antes del vencimiento; no amplíe el lease para compensar una pérdida del canal de control. La configuración incluye solo dispositivos aprobados relacionados por políticas, junto con las reglas inversas necesarias para ACL sin estado.

**Antes de crear políticas: ACL sin estado y bidireccionalidad efectiva.** Cada
política genera una regla inversa con el mismo protocolo, selectores intercambiados
y **sin restricción de puertos**. Una política A→B `tcp/22` permite también a B
iniciar tráfico TCP a A en cualquier puerto, no solo responder a conexiones de A.
Revise ambos sentidos (también para subredes): estas políticas no expresan acceso
estrictamente unidireccional ni retorno limitado a conexiones ya iniciadas.

Cree un token de enrolamiento desde la red y entregue `join` por un canal seguro: contiene URL, token de un uso y ancla de confianza. El operador genera las claves con `atenea-one device-init --dir DIR` y ejecuta `atenea-one enroll --url URL --token TOKEN --dir DIR --name NOMBRE`. Compare la huella del bundle por otro canal antes de aprobar. Nunca coloque tokens reales en historial compartido ni documentación.

### Nombres de dispositivo (ADR-012)

Aplique también la migración `0006`: añade `name_source` (`admin` por defecto) y `hostname` nullable. Los nombres existentes se conservan como administrativos. Despliegue primero el servidor; actualizar agentes y CLI es una entrega separada.

El API de enrolamiento mantiene `name` obligatorio y admite `name_auto:true` para declararlo como nombre del sistema (`name_source=device`, `hostname=name`); omitido o `false` conserva el comportamiento anterior. Los informes de clientes compatibles admiten `hostname` opcional: se guarda el último conocido y solo cambia `name` cuando el origen es `device`.

Un administrador puede fijar `name` mediante el `PATCH` existente (pasa a `admin`) o enviar `{"use_system_name":true}` para restaurar el último hostname (`409 no_system_name` si aún no existe). Combinar esa opción con `name` devuelve `400 invalid_request`. Se recortan espacios y se admiten 1..64 caracteres Unicode sin controles C0/C1 ni U+202A–U+202E/U+2066–U+2069; el rechazo es `invalid_name` o `invalid_report`, según la ruta.

El inventario expone `name_source` y `hostname`. `GET /api/v1/device/peers`, con petición AtDevice firmada y dispositivo aprobado, devuelve `{device_id,name,role,services,versions,versions_at}` de los mismos pares que config (los servicios solo con informe de 120 s o menos; las versiones instaladas, ADR-025, la última lista informada con su fecha), bajo el mismo límite de tasa y con `Cache-Control: no-store`. Son metadatos no firmados para mostrar, nunca para identificar, autorizar, resolver DNS o enrutar. No cambia `DeviceConfig`. Detalle y compatibilidad: [contrato API §12](../../docs/api/control-plane-v1.md#12-nombres-de-dispositivo-adr-012), §20 (servicios) y §22 (versiones).

**Administración delegada (ADR-026).** Un administrador concede a un dispositivo aprobado permisos por red con un alcance (`PUT/DELETE /api/v1/networks/{net}/devices/{dev}/grant`, `GET …/grants`). El dispositivo los ejerce con su firma AtDevice bajo `/api/v1/device/admin/` (`grant`, `devices`, `policies`, `join-codes`, `devices/{dev}/approve|revoke`; código en `src/delegated.rs`): `403 grant_missing` sin el permiso y `403 out_of_scope` fuera del alcance, políticas solo entre dispositivos del alcance, aprobación por huella completa, como mucho 8 códigos vivos y 256 políticas por delegado, y 60 peticiones por minuto. El inventario y las políticas exponen `enrolled_by_device` y `created_by_device`. Detalle: [contrato API §23 y §24](../../docs/api/control-plane-v1.md#23-concesiones-de-administración-delegada-adr-026-fase-2).

## Panel, informes y métricas

Tras compilar `apps/web`, configure `ATENEA_ONE_CP_WEB_DIR` con su `build/client`.
Mantenga `PUBLIC_URL` igual al origen público del navegador: el WebSocket de
`/api/v1/networks/{net}/events` rechaza cualquier otro `Origin`. El proxy debe
reenviar el upgrade WebSocket y permitir conexiones persistentes/ping cada 25 s.
Se admiten ocho conexiones por usuario y 64 por proceso; no se configura CORS.
El panel usa la misma sesión OIDC, CSRF y permisos que REST. Sin `WEB_DIR`,
las rutas no API siguen devolviendo el error JSON habitual.

`0002_panel.sql` añade informes y muestras; aplique `--migrate` con
`APPLICATION_ROLE` para conceder permisos sobre las tablas nuevas sin permitir
modificar auditoría. No ejecute varias instancias: las secuencias, conexiones y
notificaciones son locales al proceso.

Los agentes con `[sync]` y lease vigente envían cada 15 s un informe firmado
a `POST /api/v1/device/status`. Los informes no contienen IPs externas ni claves,
solo UUID de pares, caminos, edad de recepción, RTT y nombre del relay conocido; los clientes compatibles también pueden informar el nombre del sistema (`hostname`).
Los fallos no bloquean el agente y aumentan `sync.report_errors` en su estado IPC.
El inventario distingue `online` (<90 s), `stale` (<600 s), `offline` y `unknown`;
es información declarada por el dispositivo, no una comprobación independiente.
No hay catálogo adicional de relays: se deriva de los nombres observados.

La tarea de muestreo toma una muestra al arrancar y cada 60 s a partir de los
informes de dispositivos aprobados, conserva siete días y se detiene limpiamente
con el proceso. `GET /api/v1/networks/{net}/metrics` devuelve datos reales o una
lista vacía, nunca puntos sintetizados. Un fallo de muestreo emite un aviso sin
datos sensibles; compruebe PostgreSQL y las migraciones si faltan muestras.
Las reglas de clasificación y caché, y las cabeceras de seguridad del contenido,
figuran en §10 del contrato.

## Subredes y DNS (fase 7)

Aplique `0003_routes_dns.sql` con `--migrate` y el rol administrativo antes de
actualizar el servicio. No hay dependencias nuevas. El router declara hasta ocho
CIDR privados canónicos mediante `POST /api/v1/device/routes` (firma de dispositivo,
una petición cada cinco segundos). La declaración no autoriza tráfico:
un admin debe aprobar cada ruta desde `/api/v1/networks/{net}/routes/{id}/approve`
con `{"snat":true}` o `{"snat":false}` explícito. Las aprobaciones se serializan
bajo bloqueo de la red y rechazan solapes con el túnel u otras rutas aprobadas.
Sin SNAT configure rutas de retorno en la LAN; con SNAT se pierde la atribución
del cliente en los registros de los hosts internos.

Las políticas pueden referirse a prefijos contenidos en una ruta aprobada.
Solo sus pares seleccionados reciben la ruta; retirarla o rechazarla elimina
su selección en la siguiente emisión sin romper las políticas huérfanas.
Revocar el dispositivo rechaza sus rutas. Las configuraciones sin novedades
siguen siendo v1, byte a byte; las que incluyen rutas o DNS son v2.

`PUT /api/v1/networks/{net}/dns` configura hasta tres servidores alcanzables
y ocho dominios de enrutamiento, por ejemplo
`{"servers":["10.77.0.1"],"domains":["lab.internal"]}`. No se captura DNS general.
Cada emisión omite los servidores que no caben en sus rutas autorizadas.
El inventario conserva `report.forwarding_ok`, `report.dns` y `report.routes`
declarados por el agente; una ruta `conflict` exige resolver el solape local,
no forzar su instalación. Los eventos `changed/routes` y `changed/dns`
requieren resincronización REST. Contrato completo y resoluciones: §11.

## Integración automatizada

```sh
apps/control-plane/tests/run.sh
# O una instancia PostgreSQL de pruebas existente:
ATENEA_ONE_TEST_DATABASE_URL='postgres://test:CAMBIAR@127.0.0.1/postgres' \
  apps/control-plane/tests/run.sh
```

Sin URL, el script exige Docker y arranca/reutiliza `atenea-one-control-plane-tests-pg17` con imagen `postgres:17`, puerto local dinámico y credenciales exclusivamente sintéticas. No borra el contenedor. Si hay URL, la conexión debe permitir `CREATE DATABASE`, `CREATE ROLE` y `SET ROLE`; use una instancia aislada, nunca producción. El script falla si no puede obtener una base real: no existe sustituto en memoria.

Cada prueba asíncrona crea una **base PostgreSQL independiente**, aplica migraciones y usa el router Axum con `tower::ServiceExt::oneshot`. Los helpers insertan usuario y sesión con hashes reales. Se elimina la base al terminar correctamente; un pánico puede dejar bases `atenea_one_test_*` y un rol `atenea_one_test_role_*` que el administrador puede retirar cuando no haya pruebas en marcha. `cargo test` directo sin URL omite la integración con diagnóstico explícito; esto **no demuestra** cobertura PostgreSQL. CI debe usar `tests/run.sh` para impedir esa omisión.

La prueba optativa de [conexiones automáticas](../../docs/architecture/ADR-031-conexiones-automaticas-por-aprobacion.md) genera 500 identidades sintéticas en **una sola red** y pide 500 renovaciones HTTP con concurrencia dos. Con `ATENEA_ONE_TEST_DATABASE_URL` de laboratorio: `cargo test -p atenea-one-control-plane --test auto_mesh_scale -- --ignored --nocapture`. Mide emisión por el router y verificación del fichero; no simula 500 máquinas ni mide ancho de banda del túnel.

Cobertura implementada de §8:

- Aislamiento entre organizaciones, ocultación `404`, permisos member/admin y último owner.
- Tokens inexistentes, caducados y usados; doce consumos concurrentes con exactamente un ganador.
- Aprobaciones concurrentes, unicidad SQL de direcciones, agotamiento de CIDR, reutilización tras revocar y límite de 500 dispositivos aun con direcciones libres. La cuota personal y el rango de reparto pueden ser menores.
- Prueba de posesión inválida, colisiones de identidad/Noise/UUID y rollback del consumo del token.
- Fichero de configuración aceptado por `atenea_one_identity::verify_config` con claves y estado locales; versiones crecientes, políticas inversas, eliminación de pares revocados/pendientes y al borrar políticas; errores de emisor, firma, reloj y replay.
- Fronteras adicionales: CIDR solapados, selectores y puertos inválidos, prefijos fuera de red, desbordamiento de reglas compiladas con rollback, certificados fuera de red/raíz/vigencia o con firma inválida y límite de tasa independiente por IP.
- CSRF ausente/incorrecto, expiración absoluta, inactividad y logout.
- Proveedor OIDC HTTP local con discovery, JWKS y token **firmado RS256 por jsonwebtoken**: PKCE S256, state/cookie de navegador, issuer, audience, nonce, expiración, firma y flujo de un uso; el correo solo se guarda con `email_verified: true`. La clave RSA de 2048 bits se genera en memoria una vez por proceso de pruebas; no se almacena ni se publica ninguna clave privada.
- Eventos de todas las escrituras enumeradas, con el contenido del cambio en `detail` (políticas, dispositivos, direcciones asignadas, nombres), y denegación real de UPDATE/DELETE con `SET ROLE` sobre el rol limitado.
- Igualdad del OpenAPI publicado con `openapi()` generado. Regeneración: `cargo run -p atenea-one-control-plane -- --openapi > docs/api/openapi.json` y después `pnpm --filter @atenea-one/api-client generate`.
- Panel: inventario con IPs e informe firmado, validación y límite de tasa; muestreo/retención con reloj explícito; aislamiento de métricas y eventos; WebSocket TCP real con hello/cambios/Origin/límites y `seq` por red; SPA, rutas reservadas, CSP y caché.
- Límites: agrupación IPv6 por /64 en enrolamiento y login; plazos del pool (`lock_timeout` vence con la fila de red bloqueada y responde `500`); retención de `configuration_versions` conservando la última versión por dispositivo; índice `configuration_versions_not_after` en el plan del recuento de leases.

## E2E de laboratorio

Las pruebas anteriores no arrancan agentes, TUN ni tráfico. El E2E con control plane real, PostgreSQL 17, Dex (OIDC) y dos agentes con TUN en namespaces es `tests/network-lab/run-e2e.sh` (Docker; contenedores desechables). Comprueba enrolamiento, aprobación, políticas, sincronización, tráfico, revocación (peers y propio agente) y pérdida del canal de control. Resultados y límites: [`e2e-fase3b`](../../docs/operations/e2e-fase3b.md). No forma parte del CI (necesita contenedores privilegiados).
