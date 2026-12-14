# Control plane v1 (fase 3B)

- **Estado:** Base de fase 3B implementada y verificada (pruebas de integración contra PostgreSQL y E2E de laboratorio: [README](../../apps/control-plane/README.md) y [resultados E2E](../operations/e2e-fase3b.md)); extensiones de fase 6 descritas en §10. Pendientes: HTTPS y alta disponibilidad (fase 9).
- **Fecha:** 2026-10-24
- **Implementa:** `apps/control-plane` (monolito modular Axum + PostgreSQL). El panel (fase 6) y el cliente generado consumen este contrato; los agentes usan `GET /api/v1/device/config` y `POST /api/v1/enroll`.

## 1. Principios

- Monolito modular: un único binario. Módulos: `db` (migraciones SQLx), `auth` (OIDC, sesiones, CSRF), `orgs` (organizaciones y RBAC), `networks` (redes, IPAM), `devices` (enrolamiento, inventario, aprobación), `policies` (ACL), `issue` (emisión de configuración firmada), `audit`, `api` (rutas y errores), `config` (Figment, variables `ATENEA_CP_*`).
- **PostgreSQL es la fuente de verdad.** Estado efímero (nonces de peticiones de dispositivo, flujos OIDC) en memoria o en tablas con TTL; se puede reconstruir.
- **El control plane nunca recibe claves privadas de dispositivos.** Recibe el `DeviceBundle` público.
- **La clave raíz NO vive en el control plane (ADR-005).** El control plane guarda solo la clave del emisor (fichero 0600) y, por red, el certificado de emisor firmado offline por la raíz.
- Autorización en el backend (RBAC por organización); la interfaz no es una barrera.
- Errores JSON uniformes `{"error": {"code": "snake_case", "message": "..."}}` con código HTTP coherente; nunca se devuelven trazas internas ni detalles de SQL.
- Tiempos en UTC; identificadores en la API como UUID en texto (los de red y dispositivo son los 16 bytes del contrato en forma UUID).

## 2. Modelo de datos

Migraciones versionadas en `apps/control-plane/migrations/`. Restricciones obligatorias (las pruebas las ejercitan):

| Tabla | Columnas clave y restricciones |
| --- | --- |
| `organizations` | `id uuid pk`, `name text not null`, `created_at` |
| `users` | `id uuid pk`, `oidc_issuer text`, `oidc_subject text`, `email text null`, `display_name text null`, `personal_org_done bool`, `created_at`; `unique(oidc_issuer, oidc_subject)`. Una cuenta propia (§26) usa `oidc_issuer = 'local'` y el correo en minúsculas como `oidc_subject` |
| `local_credentials` | `user_id uuid pk`, `login text unique` (correo sin verificar, en minúsculas), `password_hash text` (Argon2), `created_at`; `failed_attempts` y `locked_until` ya no se usan: el bloqueo vive en `login_failures` (`login`, `ip_group`, `failed_attempts`, `locked_until`, `updated_at`; `pk(login, ip_group)`; migración 0022). `recovery_codes` guarda solo el SHA-256 de cada código y si se usó (§26) |
| `memberships` | `org_id`, `user_id`, `role in ('owner','admin','member')`; `pk(org_id, user_id)` |
| `sessions` | `id` = hash SHA-256 del token de sesión (el token solo existe en la cookie), `user_id`, `created_at`, `expires_at`, `last_seen_at`; `csrf_hash` y `csrf_token` ya no se usan (nulo y vacío desde la migración 0023) |
| `oidc_flows` | `state_hash pk`, `pkce_verifier`, `nonce`, `created_at`, `expires_at` (10 min); se consume una sola vez |
| `networks` | `id uuid pk` (= `network_id` del contrato), `org_id`, `name`, `ipv4_cidr cidr`, `ipv6_cidr cidr null`, `root_anchor bytea(32)` (clave pública de la raíz: la fija el administrador en el modo propio y la genera el servidor en el gestionado, §28), `issuer_cert bytea null` (178 bytes), `created_at`; además `root_mode`, `root_wrapped`, `ipv4_pool_start`/`ipv4_pool_end`, `join_policy` y `auto_connect` (§13, §28, §29); `unique(org_id, name)`; los CIDR de redes de una misma organización no se solapan, y un IPv4 que toque el bloque reservado `10.64.0.0/10` tampoco puede solapar el de ninguna red de ninguna organización (`409 overlapping_network`; fuera de ese bloque dos organizaciones pueden repetir rango) |
| `devices` | `id uuid pk` (= `device_id`), `network_id`, `name`, `status in ('pending','approved','revoked')`, `noise_pubkey bytea(32)`, `identity_pubkey bytea(32)`, `bundle bytea(146)`, `endpoints jsonb` (lista de `"ip:puerto"` indicada por el administrador), `enrolled_at`, `approved_at`, `revoked_at`, `last_config_at`; `unique(network_id, noise_pubkey)`; `unique(network_id, identity_pubkey)` |
| `ip_allocations` | `network_id`, `device_id`, `family smallint in (4,6)`, `addr inet`; `unique(network_id, addr)`, `unique(network_id, device_id, family)` |
| `enrollment_tokens` | `id uuid pk`, `network_id`, `token_hash bytea unique` (SHA-256; el token en claro solo se muestra al crearlo), `created_by`, `created_at`, `expires_at`, `auto_approve bool`, `consumed_at null`, `consumed_by_device null` |
| `access_policies` | `id uuid pk`, `network_id`, `src`, `dst` (cada uno `kind in ('any','device','prefix')` con `device_id`/`prefix` según el tipo), `proto smallint` (0, 1, 6, 17, 58), `port_min int`, `port_max int`, `created_by`, `created_at` |
| `configuration_versions` | `id bigserial`, `device_id`, `version bigint`, `config_hash bytea`, `not_before`, `not_after`, `issued_at`, `issuer_serial`; `unique(device_id, version)`; índice `configuration_versions_not_after(not_after)` (migración 0011); retención de 7 días en §21 |
| `audit_events` | `id bigserial`, `at`, `actor_kind in ('user','device','system')`, `actor_id text`, `org_id null`, `network_id null`, `action text`, `target text`, `detail jsonb`; solo inserciones (el rol de aplicación no tiene `UPDATE` ni `DELETE` sobre esta tabla) |

**IPAM.** Cada red tiene un CIDR IPv4 y uno IPv6. La asignación ocurre al **aprobar** un dispositivo, dentro de una transacción que bloquea la fila de la red (`SELECT … FOR UPDATE`): se toma la dirección libre más baja de cada familia (IPv4 sin dirección de red ni de difusión; IPv6 sin la dirección de red) y se insertan ambas asignaciones. Las restricciones únicas son la red de seguridad: ante una violación se reintenta una vez y después se devuelve `409`. Un dispositivo revocado libera sus direcciones. Tamaño máximo de red: 500 dispositivos aprobados (499 pares, límite del cuerpo v3; §29); superarlo devuelve `409 network_full`. Un agente que no declara `config_v3` sigue limitado a 256 pares y 256 reglas.

## 3. Autenticación y autorización

### 3.1 Administradores: OIDC + sesión

- OIDC Authorization Code con **PKCE (S256)**, `state` y `nonce`. Validar firma del ID token contra las claves del proveedor (JWKS por discovery), `iss`, `aud` (= `client_id`), `exp`, `nonce`. Configuración: `ATENEA_ONE_CP_OIDC_ISSUER`, `..._CLIENT_ID`, `..._CLIENT_SECRET`, `..._REDIRECT_URL`. En este flujo las contraseñas no se almacenan y el MFA lo aplica el proveedor. Las cuentas propias (§26) no pasan por OIDC: se autentican con una contraseña que el servidor guarda solo como hash Argon2, y comparten después la misma sesión, cookie y CSRF.
- `GET /auth/login` crea el flujo (guarda hash del `state`, verificador PKCE y `nonce`) y redirige. `GET /auth/callback` consume el flujo, intercambia el código, valida el ID token y crea o actualiza el usuario por (`iss`, `sub`). El correo del ID token se guarda solo si el proveedor declara `email_verified: true`; con `false` o sin la declaración, `users.email` queda `NULL` (también al repetir el inicio de sesión del mismo sujeto), porque la alta de miembros por correo busca en esa columna. Crea la sesión y fija la cookie `atenea_one_session` (ADR-042: la versión de transición acepta también `atenea_session`, y `GET /api/v1/session` la sustituye por la nueva con el mismo token; cerrar sesión borra las dos) (`HttpOnly`, `Secure` salvo en modo desarrollo explícito, `SameSite=Lax`, `Path=/`, duración 8 h absolutas, 1 h de inactividad).
- **CSRF:** toda petición con método distinto de `GET`/`HEAD`/`OPTIONS` que use sesión exige la cabecera `X-CSRF-Token` igual al valor devuelto por `GET /api/v1/session` (se compara su hash). Además, si lleva `Origin` debe coincidir con el origen de `PUBLIC_URL` (`403 invalid_origin`); sin la cabecera (curl, scripts) pasa, porque los navegadores siempre la envían en esas peticiones. Sin sesión válida: `401`. Sin CSRF válido: `403 csrf`.
- `POST /auth/logout` borra la sesión. Cada usuario tiene como mucho 20 sesiones vivas (`MAX_SESSIONS_PER_USER`): al abrir otra se cierran las más antiguas (su cookie pasa a `401`), también en el inicio de sesión local y OIDC.

### 3.2 Roles (por organización)

| Acción | owner | admin | member |
| --- | --- | --- | --- |
| Ver organización, redes, dispositivos, políticas y auditoría | sí | sí | sí |
| Crear/eliminar redes, subir certificado de emisor, crear tokens, aprobar/revocar dispositivos, gestionar políticas | sí | sí | no |
| Gestionar miembros y roles; eliminar la organización | sí | no | no |

Toda ruta de una red o dispositivo comprueba que el usuario pertenece a la **organización propietaria**; una red ajena responde `404` (no `403`) para no revelar su existencia. Una organización debe conservar siempre al menos un `owner`. Cualquier usuario autenticado puede crear organizaciones (queda como `owner`).

### 3.3 Dispositivos: petición firmada

Los agentes se autentican con la clave de identidad Ed25519 del dispositivo (ya registrada en el enrolamiento). Cabecera:

```
Authorization: AtDevice v1 device=<hex 16 bytes>, ts=<unix s>, nonce=<hex 16 bytes>, sig=<hex 64 bytes>
```

`sig = Ed25519(identity_sk, "atenea-one/api-auth/v1\0" ‖ METHOD ‖ "\n" ‖ PATH_Y_QUERY ‖ "\n" ‖ ts ‖ "\n" ‖ nonce ‖ "\n" ‖ BLAKE2s-256(cuerpo))` (`METHOD` en mayúsculas; `ts` y `nonce` en el mismo texto que la cabecera). El servidor exige `|now − ts| ≤ 60 s`, rechaza un `nonce` repetido dentro de 120 s (caché en memoria; con varias instancias, tabla con TTL), busca el dispositivo y verifica con `verify_strict`. Un dispositivo `revoked` o `pending` autenticado recibe `403 device_not_approved` (no se emite configuración). Fallos de firma, desfase de reloj o repetición: `401 invalid_signature` (misma respuesta, sin distinguir la causa). La construcción y verificación viven en `atenea-one-identity` (`api_auth`), compartida por servidor y agente.

Excepción de estado para la retirada propia: `POST /api/v1/device/leave` admite `pending`, `approved` y `revoked` con idéntica autenticación, tolerancia temporal y anti-replay (§14). No entrega configuración ni eleva permisos.

## 4. API REST

Prefijo `/api/v1`. Cuerpos JSON salvo indicación. Las rutas con `{org}`, `{net}`, `{dev}` usan UUID.

| Método y ruta | Acceso | Descripción |
| --- | --- | --- |
| `GET /healthz` | público | `200` si la base responde |
| `GET /auth/login`, `GET /auth/callback`, `POST /auth/logout` | público / sesión | Ver §3.1 |
| `GET /api/v1/session` | sesión | Usuario, token CSRF y membresías |
| `POST /api/v1/orgs` `{name}` | sesión | Crea la organización; el creador es `owner` |
| `GET /api/v1/orgs` | sesión | Organizaciones del usuario |
| `GET /api/v1/orgs/{org}/members`; `PUT …/members/{user}` `{role}`; `DELETE …/members/{user}` | member / owner / owner | Ver `PUT` también añade un usuario ya registrado (por `user` id) |
| `POST /api/v1/orgs/{org}/members` `{email, role}` | owner | Añade o cambia el rol por correo exacto sin distinguir mayúsculas; usuario ya registrado (§16) |
| `PATCH /api/v1/orgs/{org}` `{name}` | owner | Renombra organización; `200 {id, name}` (§16) |
| `PATCH /api/v1/networks/{net}` `{name?, auto_connect?}` | admin | Renombra la red y/o cambia `auto_connect` (§29); `200 Network` (§16) |
| `POST /api/v1/orgs/{org}/networks` `{name, ipv4_cidr?, ipv6_cidr?, ipv6?, ipv4_pool?, root_anchor?, auto_connect?}` | admin | Solo `name` es obligatorio. Con `root_anchor` (hex, 32 bytes) la raíz es del usuario (modo propio); sin él la red es gestionada: el servidor genera y guarda la raíz cifrada (`409 managed_unavailable` si no tiene clave de envoltura; §28). Sin CIDR se asignan solos y `ipv6: false` crea una red solo IPv4 (§28). Genera `network_id`. `auto_connect` vale `true` por defecto (§29) |
| `GET /api/v1/orgs/{org}/networks`; `GET /api/v1/networks/{net}` | member | Lista y detalle (incluye si hay certificado de emisor) |
| `PUT /api/v1/networks/{net}/issuer-cert` (cuerpo binario 178 bytes) | admin | Valida que el certificado parsea, que su `network_id` coincide, que está firmado por `root_anchor`, que sigue vigente y que es de la clave de emisor del servidor (`400 wrong_issuer` si no). **Rechaza con `409 serial_rollback` un serial menor que el del certificado instalado** (los agentes lo rechazarían como `issuer_rollback` y perderían el lease); el mismo serial se acepta. Un certificado instalado ilegible no lo impide. *Desde la versión posterior a la 0.1.6; la 0.1.6 y anteriores no lo comprueban.* |
| `DELETE /api/v1/networks/{net}` | admin | Elimina la red y sus dispositivos (cascada) |
| `POST /api/v1/networks/{net}/enrollment-tokens` `{ttl_secs, auto_approve?, role?}` | admin | Devuelve `{token, expires_at, join, code, root_anchor_fingerprint}`; `join` agrupa `url`, `token`, `network_id` y `root_anchor`; `code` es el código de red **con** el token (§13; `null` si el nombre de la red o `PUBLIC_URL` no caben en el formato). `ttl_secs` entre 60 y 86400. `role`: `device` (por defecto) o `server`, heredado al inscribirse (§15). El token (256 bits aleatorios, base64url) se devuelve solo una vez |
| `GET /api/v1/networks/{net}/devices` `?revocados=0\|1` | member | Inventario. Los revocados no se borran y crecen sin límite: `?revocados=0` los omite (el panel lo usa por defecto y los carga a petición); `1` u omitido, el inventario completo; otro valor, `400 invalid_request` |
| `POST /api/v1/networks/{net}/devices/{dev}/approve` | admin | Asigna IPv4+IPv6 en transacción; `409` si ya está aprobado o si la red está llena |
| `POST /api/v1/networks/{net}/devices/{dev}/revoke` | admin | Marca `revoked`, libera direcciones; el dispositivo deja de recibir configuración y desaparece de la de sus peers en la siguiente emisión |
| `PATCH /api/v1/networks/{net}/devices/{dev}` `{name?, use_system_name?, endpoints?, role?}` | admin | Nombre administrativo o vuelta al nombre del sistema (§12); `endpoints`: lista de `ip:puerto`; cambio de rol con auditoría (§15) |
| `GET /api/v1/networks/{net}/devices/{dev}/auto-peers` | member | UUID de los dispositivos con conexión automática con este (§29) |
| `DELETE /api/v1/networks/{net}/devices/{dev}/auto-peers/{peer}` | admin | Excluye una conexión automática: `204`; `404` si no es automática (§29) |
| `GET/POST /api/v1/networks/{net}/connect-approved` | admin / admin | Vista previa (no escribe) y aplicación de «conectar todos los aprobados actuales»; `409 stale_preview` si `approved` no coincide (§29, ADR-034) |
| `GET/POST /api/v1/networks/{net}/policies`; `DELETE …/policies/{id}` | member / admin / admin | Cada política se valida: selectores existentes en la red, prefijos dentro de los CIDR de la red, puertos coherentes (solo TCP/UDP, `port_min ≤ port_max`), como máximo 256 políticas |
| `GET /api/v1/networks/{net}/audit?limit=&before=` | member | Eventos de auditoría de la red, paginados |
| `POST /api/v1/enroll` `{token, bundle (hex, 146 bytes), name, name_auto?, config_v3?}` | token | Ver §5 y §12; `name_auto` por defecto `false`; `config_v3` por defecto `false` (§29) |
| `PUT /api/v1/networks/{net}/join-policy` `{policy}` | admin | `cerrada` \| `con_solicitud` (§13) |
| `GET /api/v1/networks/{net}/join-code` | admin | Código de red sin token y huella de la raíz (§13) |
| `POST /api/v1/networks/{net}/join-requests` `{bundle, name, name_auto?, config_v3?}` | público | Solicitud de unión sin token (§13); `config_v3` por defecto `false` (§29) |
| `GET /api/v1/device/config` | dispositivo (§3.3) | Ver §6 |
| `GET /api/v1/device/peers` | dispositivo (§3.3) | Nombres, roles y servicios publicados (§20) no firmados de los mismos pares autorizados que config; `Cache-Control: no-store` (§12, §15, §20) |
| `POST /api/v1/device/leave` (cuerpo vacío) | dispositivo (§3.3) | Revoca únicamente la identidad firmante, también pendiente; idempotente (§14) |
| `GET /api/v1/server/info` | dispositivo aprobado (§3.3) | Versión y commit del control plane, hora y caducidad del certificado de emisor de su propia red; `Cache-Control: no-store` (§15) |
| `GET /api/v1/server` | sesión con alguna membresía | Versión y commit del control plane y hora UTC; no requiere firma de dispositivo (§16) |
| `GET/POST /api/v1/networks/{net}/invitations`; `DELETE …/invitations/{id}` | owner | Invitar a una red como `viewer` o `enroller` (§27) |
| `POST /api/v1/invitations/accept` `{token}` | sesión | Acepta una invitación (§27) |
| `GET /api/v1/shared-networks` | sesión | Redes a las que la cuenta pertenece por invitación (§27) |
| `DELETE /api/v1/networks/{net}/membership` | sesión | El miembro por invitación abandona la red: `204`; `404` si no lo es (un miembro de la organización no pasa por aquí). No revoca los dispositivos que aprobó (§27) |
| `GET /api/v1/issuer` | sesión | Clave pública del emisor del servidor (§26) |
| `POST /auth/local/register`, `POST /auth/local/login`, `POST /auth/local/recover`, `GET /auth/local/options` | público | Cuentas propias con contraseña, sin OIDC (§26) |
| `GET/POST /api/v1/orgs/{org}/service-tokens`; `DELETE …/service-tokens/{id}` | owner | Tokens de servicio de solo lectura (§19) |
| `GET /api/v1/networks/{net}/grants`; `PUT/DELETE …/devices/{dev}/grant` | member / admin / admin | Concesiones de administración delegada (§23) |
| `/api/v1/device/admin/…`: `GET grant`, `grants`, `devices`, `policies`; `POST policies`, `DELETE policies/{id}`, `POST join-codes`, `POST devices/{dev}/approve` y `…/revoke`, `PUT/DELETE devices/{dev}/grant` | dispositivo con concesión (§3.3) | Administración delegada desde el dispositivo; cada ruta pide su permiso (§24, §25) |
| `GET /api/v1/networks/{net}/device-notes`; `GET/PUT/DELETE …/devices/{dev}/note` | admin | Notas de administración de un dispositivo (§30) |
| `POST /api/v1/device/routes`; `GET /api/v1/networks/{net}/routes`; `POST …/routes/{id}/approve` y `…/reject`; `GET/PUT …/dns` | dispositivo / member / admin | Rutas de subred y DNS (§11) |
| `POST /api/v1/device/status`; `GET /api/v1/networks/{net}/events` (WebSocket); `GET …/metrics` | dispositivo / member | Informe de estado, eventos en vivo y métricas (§10.2–§10.4) |
| `GET /api/v1/relay-ca` | público | CA del relay en PEM (§17) |
| `GET /internal/v1/root-anchors` | secreto interno, listener aparte | Lectura de raíces para el coordinator (§18) |
| `GET /api/openapi.json` | público | El mismo contrato que `docs/api/openapi.json`, servido por el binario |

Las mutaciones generan `audit_events`: `org.create`, `org.rename`, `member.set`, `network.create`, `network.rename`, `network.issuer_cert`, `token.create`, `device.enroll`, `device.approve`, `device.revoke`, `device.leave`, `device.update`, `policy.create` y `policy.delete`. Cada emisión firmada se registra en `configuration_versions`; `config.issue` conserva además versión y hash de la primera emisión por dispositivo en cada ventana de una hora. Repetir una revocación ya aplicada no genera otro evento. El `detail` recoge el contenido del cambio, sin tokens ni claves: `policy.create` y `policy.delete`, `src`, `dst`, `proto`, `port_min` y `port_max` de la política (la forma de `GET …/policies`); `device.update`, `{"old":{"name","endpoints"},"new":{"name","endpoints"}}`; `device.approve`, `{"addresses":[IPv4, IPv6]}`; `network.delete` y `org.delete`, `{"name"}` de lo eliminado.

## 5. Enrolamiento

1. Un administrador crea un token (`auto_approve` por defecto `false`) y entrega `join` al operador del dispositivo por un canal fuera de banda; **el `root_anchor` va en `join`** para que el agente lo fije como ancla de confianza (el servicio de enrolamiento no es la fuente de confianza de esa clave).
2. El dispositivo ejecuta `atenea-one device-init` (genera claves y `bundle.bin`) y `atenea-one enroll`, que hace `POST /api/v1/enroll`.
3. El servidor, **en una sola transacción**:
   - Consume el token con `UPDATE enrollment_tokens SET consumed_at = now() WHERE token_hash = $1 AND consumed_at IS NULL AND expires_at > now() RETURNING …` (dos peticiones simultáneas con el mismo token: una gana, la otra recibe `401 invalid_token`; token caducado, usado o inexistente: la misma respuesta).
   - Parsea el `DeviceBundle` y comprueba `verify()` (prueba de posesión de la clave de identidad). `device_id` lo trae el bundle; si ya existe, `409`.
   - Inserta el dispositivo en `pending` (o `approved` y asigna IPs, si el token tenía `auto_approve`). Una clave Noise o de identidad repetida en la red: `409` y el token **no** se consume (la transacción revierte).
   - Registra `device.enroll`.
4. Respuesta `201 {device_id, network_id, status}`.
5. Mientras esté `pending`, `GET /device/config` devuelve `403 device_not_approved`. Un administrador compara la **huella del bundle** (`atenea-one device-init` la imprime; el inventario la muestra) por otro canal antes de aprobar.

Límite de tasa de `/api/v1/enroll` por IP de origen (token bucket en memoria, configurable; por defecto 10 por minuto) para frenar la adivinación de tokens (256 bits: no es el control principal).
Los límites por IP usan la IP cliente: `X-Real-IP` solo si el peer TCP está en `trusted_proxies`; si no, el peer. IPv6 se agrupa por /64 (todas las direcciones de una /64 comparten cubo); IPv4 y las IPv4 mapeadas no cambian. `GET /auth/login` tiene límite análogo (`login_per_minute`, `429 rate_limited`) y tope de 10 000 flujos OIDC vigentes; `oidc_flows` y `sessions` caducados se purgan cada minuto. Las peticiones firmadas (`config`, `peers`, `status`, `routes`, `leave`) se limitan por dispositivo (`device_per_minute`, `429`) tras verificar la firma y antes de abrir transacción; la caché de nonces está acotada (65 536 en total y 16 384 por red; llena → `429`, sin expulsar nonces vigentes) para que una red no deje a las demás sin renovar. Salvo en `leave`, un dispositivo no aprobado recibe `403` sin bloquear la fila de la red **ni ocupar la caché de nonces** (su petición repetida vuelve a dar `403`, no `401`). Límite conocido: varias redes a la vez sí pueden llenar la caché; no hay cuota de redes ni de dispositivos por cuenta. `config.issue` se audita como máximo una vez por dispositivo y hora.

`POST …/networks` exige CIDR privados (RFC 1918, 100.64/10, ULA), IPv4 ≥ /8 e IPv6 ≥ /32 (`400 invalid_cidr`), reforzado por CHECK `NOT VALID` (migración 0004). Una red heredada fuera de rango no se firma (`409 invalid_network_prefix`). `PATCH …/devices/{dev}` valida `endpoints` con `sanitize_candidates` (sin loopback, multicast, no especificadas, enlace local ni puerto 0; `400 invalid_endpoints`); al cargar los pares para emitir también se sanean los datos heredados, con máximo cuatro endpoints. `POST …/enrollment-tokens` responde con `Cache-Control: no-store` y `X-Content-Type-Options: nosniff`. `revoke` es idempotente: repetirlo no reescribe `revoked_at` ni duplica auditoría.

**Dirección liberada.** Al revocar un dispositivo (o con su `leave`) sus direcciones quedan libres y la siguiente aprobación puede recibirlas. Para que el nuevo dispositivo no herede accesos, en la misma transacción se borran las políticas cuyo selector `prefix` es exactamente una de esas direcciones (`/32` o `/128`) y se retiran de `dns_servers`; cada cambio se audita (`policy.delete` y `dns.set` con `reason: "address_released"` y el `device_id` revocado). Los selectores por dispositivo ya dejan de emitirse al revocar; los prefijos más amplios no se tocan.

**Tope de flujos OIDC.** Con 10 000 flujos vigentes, `GET /auth/login` ya no responde `429`: el flujo nuevo expulsa a los más antiguos. Una inundación anónima no impide iniciar sesión; solo acorta el tiempo disponible para completar un inicio (el que tarden en llegar otros 10 000). El límite por IP (`login_per_minute`) sigue igual.

## 6. Emisión de configuración

`GET /api/v1/device/config`, solo para dispositivos `approved`. El servidor construye y firma una `DeviceConfig` del contrato `signed-config-v1` para ese dispositivo en cada petición:

- `network_id`, `device_id`, claves y `tunnel_addrs` (las dos asignaciones), `network_prefixes` (los dos CIDR), `mtu` 1400.
- `issuer_serial` y la firma: de la clave del emisor del control plane y del certificado guardado en la red. Si la red no tiene certificado o este caduca antes del final de la validez pedida: `503 issuer_unavailable`; el `not_after` nunca supera el del certificado.
- `not_before = now`; `not_after = now + config_validity_secs` (por defecto **300**, ADR-002 piloto). `config_version`: milisegundos Unix, estrictamente mayor que la última emitida para ese dispositivo (`max(now_ms, última + 1)` dentro de la misma transacción que registra `configuration_versions`).
- **Pares:** dispositivos `approved` de la red que cumplen alguna política contra este dispositivo: para cada política en la que este dispositivo coincide como origen o destino, los dispositivos que coinciden con el otro selector (`any` = todos; prefijo = los que tienen una dirección dentro; dispositivo = ese). Sin política no hay pares. Máximo 256. Cada par lleva `endpoints` desde la columna del dispositivo.
- **Reglas:** por cada política relevante, la regla del contrato con selectores traducidos (`device` → `Device(id)`, `prefix` → `Prefix`, `any` → `Any`), más su **regla inversa** (misma `proto`, origen y destino intercambiados, sin puertos), porque las ACL del agente no tienen estado (contrato §8). Se eliminan duplicados; máximo 256 reglas, o 1536 para un agente que declara `config_v3` (§29). Si se supera: `409 policy_overflow`, o `409 config_v3_required` con `error.device_id` cuando el afectado es un agente sin esa capacidad, al intentar el cambio que lo provoca; se comprueba contando los pares y reglas de todos los dispositivos de la red.
- Respuesta `200 application/octet-stream` con el fichero `SignedConfig` completo y cabeceras `X-Config-Version` y `Cache-Control: no-store`. Actualiza `last_config_at`.

**Bidireccionalidad efectiva (ACL sin estado).** Una política A→B `tcp/22` permite también a B iniciar tráfico TCP a A en **cualquier puerto**. La regla inversa no distingue respuestas de conexiones nuevas ni conserva el límite de puertos de la regla original; sí conserva el protocolo y los selectores intercambiados. No use una política de este tipo para expresar acceso estrictamente unidireccional o retorno limitado a conexiones iniciadas por A. Revise ambos sentidos antes de crearla, también cuando los selectores incluyen subredes. **Medido (2026-10-29, `tests/network-lab/e2e-cp.sh`):** con puertos en la regla original, una conexión TCP iniciada por B no llega a completarse (A no puede responder fuera de esos puertos), pero su SYN sí llega a A; en UDP e ICMP el tráfico inverso pasa a cualquier puerto. Ver ADR-016.

**Revocación (ADR-002).** Revocar un dispositivo (o quitar una política) tiene efecto inmediato en el servidor: ya no recibe configuración y deja de figurar entre los pares de los demás en su siguiente emisión. Los peers dejan de aceptarlo cuando recargan (≤ 60 s de sondeo más la recarga); el propio agente revocado se corta solo al caducar su última configuración (≤ 300 + 30 s) aunque pierda el canal de control.

## 7. Configuración y operación

- Variables `ATENEA_CP_*` (Figment; también fichero TOML opcional): `DATABASE_URL`, `LISTEN`, `PUBLIC_URL`, `OIDC_*`, `ISSUER_KEY_FILE` (semilla hex 0600, mismo formato que `atenea-one issuer-init`), `CONFIG_VALIDITY_SECS` (300), `DEV_INSECURE_COOKIES` (desactiva `Secure` solo en desarrollo; por defecto falso y se registra un aviso al activarlo).
- **`PUBLIC_URL` debe ser el origen exacto con el que los navegadores abren el panel** (esquema, host y puerto; el valor por defecto es `http://127.0.0.1:8080`). Se usa para las URL de los códigos de unión y para validar `Origin` en el WebSocket de eventos (§10.3) y en las escrituras con cookie (§3.1): con otro origen, por ejemplo detrás de un proxy con otro host o puerto, el WebSocket y **todas las escrituras del panel** responden `403 invalid_origin` (el panel muestra «Desconectado» de forma permanente y los formularios fallan). El servidor registra un aviso con el origen esperado y el recibido.
- Registro con `tracing`; no se registran tokens, cookies, claves ni cuerpos de configuración.
- `/healthz` y migraciones automáticas al arrancar con `--migrate` (no por defecto).
- El rol de base de datos de la aplicación no es propietario del esquema ni puede modificar `audit_events`.

## 8. Pruebas exigidas

Contra un PostgreSQL real (contenedor), sin simular la base:

- Dos organizaciones con redes y aislamiento: un usuario de A no ve ni modifica nada de B (`404`); un `member` no puede crear tokens, aprobar ni tocar políticas (`403`); no se puede dejar una organización sin `owner`.
- Token: caducado, ya usado, inexistente y **consumido en paralelo por N peticiones concurrentes** (exactamente una gana).
- IPAM: N aprobaciones concurrentes no duplican direcciones (restricción única comprobada y resultado sin repetidos); liberar al revocar; red llena.
- Enrolamiento con bundle de prueba de posesión inválida, clave repetida (token no consumido) y `device_id` repetido.
- Emisión: la configuración devuelta **la acepta `verify_config`** de `atenea-one-identity` con el estado y las claves del dispositivo; `config_version` estrictamente creciente; no incluye a dispositivos revocados ni pendientes; respeta las políticas y sus reglas inversas; red sin certificado de emisor: `503`; dispositivo revocado/pendiente: `403`; firma de petición inválida, `ts` fuera de ventana y `nonce` repetido: `401`.
- CSRF y sesión: sin cabecera CSRF `403`; sesión caducada `401`.
- OIDC: validación de `iss`, `aud`, `nonce` y `state`, y reutilización del flujo, contra el proveedor de desarrollo.
- Auditoría: cada escritura deja su evento; la tabla no admite `UPDATE`/`DELETE` desde la aplicación.
- Contrato OpenAPI generado (`docs/api/openapi.json`) y comprobado en CI contra el código.
- E2E (laboratorio): un agente se enrola, se aprueba, obtiene su configuración del control plane y se comunica con otro; al revocarlo, sus peers lo dejan de aceptar y él se corta al caducar el lease, aun si se corta la conexión con el control plane.

## 9. Fuera de alcance de la fase 3B

Panel web (fase 6), coordinator/STUN/relays y descubrimiento de endpoints (fases 4 y 5), alta disponibilidad del control plane (fase 9), rotación automatizada del certificado de emisor, invitaciones por correo y SSO por organización.

## Resoluciones de implementación

- La eliminación de organizaciones figura en RBAC pero faltaba en la tabla REST: se expone `DELETE /api/v1/orgs/{org}`, solo owner, con cascada y auditoría `org.delete`.
- El callback vincula además `state` al navegador mediante cookie temporal HttpOnly `atenea_oidc`, SameSite=Lax, Path=/auth/callback y duración 600 s; evita login CSRF.
- El token CSRF de una sesión no se guarda: se deriva de su cookie (`SHA-256("atenea-csrf-v1:" ‖ token)`, hex) y `GET /api/v1/session` lo calcula al responder. La base de datos solo tiene el hash del token de sesión, así que una fuga de lectura de la BD no revela ningún CSRF ni cookie. Antes de la migración 0023 se guardaba en claro (`sessions.csrf_token`); las sesiones vivas siguen funcionando y el valor cambia, que el panel relee en cada carga.
- `--migrate` usa la conexión administrativa, concede permisos al rol configurado y termina. El servicio normal usa otra conexión restringida y rechaza permisos UPDATE/DELETE/TRUNCATE sobre auditoría.
- Cada nueva versión firmada se registra en `configuration_versions`; el evento de auditoría `config.issue` se escribe en esa misma transacción como máximo una vez por dispositivo y hora (versión y hash de la primera de la ventana).
- Las pruebas del router no sustituyen el E2E con TUN Linux; este se ejecuta con `tests/network-lab/run-e2e.sh` (ver [resultados](../operations/e2e-fase3b.md)). No forma parte del CI porque necesita contenedores privilegiados.

## 10. Extensiones para el panel (fase 6)

Contrato compartido por backend (`apps/control-plane`, agente) y panel (`apps/web`). Todo cambio de forma se refleja en `docs/api/openapi.json` (generado) y el cliente TypeScript se regenera desde él; el panel no define modelos de API a mano.

### 10.1 Inventario ampliado

`GET /api/v1/networks/{net}/devices` añade a cada elemento: `ipv4` y `ipv6` (texto o `null` si no está aprobado), `enrolled_at`, `approved_at`, `revoked_at`, `last_config_at` (RFC 3339 o `null`) y `report` (`null` si el agente nunca informó):

```json
{"report": {"reported_at": "…", "age_secs": 12, "nat_mapping": "independent|dependent|unknown|null",
  "paths": [{"peer": "<uuid>", "path": "direct|relay-udp|relay-tls|probing|none", "last_rx_secs": 3, "rtt_ms": 20, "relay": "lab"}]}}
```

`age_secs` lo calcula el servidor con su reloj (el panel no compara relojes). `rtt_ms` y `relay` pueden ser `null`. Un informe es **declarado por el agente** (autenticado como ese dispositivo, no verificado por terceros): el panel lo presenta como tal, con su antigüedad. Conexión mostrada: `online` (< 90 s), `stale` (< 10 min), `offline` (más), `unknown` (sin informe).

### 10.2 Informe de estado del dispositivo

`POST /api/v1/device/status` (autenticación de dispositivo §3.3; solo `approved`). Cuerpo ≤ 256 KiB: `{"nat_mapping"?: …, "paths": [{"peer","path","last_rx_secs"?,"rtt_ms"?,"relay"?}]}`, como máximo 499 caminos, `peer` UUID de un dispositivo de la misma red, `path` en el conjunto de §10.1; se rechaza con `400` cualquier otra cosa. Reemplaza el último informe del dispositivo (tabla `device_reports`, uno por dispositivo) y responde `204`. Máximo un informe cada 5 s por dispositivo (`429`). No genera evento de auditoría (alta frecuencia, sin cambio de autorización). Notifica `changed/devices` por WebSocket.
Consulta opcional `?config_v3=true` (§29): declara que el agente sabe leer la configuración firmada v3. Va en la consulta, dentro de la firma AtDevice.

El agente informa cada 15 s mientras tenga `[sync]` configurado y configuración vigente; no incluye IPs externas ni claves.

### 10.3 Eventos en vivo (WebSocket)

`GET /api/v1/networks/{net}/events` con `Upgrade: websocket`, autenticado por la cookie de sesión (member o superior; red ajena `404`). Se exige que `Origin` coincida con el origen de `PUBLIC_URL` (`403 invalid_origin` si no, con un aviso en el registro del servidor: «el Origin no coincide con PUBLIC_URL», con `expected`, `received` y `rechazada`), por ser una petición con cookies sin CSRF. Mensajes JSON del servidor, uno por trama de texto:

- `{"type":"hello","seq":N}` al conectar.
- `{"type":"changed","scope":"devices|policies|audit|network|metrics|routes|dns","seq":N}` cuando cambia ese recurso. `seq` es un contador por red: crece con los cambios de esa red dentro del proceso, vuelve a 0 al reiniciarlo y no refleja la actividad de otras redes. El panel **no reconstruye estado a partir de eventos**: ante cualquier evento, o al reconectar, vuelve a pedir el recurso por REST (resincronización). Ping del servidor cada 25 s; el cliente reconecta con retardo exponencial y jitter. El servidor vuelve a comprobar que la sesión y la pertenencia siguen vigentes como mucho cada 5 s al enviar eventos (y siempre en cada ping): quien pierde el acceso recibe, como mucho, los eventos de esos 5 s —que no llevan datos— y la conexión se cierra. Máximo 8 conexiones por usuario y 64 por proceso (`429`). Un solo proceso: la difusión es en memoria (con varias instancias hará falta LISTEN/NOTIFY o equivalente, fase 9).

### 10.4 Métricas

`GET /api/v1/networks/{net}/metrics?since=<RFC 3339>&limit=` (member): serie real muestreada por el servidor cada 60 s a partir de los últimos informes: `[{"at","total","direct","relay","probing","unknown","offline"}]` (dispositivos aprobados clasificados por su camino predominante y conexión). Tabla `network_samples`, retención 7 días, `limit` ≤ 1000 (por defecto 360). Sin datos no se inventan puntos: lista vacía.

### 10.5 Contenido estático

Con `ATENEA_ONE_CP_WEB_DIR` (directorio con el `build/client` del panel) el control plane sirve el panel desde el mismo origen (cookies `SameSite=Lax` y CSRF sin CORS). Rutas que no empiezan por `/api`, `/auth` ni `/healthz` y no son un fichero existente devuelven `index.html` (SPA). Cabeceras en todas las respuestas de contenido: `Content-Security-Policy: default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin`, `Cache-Control: no-cache` para `index.html` y `immutable` para ficheros con hash.

### 10.6 Fuera de alcance de la fase 6

Editor Monaco, creación de claves o certificados desde el panel (la raíz y el emisor siguen offline, ADR-005), invitaciones por correo, varias instancias del control plane.

### Resoluciones

- `connection` es un campo explícito del inventario, calculado en el servidor; `age_secs` es el número entero de segundos transcurridos, truncado y nunca negativo. Las fechas opcionales y las asignaciones ausentes son `null`.
- Los informes rechazan campos desconocidos, tipos inválidos, números negativos y cuerpos mayores de 256 KiB con `400 invalid_report`; la limitación de 5 s usa el reloj PostgreSQL y bloqueo del dispositivo para que dos peticiones simultáneas no la eludan. `relay` admite hasta 255 bytes sin caracteres de control.
- El camino predominante de una muestra es la categoría más frecuente entre los caminos del informe (`relay-udp` y `relay-tls` se agrupan en `relay`; `none` en `unknown`). Los empates se resuelven por orden alfabético de categoría. Sin informe es `unknown`; desde 600 s es `offline`; los informes `stale` conservan su categoría hasta ese umbral. Solo cuentan dispositivos aprobados. Se muestrea también al arrancar y se eliminan muestras anteriores a siete días en la misma transacción. `limit` exige 1..1000, y se devuelven las últimas muestras solicitadas en orden temporal ascendente.
- No hay catálogo ni endpoint nuevo de relays: el panel obtiene los relays observados de `report.paths[].relay`. El agente incluye el nombre declarado por su cliente relay cuando conoce la asignación y coincide con el transporte activo; si no lo conoce, devuelve `null`. No envía direcciones de transporte ni claves.
- Los eventos se publican tras confirmar las escrituras. La secuencia es global por proceso; cada conexión solo recibe eventos de su red. Se revalida sesión y pertenencia antes de enviar eventos y cada ping. Un consumidor que pierde mensajes por saturación se desconecta para forzar resincronización REST. Los límites de conexiones se liberan también al fallar el upgrade o desconectarse.
- El servicio estático conserva el `404` JSON para los prefijos reservados, no sigue enlaces simbólicos fuera del directorio configurado y reconoce los assets Vite con sufijo `-hash` (al menos ocho caracteres alfanuméricos o `_`) para su caché inmutable. El resto, incluido `index.html`, usa `no-cache`. Sin `WEB_DIR`, no se sirve contenido.

## 11. Rutas de subred y DNS (fase 7)

Las decisiones de seguridad son las de [ADR-007](../architecture/ADR-007-subredes-dns-privilegios.md); el cuerpo firmado se rige por [signed-config-v2](../protocol/signed-config-v2.md). Sin rutas ni DNS se conserva la codificación v1 byte a byte.

| Método y ruta | Acceso | Contrato |
| --- | --- | --- |
| `POST /api/v1/device/routes` | dispositivo aprobado, firma §3.3 | `{"routes":["192.168.50.0/24"]}`; reemplaza la declaración completa, máximo 8 prefijos; `204` |
| `GET /api/v1/networks/{net}/routes` | member | Lista `{id,device_id,prefix,status,snat,declared_at,decided_at}` |
| `POST /api/v1/networks/{net}/routes/{id}/approve` | admin | `{"snat":true}`; booleano obligatorio sin valor por defecto; `204` |
| `POST /api/v1/networks/{net}/routes/{id}/reject` | admin | Rechaza una pendiente o revoca una aprobada; `204` |
| `GET /api/v1/networks/{net}/dns` | member | `{"servers":["10.77.0.1"],"domains":["lab.internal"]}` |
| `PUT /api/v1/networks/{net}/dns` | admin | Reemplaza ambos vectores con el mismo formato; `204` |

### 11.1 Declaración y aprobación

Solo se aceptan CIDR canónicos completamente contenidos en RFC 1918, `100.64.0.0/10` o ULA `fc00::/7`, con longitud mínima /8 en IPv4 y /32 en IPv6. No se admiten prefijos públicos, rutas por defecto, bits de host, duplicados ni solapes dentro de una declaración (`400 invalid_route` o `route_overlap`). Las rutas nuevas entran en `pending`; las que permanecen conservan su decisión y las retiradas se borran. Una ruta rechazada no se vuelve pendiente por repetir la declaración: hay que retirarla y declararla de nuevo, o aprobarla explícitamente.

Máximo una declaración aceptada cada 5 s por dispositivo (`429 rate_limited`), medido por PostgreSQL bajo bloqueo; las declaraciones inválidas no consumen el intervalo. Al aprobar se bloquea la fila de red, igual que en IPAM, y se comprueba el solape con ambos CIDR del túnel y con todas las otras rutas aprobadas de la red: `409 route_overlap`. La comprobación y la decisión se confirman en la misma transacción; dos aprobaciones simultáneas no pueden eludirla. Los solapes entre declaraciones de dispositivos distintos son posibles mientras no estén aprobadas.

La tabla `device_routes` conserva `network_id`, `device_id`, `prefix cidr`, estado (`pending|approved|rejected`), `snat bool|null`, `declared_at`, `decided_at` y `decided_by`; `(device_id,prefix)` es único. `snat` solo tiene valor en una aprobada. Revocar un dispositivo rechaza también sus rutas y libera su autorización para futuras aprobaciones. RBAC y ocultación de organizaciones ajenas son los de §3 (`403` member en escrituras; `404` para redes o rutas ajenas).

### 11.2 DNS y emisión

`servers` admite hasta 3 direcciones únicas dentro de los CIDR del túnel o de rutas aprobadas de dispositivos aprobados. `domains` admite hasta 8 nombres únicos en ASCII minúsculo, etiquetas LDH de 1–63 caracteres sin guiones en los extremos, longitud total ≤253, sin punto final, etiquetas vacías ni dominio raíz. Datos inválidos: `400 invalid_dns`. Vectores vacíos eliminan la configuración DNS; no hay dominios ni servidores implícitos.

Las políticas pueden seleccionar un prefijo contenido en una ruta aprobada: seleccionan al dispositivo que la sirve. La emisión solo añade `peers[].routes` de pares ya seleccionados por políticas y `advertised` del propio dispositivo con el bit SNAT aprobado. Si se rechaza o retira una ruta, una política cuyo prefijo queda huérfano se conserva en la base, pero no selecciona pares ni emite reglas: **la emisión no falla**. También se omiten las reglas que dependan de dispositivos revocados.

Cada configuración incluye los dominios de la red y únicamente los servidores alcanzables dentro de sus propios `network_prefixes`, `peers[].routes` o `advertised`. Esto omite servidores que dejan de estar autorizados tras una revocación y los de routers que la política no selecciona; nunca se añaden pares solo para resolver DNS. Si todos los campos nuevos quedan vacíos el cuerpo vuelve a v1; en otro caso es v2.

### 11.3 Estado, auditoría y eventos

`POST /api/v1/device/status` añade campos opcionales `forwarding_ok: bool|null`, `dns: "applied"|"unsupported"|"none"|null` y `routes: [{"prefix":"192.168.50.0/24","state":"installed|conflict|pending|unsupported","reason":"motivo opcional"}]|null`. `unsupported` lo declara un agente de una plataforma que no puede servir subredes (macOS, Windows) para una ruta anunciada; hasta la `0.1.29` el servidor lo rechazaba y con él el informe entero. El inventario los devuelve dentro de `report`, sin reinterpretar el estado declarado por el agente. Se mantienen límites y semántica de reemplazo de §10.2; los campos ausentes quedan en `null`. Hasta 256 rutas de estado, CIDR privados canónicos válidos y motivos de hasta 255 bytes sin controles; campos o estados desconocidos dan `400 invalid_report`.

Se registran `route.declare`, `route.approve`, `route.reject` y `dns.set` en la transacción correspondiente. Tras confirmar, el WebSocket emite `changed` con scope `routes` o `dns`, además de `audit`; el consumidor vuelve a consultar REST. Los informes siguen emitiendo `changed/devices` sin generar auditoría de alta frecuencia.

## 12. Nombres de dispositivo (ADR-012)

La migración `0006` añade `devices.name_source` (`admin` o `device`, por defecto `admin`) y `devices.hostname` (texto nullable). Los dispositivos existentes conservan su nombre y quedan en `admin`, sin inventar un hostname ni renombrarlos automáticamente.

Los nombres recibidos por enrolamiento, `PATCH` o informe se rechazan si contienen controles C0/C1 (U+0000–U+001F y U+007F–U+009F) o formato bidireccional U+202A–U+202E/U+2066–U+2069, incluso en los extremos (no se eliminan tabuladores ni saltos de línea para aceptarlos). Después se recortan los espacios de ambos extremos; el resultado debe contener entre 1 y 64 caracteres Unicode, no bytes. No se exige unicidad. El rechazo es `400 invalid_name` en enrolamiento y `PATCH`, o `400 invalid_report` en el informe.

- **Enrolamiento:** `name` sigue siendo obligatorio. `name_auto` es opcional, por defecto `false`: sin él se guarda `name_source=admin` y `hostname=null`, como los clientes anteriores. Con `name_auto:true`, el cliente declara que `name` procede del sistema y se inicializan `name_source=device` y `hostname=name`.
- **Inventario:** `GET /api/v1/networks/{net}/devices` añade `name_source` y `hostname` a cada elemento. `hostname` es el último nombre del sistema conocido, independiente del nombre administrativo.
- **Informe:** `POST /api/v1/device/status` acepta `hostname` opcional (texto o `null`). Un valor válido actualiza el último `hostname` y, solo si `name_source=device`, también `name`. Ausente o `null` conserva el último nombre conocido; nunca borra ni sobrescribe un nombre administrativo. Se mantienen autenticación, aprobación, límite de cuerpo y tasa del informe.
- **Renombrado administrativo:** `PATCH …/devices/{dev}` con `name` normaliza el nombre, fija `name_source=admin` y conserva `hostname`. `use_system_name:true` restaura el último `hostname` y fija `name_source=device`; si todavía no existe, devuelve `409 no_system_name`. Combinar `name` con `use_system_name:true` devuelve `400 invalid_request`. `use_system_name:false` no cambia el origen y puede acompañar a `name`. Se conserva la actualización de endpoints.
- **Pares:** `GET /api/v1/device/peers` exige la misma petición AtDevice firmada que `config`, un dispositivo aprobado y el mismo límite `device_per_minute`. Devuelve `200 application/json` con `[{"device_id":"00000000-0000-0000-0000-000000000002","name":"equipo-ejemplo"}]` y `Cache-Control: no-store`. El ejemplo es sintético. Solo incluye los pares que aparecerían en la configuración del solicitante, con idénticas políticas y sin pendientes, revocados ni el propio dispositivo; sin políticas devuelve `[]`. Errores: `401` por autenticación inválida, `403 device_not_approved`, `409` por políticas o prefijos de red inválidos y `429 rate_limited`. No altera el formato binario firmado de `DeviceConfig`.

Los nombres son **metadatos de visualización no firmados**: ni identidad, ni autorización, ni DNS, ni enrutamiento. El cliente debe tratarlos como texto no confiable, volver a validar sus límites y mostrarlos como texto, nunca HTML; la clave y la IP siguen disponibles para distinguir equipos con nombres iguales o engañosos.

Desplegar primero el control plane y aplicar sus migraciones; después, clientes compatibles. Los clientes anteriores omiten los campos nuevos. Un cliente nuevo frente a un servidor anterior recibe `404` en `peers` y continúa sin nombres. Este cambio de servidor no instala ni modifica agentes, CLI o escritorio, ni autoriza un despliegue.

El contrato se exporta desde la raíz con `cargo run -p atenea-one-control-plane -- --openapi > docs/api/openapi.json`; a continuación se regenera el cliente con `pnpm --filter @atenea-one/api-client generate`. No editar los tipos generados a mano.

## 13. Unión por código de red (ADR-013, fase 1)

La migración `0007` añade `networks.join_policy` (`cerrada` por defecto, `con_solicitud`) y `devices.join_origin` (`token` por defecto, `request`); lo existente queda `cerrada` y `token`. `GET /api/v1/networks/{net}` y el listado de redes devuelven `join_policy`; el inventario devuelve `join_origin`.

- **Política:** `PUT /api/v1/networks/{net}/join-policy` `{"policy":"cerrada"|"con_solicitud"}`, solo admin u owner, con sesión y CSRF; audita `network.join_policy`. Otro valor: `400 invalid_request`.
- **Código:** `GET /api/v1/networks/{net}/join-code` (admin; `Cache-Control: no-store`) devuelve `{"code","root_anchor_fingerprint","join_policy","name","url"}`. El `code` (formato en [join-code-v1](../protocol/join-code-v1.md)) no lleva token; `name` es el nombre de la red y no se recorta: si no cumple el formato, `409 invalid_network_name_for_code`; si `PUBLIC_URL` no lo cumple (https, ≤ 100 bytes, sin barra final), `409 invalid_public_url_for_code`. `root_anchor_fingerprint` se muestra junto al código para comparación humana. Ejemplo sintético de URL: `https://control.example.test`.
- **Solicitud sin token:** `POST /api/v1/networks/{net}/join-requests` `{"bundle":hex 146 bytes,"name":…,"name_auto"?:bool}`, sin autenticación. Red inexistente y red `cerrada` devuelven la misma `404 not_found`. Mismas validaciones de `name` y `bundle` que `enroll`, mismo límite por IP (`enroll_per_minute`, `429 rate_limited`) y misma obtención de la IP cliente. Crea un dispositivo `pending` con `join_origin=request` (`201 {"device_id","network_id","status":"pending"}`); un administrador lo aprueba comparando la huella como siempre. Una clave ya registrada devuelve `409 conflict`.
- **Tope y caducidad:** como máximo `max_pending_join_requests` (20) pendientes de origen `request` por red; la siguiente recibe `429 too_many_pending` y no se crea nada. Las pendientes `request` más antiguas que `join_request_ttl_secs` (7 días) se eliminan de forma perezosa, en la misma transacción y antes de contar; nunca se tocan dispositivos aprobados, revocados ni pendientes de origen `token`. La fila de la red se bloquea (`FOR UPDATE`) para que dos solicitudes simultáneas no superen el tope.
- **Auditoría:** `device.join_requested` con la huella del dispositivo y `name_auto`; nunca el bundle completo.

### Uso desde el panel

En **Incorporar → Unirse a esta red**, los administradores y propietarios pueden
copiar el código sin token, comparar la huella de raíz por otro canal y cambiar
la política. Abrir solicitudes exige confirmación explícita; cancelar no modifica
la política. Un miembro solo ve la política actual, nunca el código ni controles.
Los errores de formato explican si se debe corregir el nombre o `PUBLIC_URL`.

Crear un token muestra también el código **con token**, una sola vez y solo en
memoria (no se guarda en caché de consultas ni en almacenamiento del navegador).
Ocultar, salir de la sección o recargar elimina el secreto. El documento `join`
y los comandos existentes se conservan; si `code` es null, se indica que se use
ese flujo anterior. El portapapeles requiere contexto seguro y su fallo permite
copiar manualmente el campo de solo lectura. En Dispositivos, las pendientes de
origen `request` se distinguen por el texto **Solicitud de unión**. No hay QR ni
nuevas operaciones de CLI, agente o escritorio.

## 14. Retirada del propio dispositivo (ADR-013 §11)

`POST /api/v1/device/leave` autentica una petición AtDevice con cuerpo vacío, firmada por la clave de identidad del dispositivo. No acepta un destino: usa exclusivamente el id autenticado y su red almacenada. Límite de cuerpo: 1024 bytes; cuerpo no vacío → `400 invalid_request`. Se aplica el límite compartido `device_per_minute`, la ventana de 60 segundos y la caché anti-replay existentes; desconocidos, firma/clave ajena o timestamp inválido → `401 invalid_signature`, sin distinguir existencia.

En una transacción compartida con la revocación administrativa pasa `pending` o `approved` a `revoked`, libera direcciones y rechaza rutas, con `decided_by = NULL` (no es una decisión de usuario). Auditoría: `actor_kind = device`, `actor_id` y `target` iguales al dispositivo, `action = device.leave`. Tras el commit notifica al panel. Responde `200 {"device_id":"00000000-0000-0000-0000-000000000002","status":"revoked"}` (ejemplo sintético). Repetir con firma y nonce nuevos también responde 200 sin alterar fecha ni duplicar auditoría. Una firma capturada no permite repetir la operación ni cambiar su destino. No afecta otras redes; la configuración ya emitida conserva su caducidad existente.

## 15. Rol de servidor e información del servidor (ADR-014)

La migración `0008_device_role.sql` añade a `devices` y `enrollment_tokens` un `role text NOT NULL DEFAULT 'device' CHECK (role IN ('device','server'))`. Los registros existentes conservan su identidad y pasan a `device`; el rol no cambia claves, autorización, políticas ni rutas. Es un metadato **de presentación, sin firmar**, como el nombre (ADR-012).

Solo un `owner` o `admin` crea tokens con `role: "server"` o cambia el rol mediante `PATCH …/devices/{dev}`. Al consumir un token, el dispositivo hereda el rol guardado en él, nunca uno indicado por el dispositivo. Una solicitud pública `POST …/join-requests` es siempre `device`. Un rol distinto de `device` o `server` en creación de token o PATCH devuelve `400 invalid_request`. Un cambio efectivo registra `device.role`, con `detail: {"previous":"device","new":"server"}`; repetir el mismo rol no duplica ese evento. El panel ofrece selección de tipo en el token y confirmación para cambiar un dispositivo existente; la aplicación de escritorio solo lo detecta y muestra, nunca lo elige.

El inventario de administración y cada elemento de `/device/peers` incluyen `role`; este último mantiene exactamente el filtrado por red, aprobación y política de la configuración firmada. Los clientes nuevos deben tolerar que un servidor anterior no lo incluya.

`GET /api/v1/server/info` reutiliza la autenticación de `/device/peers`: firma AtDevice ligada al método y ruta/query/cuerpo, ventana de 60 s, anti-replay, límite compartido `device_per_minute` y límite de cuerpo por defecto de Axum (2 MiB). Solo `approved`; pendiente o revocado recibe `403 device_not_approved`, firma incorrecta/ajena o repetición `401 invalid_signature`. La red sale únicamente de la identidad firmante, no de parámetros del cliente:

```json
{
  "control_plane": {"version": "0.1.6", "commit": "0123456789abcdef0123456789abcdef01234567"},
  "server_time_unix": 1793145600,
  "issuer_cert_not_after_unix": 1795737600
}
```

Ejemplo sintético. Versión y commit se obtienen de la misma compilación que `--version` (`CARGO_PKG_VERSION` y `ATENEA_ONE_BUILD_COMMIT`; `unknown` si una compilación de desarrollo no lo incorpora). `issuer_cert_not_after_unix` es `not_after` del certificado de **la red del firmante** y `null` si aún no existe. No emite configuraciones ni exige que exista certificado para responder. No entrega información de otras redes u organizaciones. `server_time_unix` se toma al construir la respuesta; el agente estima el desfase como hora del servidor menos hora local de recepción, sin compensar RTT.

**Límite real:** se omiten `coordinator` y `relay`: el control plane no tiene configuración ni cliente para consultar sus versiones. Los informes de caminos de dispositivos y `/healthz` (comprobación de PostgreSQL) no acreditan sus versiones; no se infieren de la versión del control plane.

## 16. Bloque B del panel: miembros, renombrado e información por sesión

Decisiones y alternativas: [ADR-015](../architecture/ADR-015-bloque-b-miembros-y-renombrado.md) (Propuesto). No requiere migraciones. Todos los campos enumerados son obligatorios en la respuesta, aunque admitan null. El esquema servido y el cliente se generan de `apps/control-plane/src/openapi.rs`.

### Miembros y privacidad

`GET /api/v1/orgs/{org}/members` devuelve `Member[]` (solo personas: sin los usuarios internos de los tokens de servicio), y PUT/POST devuelven `200 Member`:

```json
{"user_id":"00000000-0000-4000-8000-000000000001","role":"member","display_name":"Alicia","email":"alice@example.test"}
```

`user_id: string(uuid)`, `role: "owner"|"admin"|"member"`, `display_name: string|null` y `email: string|null`. El nombre se devuelve a todos los miembros; el correo solo a owner/admin. Para un member el campo email siempre es null, también para su propia fila. Un perfil OIDC puede carecer de ambos datos.

`POST /api/v1/orgs/{org}/members` exige owner, cookie y CSRF; cuerpo obligatorio `{"email": string, "role": "member"|"admin"|"owner"}`. Busca el correo completo sin distinguir mayúsculas, sin recortar espacios ni aceptar fragmentos. No envía invitaciones, no crea usuarios: la persona debe haber iniciado sesión antes. Si varias identidades OIDC comparten ese correo, no se elige una arbitrariamente: `409 conflict`; el PUT por UUID permite desambiguar.

POST y PUT comparten las validaciones, protección del último owner, actualización del rol y auditoría `member.set`. El detalle es `{"previous_role": string|null, "role": string}`: null si antes no era miembro. Es una ampliación aditiva; se conserva el nombre histórico de la acción. DELETE y sus detalles no cambian.

Errores: `400 invalid_role`, `401 invalid_session`, `403 csrf` o `forbidden` (admin/member), `404 not_found` tanto para usuario inexistente como para organización ajena, `409 last_owner` y `409 conflict` (correo ambiguo). JSON inválido: error uniforme del extractor `invalid_request`.

POST limita antes de consultar usuarios: cubo de tokens por sesión, ráfaga 10 y reposición 10/minuto, incluidos fallos; exceso `429 rate_limited`. Riesgo residual: un owner puede averiguar qué correos han iniciado sesión; otras sesiones y reinicios permiten nuevas consultas. No hay búsqueda pública ni listado global de usuarios.

### Renombrado

- `PATCH /api/v1/orgs/{org}`: solo owner, cuerpo `{"name": string}`, respuesta `200 {"id": string(uuid), "name": string}` (`OrganizationCreated`). Nombre no vacío ni solo espacios; máximo 255 bytes UTF-8, sin normalización ni recorte, como al crear. No existe unicidad entre nombres de organizaciones. Auditoría `org.rename`, detalle `{"previous_name": string, "name": string}`.
- `PATCH /api/v1/networks/{net}`: owner/admin, cuerpo `{name?, auto_connect?}` (§29), respuesta `200 Network`. Mismo validador base que crear; además nombre y URL pública deben caber en el código de unión: nombre de 1 a 48 bytes UTF-8, sin recortes, controles ni marcas bidireccionales, y URL HTTPS compatible de hasta 100 bytes y sin barra final. Unicidad exacta dentro de la organización (no entre organizaciones). Auditoría `network.rename`, mismo detalle anterior/nuevo.

Ambos requieren cookie + CSRF. Errores comunes: `400 invalid_name`, `401 invalid_session`, `403 csrf` o `forbidden`, `404 not_found` para recurso ajeno. Red duplicada: `409 conflict`; incompatibilidad con el código: `409 invalid_network_name_for_code` o `409 invalid_public_url_for_code`, los mismos códigos que `GET …/join-code`. Una escritura fallida revierte tanto nombre como auditoría.

El nombre viaja en el código: uno ya emitido conserva el nombre anterior **solo informativo**. Renombrar no invalida códigos, tokens, certificados ni dispositivos; los nuevos códigos contienen el nombre nuevo.

### Caducidad e información del control plane

`Network` (creación, GET, listados y PATCH) contiene `issuer_cert_not_after: string(date-time)|null`, calculado del `not_after` del certificado de emisor almacenado. Null si no existe; no se devuelve el certificado ni se oculta la fecha si ya caducó. Conserva los campos `id: string(uuid)`, `org_id: string(uuid)`, `name: string`, `ipv4_cidr: string`, `ipv6_cidr: string|null` (§28), `root_anchor: string(hex de 32 bytes)`, `has_issuer_cert: boolean` y `join_policy: "cerrada"|"con_solicitud"`.

`auto_connect: boolean` (§29) también forma parte de `Network` y de `SharedNetwork`.

`GET /api/v1/server` exige sesión y al menos una membresía (cualquier rol), sin CSRF por ser lectura. Respuesta `200 Server`, `Cache-Control: no-store`:

```json
{"control_plane":{"version":"0.1.5","commit":"unknown"},"server_time":"2026-10-28T12:00:00+00:00"}
```

`control_plane.version: string` es `CARGO_PKG_VERSION`; `control_plane.commit: string` es `ATENEA_ONE_BUILD_COMMIT` incrustado al compilar o `unknown`; `server_time: string(date-time)` es la hora UTC del control plane. `401 invalid_session` sin sesión válida; `403 forbidden` sin membresías; cubo por sesión independiente del alta por correo, ráfaga 60 y reposición 60/minuto (`429 rate_limited`).

**Límite real:** no devuelve versiones de coordinator ni relay: el control plane no tiene canal para conocerlas. No se inventan a partir de la versión propia. `/api/v1/server/info` conserva su contrato y autenticación firmada de dispositivo (§15).

## 17. Conectividad en el código de unión (ADR-018, fase 2)

Con **`stun_host`** configurado, el control plane anuncia en el código de unión el servidor STUN y, si se configuró **`relay_ca_file`**, el SHA-256 de la CA del relay (formato: [código de red v1](../protocol/join-code-v1.md)). Sin `stun_host` nada cambia: el código es el de la v0.1.8 y `GET /api/v1/relay-ca` responde `404 not_found`.

**Ajustes** (variables `ATENEA_ONE_CP_STUN_HOST` y `ATENEA_ONE_CP_RELAY_CA_FILE`, o el mismo nombre en el TOML de `ATENEA_ONE_CP_CONFIG`):

| Ajuste | Regla |
| --- | --- |
| `stun_host` | Nombre o IPv4 **sin puerto**, 1..=100 caracteres `A–Z a–z 0–9 . -` (la misma regla que `--stun-host` del CLI; el agente usa los puertos 3478 y 3479). Un valor inválido impide arrancar. |
| `relay_ca_file` | Ruta a un PEM con **un único** certificado. Exige `stun_host` (el hash solo viaja con el bloque). Un fichero ilegible, con 0 o varios certificados, base64 inválido o un DER no íntegro impide arrancar. Sin ella, el relay se considera de CA pública: el código no lleva hash y no se sirve ninguna CA. |

El servidor **no arranca** con una configuración a medias o ilegible: nunca anuncia algo que no puede cumplir.

- **`GET /api/v1/relay-ca`** (público, sin sesión): `200 application/x-pem-file` con el certificado en PEM canónico (se reemite a partir del DER, de modo que el PEM servido y el hash del código describen los mismos bytes) y `Cache-Control: public, max-age=300`. `404 not_found` si el servidor no tiene configurada la CA. La CA es pública y no es una credencial; el cliente solo la acepta si el SHA-256 de su DER coincide con `relay_ca_sha256` del código.
- **`GET …/join-code`** y **`POST …/enrollment-tokens`** admiten `?conectividad=0|1`. `0` emite el código **sin** bloque (para clientes anteriores a la v0.1.9, que rechazan un código con bloque con «el código usa indicadores reservados»); `1` o ausente, con el bloque si el servidor lo tiene. Otro valor: `400 invalid_request`.
- Ambas respuestas añaden `connectivity`: `{"stun_host": string, "relay_ca_sha256": string(hex de 32 bytes)|null}` o `null` si el código no lleva bloque. Ejemplo sintético: `{"stun_host":"relay.example.test","relay_ca_sha256":null}`.
- **Longitud:** con el bloque el texto puede superar los 512 caracteres. `GET …/join-code` devuelve entonces `409 code_too_long` (con `?conectividad=0` sigue siendo válido); `POST …/enrollment-tokens` crea el token igualmente y devuelve `code: null` y `connectivity: null`, como ya ocurría con un nombre o URL que no caben. El renombrado de red valida el nombre **sin** el bloque.

Un cliente nuevo frente a un servidor sin configurar recibe un código sin bloque y `connectivity: null`. Un servidor nuevo frente a clientes anteriores no cambia nada si no se configura; configurado, los clientes anteriores deben pedir `?conectividad=0`. Sin migraciones de base de datos.

## 18. Lectura interna de raíces para el coordinator (ADR-018, fase 5)

Con **`internal_listen`** e **`internal_secret_file`** (variables `ATENEA_ONE_CP_INTERNAL_LISTEN` y `ATENEA_ONE_CP_INTERNAL_SECRET_FILE`) el control plane abre un **segundo listener**, distinto del público, con una sola ruta: **`GET /internal/v1/root-anchors`** → `200 {"anchors":[{"network_id":"<hex de 16 bytes>","root_anchor":"<hex de 32 bytes>"}, …]}` (una entrada por red, ordenadas por red; `Cache-Control: no-store`). Cada raíz va con su red porque el coordinator solo la acepta para esa red. `Authorization: Bearer <secreto>` obligatorio; cualquier otra cosa (sin cabecera, otro secreto, otro esquema) → `401 unauthorized` sin datos. El secreto se compara por hash SHA-256. Hasta la `0.1.25` la respuesta era una lista de raíces sin red (`{"anchors":["<hex>", …]}`): control plane y coordinator se actualizan juntos, porque cada uno rechaza el formato del otro.

Las dos opciones van **juntas o ninguna**: una mitad, una dirección inválida, un fichero que no sea 0400/0600 o un secreto de menos de 16 caracteres imprimibles impiden arrancar. Sin ellas no existe ni el listener ni la ruta.

- **No está en el router público:** el listener público responde `404` a esa ruta aunque se envíe el secreto correcto (probado).
- **No se publica:** el overlay `deploy/compose/prod/anclas-remotas.yaml` abre el 8082 solo dentro de la red `backend` (sin `ports:`); Caddy solo conoce `control-plane:8080`. El ensayo de infraestructura comprueba que la ruta no responde por HAProxy/Caddy, que sin ese overlay el 8082 está cerrado y que el conjunto de puertos publicados no cambia.
- No expone nada que la base no tenga ya de forma pública (raíces públicas); su riesgo es dar al coordinator la lista de redes que usan rendezvous y relay (ADR-018 § 4). Sin migraciones.

## 19. Tokens de servicio de solo lectura (ADR-020)

La migración `0009_service_tokens.sql` añade `users.kind` (`oidc` por defecto, `service`) y la tabla `service_tokens`. Cada token es un usuario interno `kind='service'` (sin identidad OIDC) con membresía `member` en una única organización: no hay rol nuevo y el aislamiento entre organizaciones (`404`) es el de siempre.

- `POST /api/v1/orgs/{org}/service-tokens` `{"name": string, "ttl_secs": 3600..=7776000}` → `201 {"id", "token", "expires_at"}`. Solo owner con sesión y CSRF (`400 invalid_name`, `400 invalid_ttl`, `429 rate_limited`). `token` es `atsvc_` + 43 caracteres base64url (256 bits del RNG del sistema), se muestra **una sola vez** y solo se guarda su SHA-256.
- `GET /api/v1/orgs/{org}/service-tokens` → `[{"id","name","created_at","expires_at","last_used_at","revoked_at"}]`, sin secretos; solo owner.
- `DELETE /api/v1/orgs/{org}/service-tokens/{id}` → `204`; efecto inmediato (`404` si no existe, es ajeno o ya está revocado). Auditoría `service_token.create` y `service_token.revoke`.

Uso: `Authorization: Bearer atsvc_…` en cualquier `GET` de lectura de administración, con el alcance de `member` (redes, dispositivos, rutas, DNS, políticas, auditoría, métricas, `/api/v1/server`). Sesión y token a la vez: gana la cookie. Reglas:

- **Solo lectura:** cualquier método distinto de `GET`/`HEAD`/`OPTIONS` con un token `atsvc_` (incluidos `/api/v1/device/*` y `/api/v1/enroll`) → `403 service_token_read_only`, antes de tocar la base.
- **Fuera de alcance:** `GET /api/v1/session`, `GET …/events` y todas las rutas `service-tokens` rechazan el token (`403`); `join-code` y la gestión de miembros exigen admin/owner (`403`). El usuario interno no aparece en `GET …/members`, no se puede ascender con `PUT …/members/{user}` ni quitar con `DELETE …/members/{user}` (`403`): el token se revoca en `service-tokens`. Los correos de otros miembros siguen ocultos (ADR-015: es `member`).
- **Fallos indistinguibles:** token desconocido, caducado o revocado → `401 invalid_session`. La validez se consulta por petición; no hay caché.
- **Límite:** `service_per_minute` (`ATENEA_ONE_CP_SERVICE_PER_MINUTE`, por defecto 120) por token, `429 rate_limited`, aplicado tras autenticar. Auditoría `service_token.use` como mucho una vez por token y hora, sin cuerpo ni cabeceras.

## 20. Servicios publicados por dispositivo (ADR-024, fase 3)

La migración `0010_device_services.sql` añade `devices.services jsonb NOT NULL DEFAULT '[]'` y `devices.services_at timestamptz` (nulo hasta el primer informe con servicios). Es un metadato **de presentación, sin firmar**, como el nombre y el rol: no viaja en la configuración firmada ni autoriza, enruta o abre nada.

**Informe (`POST /api/v1/device/status`).** Campo opcional `services`: lista de `{"port": 1..=65535, "proto": "tcp", "scheme"?: "http"|"https", "label"?: string}`. Se aplican la autenticación, el límite de 256 KiB, el nonce y la tasa (5 s) ya descritos; no hay límites nuevos salvo estos:

- Como máximo **64** servicios; **puertos duplicados se rechazan** (no se deduplican); puerto `0` rechazado.
- `proto` solo `tcp`; `scheme` por defecto `http` (se guarda ya normalizado); `label` de 1 a 32 caracteres Unicode tras recortar espacios, con las mismas reglas de caracteres que los nombres de dispositivo (§12: sin controles C0/C1 ni marcas bidireccionales).
- Semántica y códigos: puerto 0, duplicados, más de 64 o etiqueta inválida → `400 invalid_request`; `proto` o `scheme` fuera de la lista, puerto fuera de `u16`, campo desconocido (también dentro de cada servicio) o tipo erróneo → `400 invalid_report`. Un rechazo no modifica lo guardado.
- **Ausente (o `null`)**: no se toca lo guardado ni `services_at` (agente anterior o publicación apagada). **Presente**, también `[]`: **sustituye** la lista anterior y fija `services_at = now()` (hora de la base de datos). Sin historial.
- El contenido de `services` no se registra en los logs.

**Pares (`GET /api/v1/device/peers`).** Cada par incluye siempre `services: [{"port","proto","scheme","label"?}]` (`label` se omite si no hay). Solo se rellena para los pares que ya devuelve ese endpoint (misma visibilidad por políticas que la configuración firmada, ADR-016; un par sin política hacia el solicitante no aparece y sus servicios tampoco; un dispositivo revocado ya no aparece) y solo si `services_at` tiene **120 s o menos** respecto de la hora de la base de datos; en otro caso es `[]`. Los clientes nuevos deben tolerar que un servidor anterior no incluya el campo.

**Inventario (`GET /api/v1/networks/{net}/devices`).** Cada dispositivo añade `services` (último informe guardado, **sin** filtro de antigüedad) y `services_at` (RFC 3339 o `null`). Lo ve quien ya puede leer el inventario (pertenencia a la organización; incluye al token de servicio de solo lectura de §19, que ya lee ese endpoint).

**Publicar no abre nada.** Que un servicio figure en la lista no lo hace más ni menos alcanzable y **no crea políticas** ni toca cortafuegos: el ACL no limita puertos (ver «Bidireccionalidad efectiva» en §6) y lo decide cada política y el cortafuegos del equipo. Despliegue: este servidor debe actualizarse **antes** de que ningún agente active la publicación, porque el informe rechaza campos desconocidos.

## 21. Retención y plazos

La migración `0011_configuration_versions_not_after.sql` añade el índice `configuration_versions_not_after(not_after)`. Es aditiva (solo un índice): no cambia columnas, consultas ni la API. Su creación bloquea las escrituras de esa tabla mientras dura (SQLx la ejecuta en una transacción), lo que en una tabla grande justifica una ventana de mantenimiento.

- **Retención de `configuration_versions`.** El muestreador (cada 60 s) borra las versiones cuyo lease caducó hace más de 7 días, por lotes de 20 000 filas, **salvo la última versión de cada dispositivo**: `GET /device/config` deriva de ella la siguiente `config_version` (`max(now_ms, última + 1)`, §6), de modo que la numeración no retrocede aunque un dispositivo lleve semanas sin pedir configuración. `audit_events` no tiene retención.
- **Recuento de leases expirados.** El mismo muestreador cuenta, con el índice, solo las filas con `not_after` posterior al tick anterior; ya no recorre la tabla entera.
- **Pool de base de datos.** 20 conexiones. Cada conexión del servicio nace con `lock_timeout` de 5 s y `statement_timeout` de 30 s, y la espera por una conexión libre es de 5 s; `--migrate` queda fuera de estos plazos. Los fallos por vencimiento llegan como cualquier otro error de base de datos y se responden `500 internal`.
- **Plazo de petición.** 30 s desde que se leen las cabeceras, cuerpo incluido; si vence, `408 request_timeout`. El WebSocket de eventos solo queda sujeto hasta responder el `101`. El proceso no cubre la lectura de las cabeceras ni las conexiones inactivas (`axum::serve` no expone esos plazos): en el despliegue de referencia esa lectura la limita Caddy (`read_header 10s` en el `Caddyfile`, añadido después de la `0.1.29`; antes no había plazo) y el control plane y el coordinator solo reciben peticiones completas a través de él. Quien exponga el puerto del control plane sin proxy no tiene ese plazo.

## 22. Versiones instaladas por dispositivo (ADR-025, fase 3)

La migración `0012_device_versions.sql` añade `devices.versions jsonb NOT NULL DEFAULT '[]'` y `devices.versions_at timestamptz` (nulo hasta el primer informe con versiones). Es aditiva. Como los servicios (§20), es un metadato **de presentación, sin firmar**: no viaja en la configuración firmada ni autoriza, enruta ni decide nada.

**Informe (`POST /api/v1/device/status`).** Campo opcional `versions`: lista de `{"component": "agent"|"cli"|"desktop", "version": string, "commit": string}`.

- Como máximo **3** entradas y **una por componente** (un componente repetido, desconocido o con otra mayúscula se rechaza). `version`: de 1 a 32 caracteres de `0-9`, `A-Z`, `a-z`, `.`, `+` y `-`. `commit`: de 7 a 40 hexadecimales **en minúsculas**, o `unknown`.
- Cualquier violación, un campo desconocido (también dentro de cada entrada), un campo que falte o un tipo erróneo → `400 invalid_report`, y **no se guarda nada del informe** (ni las versiones ni el resto, como el nombre del sistema que iba con ellas). Es la misma regla de todo el informe.
- **Ausente (o `null`)**: no se toca lo guardado ni `versions_at` (agente anterior a este campo). **Presente**, también `[]` («no hay nada instalado que informar»): **sustituye** la lista anterior y fija `versions_at = now()` (hora de la base de datos). Sin historial.

**Pares (`GET /api/v1/device/peers`).** Cada par incluye siempre `versions` (array) y `versions_at` (RFC 3339 o `null`). Solo para los pares que ya devuelve ese endpoint (misma visibilidad por políticas que la configuración firmada, ADR-016). **A diferencia de `services`, no caducan a los 120 s**: se devuelve la última lista informada con su fecha, de modo que un equipo apagado sigue diciendo qué tenía instalado. `versions_at: null` significa que el dispositivo **nunca informó** (agente anterior o sin informe); con fecha y un componente ausente de la lista, ese componente **no está instalado**.

**Inventario (`GET /api/v1/networks/{net}/devices`).** Cada dispositivo añade `versions` y `versions_at`, sin filtro de antigüedad. Lo ve quien ya puede leer el inventario (pertenencia a la organización, incluido el token de servicio de solo lectura de §19).

**Despliegue y compatibilidad.** El informe rechaza campos desconocidos: un servidor anterior a esta migración devolvería `400 invalid_report` **a todo el informe** de un agente que ya envíe `versions`. Por eso **este servidor se actualiza antes que cualquier agente** que informe versiones. Los agentes anteriores siguen siendo válidos (no envían el campo). La migración es una columna con valor por defecto: el binario anterior funciona con el esquema ampliado, pero `--migrate` del binario anterior falla con una migración desconocida sin cambiar la base (ensayado con `tests/stack/rollback-0012.sh`).

## 23. Concesiones de administración delegada (ADR-026, fase 2)

La migración `0013_device_grants.sql` crea `device_grants` (una fila por dispositivo: `scopes`, `scope_kind`, `scope_devices`, `granted_by`, `granted_at`) y añade la autoría delegada que usarán las fases siguientes: `enrollment_tokens.created_by_device`, `devices.enrolled_by_device` y `access_policies.created_by_device`; en `enrollment_tokens` y `access_policies`, `created_by` pasa a admitir nulo. Es aditiva y el binario anterior no lee esas columnas.

La gestión es de un administrador; el dispositivo ejerce su concesión con las rutas de §24.

- `GET /api/v1/networks/{net}/grants` (pertenencia; también el token de servicio): lista `[{"device_id","scopes","scope":{"kind","devices"},"granted_by","granted_at"}]`.
- `PUT /api/v1/networks/{net}/devices/{dev}/grant` (`owner` o `admin`, CSRF) con `{"scopes":[…],"scope":{"kind":"enrolled"|"devices"|"network","devices"?:[uuid]}}`: concede o **sustituye** la concesión del dispositivo y devuelve la concesión guardada.
  - `scopes`: lista cerrada (`read:devices`, `read:policies`, `write:join-codes`, `write:approve-devices`, `write:policies`, `write:revoke-devices`, `write:grants`), no vacía y sin repetir; se guarda y se devuelve en ese orden. Sustituir o retirar la concesión de un dispositivo retira las que él dio (§25).
  - `scope.devices` solo con `kind = "devices"`: de 1 a 64 dispositivos de la misma red, no revocados y sin repetir; con los otros dos tipos debe faltar o estar vacía.
  - Cualquier otra cosa → `400 invalid_grant`; un campo desconocido o un tipo erróneo se rechaza al leer el cuerpo. `404 not_found` si el dispositivo no es de la red; `409 device_not_approved` si está pendiente o revocado.
- `DELETE` de la misma ruta (`owner` o `admin`, CSRF): `204`; `404 not_found` si no tenía concesión.
- **Revocar el dispositivo** (por un administrador o con `/device/leave`) borra su concesión en la misma transacción.
- Auditoría: `device.grant` (con permisos y alcance) y `device.grant_revoke` (con `reason`: `admin` o `device_revoked`). Eventos SSE: `devices` y `audit`.
- **Autoría (fase 5).** `GET /api/v1/networks/{net}/devices` añade `enrolled_by_device` (uuid del delegado cuyo código usó el dispositivo, o `null` si lo dio de alta un administrador o entró por solicitud) y `GET /api/v1/networks/{net}/policies` añade `created_by_device` (uuid del delegado que la creó, o `null` si fue un administrador). Mismas reglas de lectura que antes, token de servicio incluido.

## 24. Administración delegada desde el dispositivo (ADR-026, fase 3)

Un dispositivo **aprobado** con concesión ejerce sus permisos con la firma `AtDevice` de siempre (misma ventana de 60 s y mismo nonce de un solo uso que `/device/routes`), sobre **su** red. No hay migración nueva.

| Ruta bajo `/api/v1/device/admin` | Permiso | Resultado |
| --- | --- | --- |
| `GET /grant` | cualquiera | `{"device_id","network_id","scopes","scope":{"kind","devices"},"granted_at"}` |
| `GET /devices` | `read:devices` | Toda la red: `id`, `name`, `role`, `status`, `fingerprint`, `ipv4`, `ipv6`, `enrolled_at`, `enrolled_by_device`, `in_scope` |
| `GET /policies` | `read:policies` | Toda la red; cada política lleva `created_by_device` (nulo si la creó un administrador) |
| `POST /policies` | `write:policies` | `201 {"id"}`; mismo cuerpo que la ruta del administrador |
| `DELETE /policies/{id}` | `write:policies` | `204` |
| `POST /join-codes` con `{"ttl_secs"}` | `write:join-codes` | `201`, misma respuesta que `enrollment-tokens`; `Cache-Control: no-store` |
| `POST /devices/{dev}/approve` con `{"fingerprint"}` | `write:approve-devices` | `{"device_id","status":"approved"}` |
| `POST /devices/{dev}/revoke` (cuerpo vacío) | `write:revoke-devices` | `{"device_id","status":"revoked"}` |

- **Sin concesión o sin el permiso:** `403 grant_missing` en todas. Un dispositivo pendiente o revocado recibe `403 device_not_approved` antes de mirar la concesión.
- **Alcance** (solo limita las escrituras): `network` cubre toda la red; `devices`, la lista; `enrolled`, el propio dispositivo y los que entraron con un código suyo (`devices.enrolled_by_device`). Fuera de él, `403 out_of_scope`; un destino que no es de la red, `404 not_found`.
- **Políticas:** origen y destino deben ser `kind: "device"` y estar ambos en el alcance; `any` o un prefijo responden `403 out_of_scope`. Después se aplican las validaciones de siempre (`invalid_selector`, `invalid_ports`, `policy_overflow`, compilación). Solo se borra una política creada por un delegado (él u otro) cuyos dos extremos estén en el alcance; las de un administrador, nunca.
- **Códigos de unión:** un solo uso, sin aprobación automática y con rol `device`; `ttl_secs` de 60 a 3600 (`400 invalid_ttl`); como mucho 8 códigos vivos por delegado (`409 join_code_limit`). El dispositivo que lo consume queda `pending` con `enrolled_by_device` del delegado.
- **Aprobar:** el destino debe estar en el alcance y la huella del cuerpo debe ser exactamente la de su `DeviceBundle`; si no, `409 fingerprint_mismatch` sin cambiar nada. `409 device_not_pending` si ya no está pendiente.
- **Revocar:** igual que la revocación por un administrador (libera direcciones, rechaza sus rutas, retira su concesión). Un delegado puede revocarse a sí mismo. Al revocar un dispositivo se borran sus códigos de unión sin usar: un código del delegado revocado responde `401 invalid_token`. Los equipos que ya los usaron se conservan.
- **Límites:** 60 peticiones por minuto y dispositivo en estas rutas (`429 rate_limited`), además de la cuota general de dispositivo; 256 políticas creadas por delegado (`409 policy_overflow`).
- **Concurrencia:** cada escritura bloquea la fila de la red y lee la concesión dentro de la misma transacción; revocar al delegado borra la concesión bajo ese bloqueo.
- **Auditoría:** `token.create`, `device.approve`, `device.revoke`, `policy.create` y `policy.delete` con `actor_kind = device` y el delegado como autor. Eventos SSE: `devices` o `policies`, y `audit`.
- **Lo que un delegado no puede hacer** no tiene ruta: cambiar nombre, rol o política de unión, aprobar rutas de subred, DNS ni el certificado de emisor. Conceder permisos solo existe con `write:grants` (§25, ADR-027).

## 25. Concesión delegada de permisos (ADR-027, fase 2)

La migración `0014_device_grants_delegated.sql` añade `device_grants.granted_by_device` (nulo si la concesión la dio un administrador) con borrado en cascada. `granted_by` sigue siendo no nulo: en una concesión delegada guarda al administrador que dio `write:grants` a quien la concede, de modo que el control plane anterior sigue listándola. Es aditiva.

El permiso nuevo **`write:grants`** (el séptimo de la lista cerrada) solo lo concede un administrador (§23). Un dispositivo que lo tiene, con la firma `AtDevice` y las mismas reglas de ventana, anti-repetición y tasa que §24:

- `GET /api/v1/device/admin/grants`: las concesiones de los dispositivos **de su alcance** (`[{"device_id","scopes","scope","granted_by_device","granted_at"}]`, sin `granted_by`).
- `PUT /api/v1/device/admin/devices/{dev}/grant` con el cuerpo de §23: concede o sustituye los permisos de un dispositivo de su alcance.
- `DELETE /api/v1/device/admin/devices/{dev}/grant` (cuerpo vacío): `204`; `404` si el destino no existe o no tiene concesión.

Reglas, por orden (`403` con código estable salvo indicación):

1. Sin `write:grants` en su concesión: `grant_missing`.
2. El destino es él mismo: `grant_self`. No existe o es de otra red: `404 not_found`. Fuera de su alcance: `out_of_scope`.
3. Cuerpo inválido: `400 invalid_grant` (lista vacía, repetida o desconocida; alcance mal formado o con dispositivos revocados o de otra red); destino no aprobado: `409 device_not_approved`.
4. **D2:** los permisos concedidos son un subconjunto de los suyos y no incluyen `write:grants`: `grant_exceeds_own`.
5. **D3:** con alcance `network` puede dar cualquier alcance; con `enrolled` o `devices` solo `devices` con una lista contenida en el suyo: `grant_exceeds_own`.
6. **D4:** solo sustituye o retira concesiones que él dio (`granted_by_device` = él): `grant_not_yours`.
7. Como mucho 64 concesiones dadas vivas por dispositivo: `409 grant_limit` (sustituir una propia no cuenta).

- **D5, cascada:** al sustituir o retirar la concesión de un dispositivo (por un administrador o desde `PUT`/`DELETE`), o al revocarlo, se retiran en la misma transacción las concesiones que él dio, con `device.grant_revoke` y `reason = grantor_changed`.
- **Auditoría:** `device.grant` y `device.grant_revoke` con `actor_kind = device` (`reason = delegate` al retirar una concesión propia). Eventos SSE: `devices` y `audit`.
- `GET /api/v1/networks/{net}/grants` (§23) añade `granted_by_device`.
- **Lo que no cambia:** un delegado sigue sin dar `write:grants`, sin cambiar la suya y sin tocar la de un administrador; el token de servicio sigue siendo de solo lectura.

## 26. Cuentas propias (ADR-028, fase 2: cuentas y organización personal)

Los datos de las cuentas viven en el servidor, en la misma base PostgreSQL que el resto (y por tanto en sus copias): usuarios, hash de la contraseña, hashes de los códigos de recuperación, organizaciones, redes y membresías. **Lo único que no guarda es la clave privada raíz de cada red propia**, que queda con su dueño (ADR-005, ADR-028 D1); la de una red gestionada la guarda cifrada el servidor (§28).

La migración `0015_local_accounts.sql` es aditiva: `users.personal_org_done`, `organizations.personal` y las tablas `local_credentials` y `recovery_codes`. El binario anterior las ignora.

- **Identidad local:** un `users` con `oidc_issuer = 'local'` y `oidc_subject` = el correo en minúsculas. El correo **no está verificado** y no se copia a `users.email`, así que «añadir por correo» (§17) no encuentra estas cuentas.
- `POST /auth/local/register` `{login, password, display_name?}` → `201 {user_id, recovery_codes[10]}` y `Set-Cookie` de sesión. La contraseña tiene de `ATENEA_ONE_CP_PASSWORD_MIN_CHARS` (12 por defecto, nunca menos de 8 aunque se configure menos) caracteres a 128 bytes y se guarda con argon2id (19 MiB, 2 pasadas, 1 hilo; como mucho 4 hashes a la vez, `429 rate_limited` si no hay hueco). `403 registration_closed` salvo que el operador ponga `ATENEA_ONE_CP_REGISTRATION_OPEN=true` (cerrado por defecto: actualizar no abre el registro). `400 invalid_login` o `invalid_password`; `409 conflict` si el correo existe (sin distinguir mayúsculas). Cupos `ATENEA_ONE_CP_REGISTER_PER_MINUTE` (5 por IP, IPv6 por /64) y `ATENEA_ONE_CP_REGISTER_GLOBAL_PER_MINUTE` (30). Los diez códigos de recuperación se muestran una sola vez y se guardan como SHA-256.
- `GET /auth/local/options` (público) → `{"registration_open": bool}`: lo que la pantalla de acceso lee para ocultar «Crear una cuenta» cuando el operador no ha puesto `ATENEA_ONE_CP_REGISTRATION_OPEN=true`. Ocultarlo no sustituye al bloqueo: el registro sigue respondiendo `403 registration_closed`. Cambiarlo exige reiniciar el servidor.
- `POST /auth/local/login` `{login, password}` → `204` y `Set-Cookie`. `401 invalid_credentials` igual para un correo desconocido y una contraseña errónea (se verifica contra un hash falso para igualar el tiempo). Cinco fallos seguidos desde una misma IP cliente (mismo agrupamiento que los límites por IP) bloquean **esa IP para esa cuenta** con espera creciente de 30 s a 15 min: `429 rate_limited`, incluso con la contraseña correcta. El bloqueo no es de la cuenta entera: un tercero que conozca el correo solo se bloquea a sí mismo y no impide entrar a su dueño desde otra IP. Un inicio correcto repone el contador de esa IP. Los contadores (`login_failures`) se purgan una hora después del último fallo; una cuenta inexistente no deja filas. Comparte `login_per_minute` por IP con el inicio OIDC.
- `POST /auth/local/recover` `{login, recovery_code, new_password}` → `204`. Consume el código (un solo uso), cambia la contraseña, repone los contadores de fallos de todas las IP y **cierra todas las sesiones** de la cuenta; no inicia sesión. Sin recuperación por correo (no hay SMTP): quien pierde la contraseña y los códigos pierde la cuenta, y el operador puede restablecerla.
- **Organización personal (D5):** cada cuenta, local u OIDC, recibe una vez una organización de la que es `owner` (`organizations.personal`); `users.personal_org_done` impide recrearla si la borra. Un usuario OIDC existente la recibe al volver a entrar. **No admite miembros**: `409 personal_org` en `POST/PUT …/members`.
- `GET /api/v1/issuer` (sesión) → `{"issuer_pubkey": <hex 32>}`: la clave pública del emisor del servidor, que el usuario pone en el certificado de emisor que firma con su raíz.
- Los cuerpos de registro, inicio de sesión y recuperación exigen `application/json`; sin CORS configurado, otro origen no puede enviarlos desde un navegador.
- GitHub como conector de Dex es configuración del despliegue, no del control plane. Miembros por red, invitaciones y cuotas: §27.

## 27. Miembros por red, invitaciones y cuotas (ADR-028, fase 2: parte B)

La migración `0016_network_members.sql` añade `network_members` (`viewer` o `enroller` por red) y `network_invitations` (solo el SHA-256 del token). Es aditiva: con el binario anterior, quien solo es miembro de una red no ve nada, porque no tiene membresía de organización.

- **Quién puede qué.** `viewer` lee los datos generales de la red (red, dispositivos, políticas, rutas, DNS, concesiones y auditoría). `enroller` además genera códigos de unión (`POST …/enrollment-tokens`) y aprueba dispositivos. Un código con `auto_approve: true` solo lo crea `admin` u `owner`: al `enroller` le responde `403 forbidden`, porque aprobaría sin huella. Nadie por invitación crea políticas, revoca, cambia DNS o rutas, ve el código de unión (`join-code`), toca el certificado de emisor ni invita: eso sigue siendo de `admin` u `owner` (invitar, de `owner`). Un miembro por invitación recibe `403 forbidden` en lo que no puede; quien no es miembro de nada, `404`.
- **Aprobar como `enroller`** exige el cuerpo `{"fingerprint": <huella completa>}` (`400 invalid_request` sin él, `409 fingerprint_mismatch` si no coincide), como un delegado (ADR-026). Un administrador no la necesita. La auditoría `device.approve` añade `by = enroller` en ese caso; el detalle del administrador no cambia.
- `POST /api/v1/networks/{net}/invitations` `{role: viewer|enroller}` (owner) → `201 {id, token, role, expires_at}`. El token (`atinv_…`, 256 bits) se muestra **una vez**; caduca a los 7 días y es de un solo uso. `400 invalid_role`; `409 invitation_limit` con 10 vigentes (`ATENEA_ONE_CP_MAX_OPEN_INVITATIONS`; las usadas, anuladas o caducadas no cuentan); `429 rate_limited`.
- `GET …/invitations` (owner): las 100 más recientes, sin token. `DELETE …/invitations/{id}` (owner): `204`; `404` si no existe, ya se usó o ya se anuló.
- `POST /api/v1/invitations/accept` `{token}` (sesión de cualquier cuenta, CSRF) → `200 {network_id, role}`. Inexistente, caducada, anulada o usada: `404`. Si la cuenta ya tiene acceso a la red (por su organización o como miembro): `409 already_member` y la invitación sigue vigente. No da acceso a la organización.
- `GET …/members`, `PUT …/members/{user}` `{role}`, `DELETE …/members/{user}` (owner): listan, cambian y quitan a los miembros por invitación (solo nombre visible, nunca correo). Quitar a alguien **no revoca los dispositivos que aprobó**: la auditoría (`device.approve`, actor) dice quién aprobó cada uno y el propietario decide. `DELETE /api/v1/networks/{net}/membership` (sesión, CSRF): el propio miembro por invitación abandona la red (`204`; `404` si no lo es, también para un miembro de la organización). Tampoco revoca los dispositivos que aprobó. Auditoría `network_member.leave`.
- `GET /api/v1/shared-networks` (sesión): las redes a las que la cuenta pertenece por invitación, con su `role`.
- **Cuotas (D4)**, por cuenta propietaria y en cualquier organización: `ATENEA_ONE_CP_PERSONAL_MAX_NETWORKS` (3 redes por cuenta, sumadas entre todas las organizaciones de las que es `owner`; `409 network_limit` si algún `owner` de la organización ya está en el tope) y `ATENEA_ONE_CP_PERSONAL_MAX_DEVICES` (64 no revocados por red, `409 device_limit`, también al enrolar y al pedir unión). Los nombres conservan el prefijo `PERSONAL_` por compatibilidad. Quien ya tenga más redes de las permitidas las conserva; solo se impide crear más.
- **Auditoría:** `invitation.create`, `invitation.revoke`, `network_member.join`, `network_member.set`, `network_member.remove` y `network_member.leave`.

## 28. Redes gestionadas por el servidor (ADR-029)

La migración `0017_managed_networks.sql` añade `networks.root_mode` (`own` por defecto, `managed`) y `networks.root_wrapped` (la semilla de la raíz cifrada; solo en las gestionadas). Es aditiva.

- `POST /api/v1/orgs/{org}/networks` solo exige `name`. **Sin `root_anchor`** la red es gestionada: el servidor genera la raíz Ed25519, la guarda cifrada con XChaCha20-Poly1305 (clave de envoltura `ATENEA_ONE_CP_ROOT_WRAP_KEY_FILE`, el id de la red como dato asociado) y firma el primer certificado de emisor (30 días, `issuer_serial` 1, auditoría `network.issuer_cert` con `{serial, managed: true}` y `actor_kind = system`). `409 managed_unavailable` si el servidor no tiene la clave de envoltura. **Con `root_anchor`** (64 hex) la raíz es del usuario (§26 y ADR-028) y el certificado se sube a mano.
- Sin `ipv4_cidr`/`ipv6_cidr` se asignan solos: el primer `/24` libre de `10.64.0.0/10` que no se solape con ninguna red existente (`409 address_pool_exhausted` si no queda) y un `/64` ULA derivado de bits aleatorios del id de la red. Los CIDR indicados se validan como siempre.
- `Network` y `SharedNetwork` añaden `root_mode`.
- **Direccionamiento elegible** (migración `0018_network_addressing.sql`: `networks.ipv6_cidr` pasa a admitir `NULL`; `ipv4_pool_start`/`ipv4_pool_end inet` con `CHECK networks_ipv4_pool`). El cuerpo de creación admite además:
  - `ipv6: false` → red **solo IPv4**: `ipv6_cidr` queda `null`, los equipos reciben una sola dirección y la configuración firmada lleva un único prefijo de red (el formato firmado ya admite de 1 a 4). `400 invalid_cidr` si se pide junto con `ipv6_cidr`. Un selector de política IPv6 responde `400 invalid_selector` salvo que lo cubra una ruta aprobada.
  - `ipv4_pool: {start, end}` → **rango de reparto**: los equipos solo reciben direcciones IPv4 entre `start` y `end` (inclusive), en orden; agotado el rango, `409 network_full` aunque al bloque le queden direcciones. Debe caber en `ipv4_cidr` sin usar su dirección de red ni la de difusión. Sin `ipv4_cidr`, la red es el bloque privado más pequeño (de `/8` a `/30`) que lo contiene. `400 invalid_pool` si no es IPv4, está al revés o no cabe.
  - `Network` y `SharedNetwork` devuelven `ipv6_cidr: string|null` e `ipv4_pool: {start, end}|null`. El rango no se puede cambiar después de crear la red.
- `PUT /api/v1/networks/{net}/issuer-cert` responde `409 managed_network` en una red gestionada: el servidor firma y renueva su certificado.
- **Renovación:** una tarea del control plane revisa cada hora las redes gestionadas y firma un certificado con serial mayor cuando el instalado ha consumido dos tercios de su vida (o falta). La raíz se descifra solo en memoria durante la firma. Si no se puede descifrar (clave de envoltura distinta) no se toca el certificado vigente.
- El agente y los formatos firmados **no cambian**: el certificado es el de ADR-005.

## 29. Conexiones automáticas y capacidad config_v3 (ADR-031)

- **Ajuste de red.** `auto_connect` (booleano). `POST /api/v1/orgs/{org}/networks` lo acepta y vale `true` por defecto. `PATCH /api/v1/networks/{net}` lo cambia junto con `name` o por separado (admin u owner); sin ninguno de los dos responde `400 invalid_request`. Las redes existentes reciben `false` al migrar, sin cambiar su acceso. El cambio solo afecta a las aprobaciones futuras: no altera conexiones existentes. Se audita como `network.auto_connect` solo si difiere del valor guardado.
- **Pares automáticos.** Dos dispositivos aprobados de la misma red tienen conexión automática si el aprobado más tarde tenía el ajuste activo en su aprobación y no existe una exclusión para esa pareja. Las exclusiones se guardan sin dirección. Los dispositivos aprobados antes de la migración no se conectan automáticamente entre sí. Un dispositivo revocado queda excluido de ambas vías.
- **Consulta.** `GET /api/v1/networks/{net}/devices/{dev}/auto-peers` (member) devuelve un array de UUID: solo los pares con conexión automática de ese dispositivo. No incluye las conexiones que existen solo por políticas manuales.
- **Exclusión.** `DELETE /api/v1/networks/{net}/devices/{dev}/auto-peers/{peer}` (admin u owner) registra una exclusión: `204` si la pareja tenía conexión automática y `404` si no es automática o no existe. No borra ni modifica políticas manuales: una política manual puede seguir permitiendo el acceso. La exclusión permanece tras reconectar uno de los dos dispositivos. Se audita como `auto_peer.block` con `{peer}`.
- **Conectar los aprobados actuales (ADR-034).** Acción puntual, admin u owner. `GET /api/v1/networks/{net}/connect-approved` no escribe y devuelve `{approved, pairs_total, pairs_new, exceptions_kept, manual_approved, fits, applied:false}`; `fits` es `{ok:true}` o `{ok:false, code, device_id}` con `code` `config_v3_required` o `policy_overflow`. `POST` (CSRF) con `{"approved": N}` aplica el cambio y devuelve lo mismo con `applied:true`. `N` debe ser el número actual de aprobados: si no, `409 stale_preview` sin cambios. Si la red no cabe responde `409` con ese `code` y `error.device_id`, sin cambios parciales. Da orden de aprobación único a los aprobados que no lo tenían y activa el ajuste de aprobación en todos; no cambia `auto_connect` de la red, no crea ni borra políticas y conserva las exclusiones. Es idempotente. Se audita como `network.connect_approved` con `{pairs_new, previous:[{device_id, approval_order, auto_connect_on_approval}]}`, y solo si algo cambió.
- **Alcance.** La conexión automática cubre dispositivos. No concede acceso a subredes anunciadas, funciones de administración ni a otras redes.
- **Capacidad `config_v3`.** Declara que el agente sabe leer la configuración firmada v3. Vale `false` por defecto:
  - `POST /api/v1/enroll` y `POST /api/v1/networks/{net}/join-requests`: campo booleano opcional en el cuerpo JSON. Un control plane anterior sin ese campo lo ignora.
  - `POST /api/v1/device/status`: parámetro de consulta opcional `?config_v3=true` o `?config_v3=false`. Fija la capacidad guardada del dispositivo; sin el parámetro no cambia lo guardado. Cada cambio se audita (`device.config_v3`). Va en la consulta, y por tanto dentro de la firma AtDevice (§3.3), porque ese cuerpo es estricto en servidores anteriores.
  - El servidor emite v3 solo a un agente que lo declara y solo cuando la configuración supera la capacidad de v1/v2 (más de 256 pares o reglas). Una configuración v3 admite hasta 499 pares y 1536 reglas. Nunca trunca pares ni abre una regla global para ahorrar espacio. Si una aprobación produce una configuración no representable para un agente afectado, se rechaza la aprobación completa, sin cambios parciales.
- **Auditoría.** Además de las acciones de §4, este bloque añade `network.auto_connect`, `auto_peer.block` y `device.config_v3`.

## 30. Notas de dispositivo

La migración `0021_device_notes.sql` añade `device_notes` (`device_id pk`, `network_id`, `note` de 1 a 500 caracteres, `updated_by`, `updated_at`). Es aditiva. Solo `admin` u `owner` con sesión de usuario: un token de servicio recibe `403 forbidden` aunque la ruta sea de lectura, y un `member` u otra organización, lo de siempre (§3.2).

- `GET /api/v1/networks/{net}/devices/{dev}/note` → `200 {"device_id","note","updated_at"}`; sin nota, `note` y `updated_at` son `null`. `404` si el dispositivo no es de la red.
- `GET /api/v1/networks/{net}/device-notes` → las notas de la red, `[{"device_id","note","updated_at"}]` ordenadas por `device_id`; solo los dispositivos que tienen nota.
- `PUT …/devices/{dev}/note` `{"note"}` (CSRF; `deny_unknown_fields`): guarda o sustituye. El texto se recorta y debe tener de 1 a 500 caracteres (`400 invalid_note`). Responde `200` con la nota guardada. Auditoría `device.note` con solo `{"length"}`: el texto no se registra.
- `DELETE …/devices/{dev}/note` → `204`; `404` si no había nota. Auditoría `device.note_remove`.
- La nota no se incluye en la configuración firmada.
