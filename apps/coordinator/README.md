# Coordinator de Atenea One

Servicio sin base de datos: presencia, rendezvous autorizado mutuamente y dos puertos STUN propios. Los candidatos son pistas, nunca rutas autenticadas. Configuración normativa: `docs/protocol/coordinator-v1.md` §§2–3 y 6.

## Arranque

```sh
ATENEA_ONE_COORD_ANCHORS='["<clave pública raíz: 64 caracteres hex>"]' \
  cargo run -p atenea-one-coordinator
```

Preparar el ancla con la **clave pública** de la raíz que firmó el certificado de emisor; no usar la clave de identidad del dispositivo ni la del emisor. Codificar sus 32 bytes públicos en hexadecimal; nunca copiar el fichero de clave privada. Se admiten varias raíces explícitas; el coordinator no aprende `next_anchor` de los anuncios. Una lista vacía o claves débiles/incorrectas impiden arrancar. HTTP escucha por defecto solo en loopback; para exposición pública usar un proxy HTTPS de confianza sin registrar Authorization ni cuerpos. `observed_ip` es la dirección del peer TCP inmediato (la del proxy cuando lo hay), no una dirección obtenida de `X-Forwarded-For`; es informativa, no autoriza candidatos.

`ATENEA_ONE_COORD_CONFIG=/ruta/coordinator.toml` carga TOML opcional; después las variables `ATENEA_ONE_COORD_*` prevalecen. Claves TOML en minúsculas. Listas en variables con sintaxis Figment: `ATENEA_ONE_COORD_STUN_PORTS='[3478,3479]'`, `ATENEA_ONE_COORD_ANCHORS='["hex", "hex"]'`.

| Sufijo de variable / clave TOML | Predeterminado | Uso |
| --- | --- | --- |
| `LISTEN` / `listen` | `127.0.0.1:8081` | Dirección HTTP |
| `METRICS_LISTEN` / `metrics_listen` | `127.0.0.1:9102` | `GET /metrics` privado, listener separado sin autenticación; [regla de red](../../docs/operations/observabilidad.md) |
| `STUN_BIND` / `stun_bind` | `0.0.0.0` | IP UDP; `::` permite IPv6 según la configuración dual-stack del sistema |
| `STUN_PORTS` / `stun_ports` | `[3478,3479]` | Dos puertos UDP distintos y no nulos |
| `ANCHORS` / `anchors` | `[]` (requiere configuración) | Raíces públicas hex de 32 bytes |
| `anchors_source` (solo TOML) | ausente (apagado) | Opt-in, ADR-018 § 3.4: `{ url = "http://host:puerto/internal/v1/root-anchors", secret_file = "/ruta", interval_secs = 60 }`. El coordinator consulta ese punto interno del control plane con `Authorization: Bearer <secreto>` cada `interval_secs` (5–3600). La respuesta es `{"anchors":[{"network_id":"hex","root_anchor":"hex"},…]}` (≤ 4096, ≤ 1 MiB); **una sola entrada inválida descarta la respuesta entera**. **Una raíz remota solo vale para su red**; las de `anchors` (estáticas) valen para cualquiera. Ante cualquier fallo (red, estado ≠ 200, JSON, secreto) conserva la última lista buena; nunca baja de las estáticas (≥ 1). `url` debe ser `http://` (red interna, nunca publicada); `secret_file`: fichero 0400/0600 de ≥ 16 caracteres, releído en cada consulta. Activarlo equivale a confiar en el control plane para decidir qué redes usan rendezvous y relay: solo con creación de redes restringida |
| `PRESENCE_TTL_SECS` | `60` | TTL máximo; también limita `not_after + 30` |
| `MAX_BODY_BYTES` | `327680` | Cuerpo HTTP máximo de `/v1/announce`; admite una configuración v3 en base64 con sus candidatos. El resto de rutas leen como mucho 16 KiB |
| `MAX_PRESENCES` | `4096` | Tabla de presencias |
| `MAX_LONG_POLLS` | `2048` | Peticiones events simultáneas; máximo 2 por dispositivo y ⌈total/4⌉ por red (512 por defecto) |
| `MAX_NONCES` | `65536` | Nonces retenidos 120 s; cuota por dispositivo mín(256, ⌈total/4⌉) y por red mín(8192, ⌈total/2⌉); exceso devuelve 429 |
| `MAX_RATE_ENTRIES` | `65536` | Entradas por tabla de cubos; llena deniega claves nuevas hasta reponer cubos |
| `ANNOUNCE_INTERVAL_SECS` | `2` | Cubo por dispositivo, ráfaga 1 |
| `RENDEZVOUS_PAIR_INTERVAL_SECS` | `1` | Cubo por par dirigido, ráfaga 1 |
| `RENDEZVOUS_PER_MINUTE` | `10` | Cubo por dispositivo, ráfaga 10 |
| `STUN_PER_SECOND` | `20` | Cubo por IP, compartido entre ambos puertos |
| `STUN_BURST` | `40` | Ráfaga STUN |
| `RELAY_SIGNING_KEY_FILE` | Sin clave | Semilla Ed25519 de 32 bytes hex (64 dígitos, salto final opcional); fichero regular con permisos 0400 o 0600, sin permisos de grupo/otros |
| `RELAYS` | `[]` | Hasta 4 entradas JSON de `{relay_id, name, udp?, tls?, tls_name?}`; ID de 32 hex minúsculos no cero, IDs/nombres únicos y nombre no vacío; al menos UDP o TLS `host:puerto`, nombre TLS obligatorio si hay TLS |
| `RELAY_TOKEN_TTL_SECS` | `300` | Vida del token, entre 1 y 600 segundos |

Para las filas sin clave TOML explícita se usa el sufijo en minúsculas. Todos los límites son positivos. Los cubos cuentan intentos autenticados, incluidos intentos no disponibles; no hay estado duradero. Barrido cada 5 s y antes de acceder a presencia; eventos caducan a 30 s, máximo 16 (se elimina el más antiguo). Máximo 8 candidatos saneados por anuncio. `RUST_LOG=info` activa el registro operativo sin configuraciones, firmas ni nonces.

Todas las peticiones firmadas comparten además cubos por dispositivo (1/s, ráfaga 16) y red (64/s, ráfaga 512), comprobados tras la firma y antes de reservar el nonce. Se purgan nonces caducados como máximo una vez por segundo; nunca se expulsan nonces vigentes para admitir otros. La cuota agotada devuelve 429, no un fallo de firma. Las cuotas son por proceso y no sustituyen la capacidad global: muchas redes independientes pueden consumirla. Los long-polls liberan los cupos global, de red y de dispositivo al responder o cancelarse, incluso si se sustituye la presencia.

## API pública

Todas las rutas `/v1` requieren `Authorization: AtDevice v1 device=<hex16>, ts=<unix>, nonce=<hex16>, sig=<hex64>`, construido con `atenea_one_identity::api_auth::sign_request`. Firma sobre método, ruta **y query exacta**, timestamp, nonce y hash del cuerpo. Ventana inclusiva ±60 s; nonce de un solo uso durante 120 s por dispositivo. JSON estricto sin campos desconocidos.

- `POST /v1/announce`: `{"config":"<base64 estándar de SignedConfig>","candidates":["192.0.2.1:51820","[2001:db8::1]:51820"]}`. Respuesta `{"ttl_secs":60,"observed_ip":"192.0.2.10"}`; TTL puede ser menor por el lease. Verifica cadena sin antirrollback; device de cabecera debe coincidir. Sustituye presencia y vacía eventos anteriores.
- `POST /v1/rendezvous`: `{"peer":"<32 caracteres hex>"}`. Respuesta `{"peer":"<hex>","candidates":["192.0.2.1:51820"]}`. Solo misma red y listas de pares mutuas. Encola al destino `{"kind":"connect","peer":"<hex del solicitante>","candidates":["..."],"seq":1}`. Secuencia global creciente del proceso.
- `POST /v1/relay`: `{"peer":"<32 caracteres hex>"}` firmado igual que rendezvous. Respuesta `{"relays":[{"relay_id":"11111111111111111111111111111111","name":"lab","udp":"relay.example:443","tls":"relay.example:443","tls_name":"relay.example","token":"<base64 estándar de 189 bytes>"}],"ttl_secs":300}`. No hay token raíz: cada entrada lleva su token relay-v2 solicitante→par, firmado con audiencia igual a su `relay_id`, en el orden configurado. Autoriza mutuamente en la misma red y encola al par `{"kind":"relay","peer":"<hex solicitante>","relays":[...],"ttl_secs":300,"seq":2}` con un token inverso par→solicitante por entrada. Cada token contiene la identidad Ed25519 de su origen registrada en la presencia vigente, ventana `ahora..ahora+ttl` y un identificador aleatorio independiente. Con R relays se firman 2×R tokens; los eventos relay y connect comparten cola, secuencia y caducidad.
- `GET /v1/events?wait=25`: espera 0–30 s (25 por defecto), respuesta `{"events":[{"kind":"connect","peer":"<hex>","candidates":["..."],"seq":1}]}`. Entrega y vacía cola; timeout devuelve `{"events":[]}`. Cancelar la petición libera su permiso inmediatamente.
- `GET /healthz`: público, `{"status":"ok","presence":2}` cuenta solo presencias vigentes, sin identificadores.

Errores JSON uniformes: `{"error":{"code":"invalid_signature","message":"invalid_signature"}}`. Códigos: 401 `invalid_signature`; 403 `invalid_config`; 404 `peer_unavailable` (inexistente, unilateral, otra red o desconectado indistinguibles); 409 `not_announced`; 429 `rate_limited`; 400 `invalid_request`; 413 `body_too_large`; 408 `request_timeout`; rutas/métodos desconocidos 404 `not_found`/405 `method_not_allowed`. El router de biblioteca requiere `ConnectInfo<SocketAddr>` para announce, como lo configura el binario; su ausencia produce 500 `missing_remote_address`.

**Plazo de petición.** Las rutas disponen de 10 s desde que se leen las cabeceras, cuerpo incluido: el cuerpo se lee antes de autenticar y, sin plazo, un cliente lento retendría la conexión. `GET /v1/events` tiene 40 s porque espera hasta 30 s por contrato. Si vence, 408 `request_timeout`. El proceso no limita la lectura de cabeceras ni las conexiones inactivas (`axum::serve` no expone esos plazos).

**Precisión del contrato:** sin presencia no existe clave para autenticar rendezvous/events. Si la cabecera tiene formato y tiempo válidos pero no hay presencia se devuelve 409; no se puede afirmar la validez de su firma. Cabeceras malformadas/fuera de ventana y firmas incorrectas con presencia dan 401. No hay red local fijada: announce admite cualquier red firmada por las raíces configuradas; redes distintas solo son incompatibles en rendezvous.

STUN acepta únicamente Binding request bien formado y responde XOR-MAPPED-ADDRESS (32 bytes IPv4, 44 IPv6); basura, respuestas y paquetes malformados no reciben respuesta. Nunca transporta tráfico de túnel. Cerrar el proceso elimina todos los registros; no hay persistencia, clustering, TLS integrado ni descubrimiento externo.

## Configurar relay

```sh
chmod 400 /ruta/relay-signing.hex
export ATENEA_ONE_COORD_RELAY_SIGNING_KEY_FILE=/ruta/relay-signing.hex
export ATENEA_ONE_COORD_RELAYS='[{"relay_id":"11111111111111111111111111111111","name":"principal","udp":"relay.example:443","tls":"relay.example:443","tls_name":"relay.example"}]'
atenea-one-coordinator --print-relay-key
```

La semilla debe generarse de forma segura y ser distinta de claves raíz, emisor y dispositivos. `--print-relay-key` imprime únicamente su clave pública hex y sale sin abrir sockets; entregar esa clave **pública**, nunca la semilla, al operador del relay para su lista `ATENEA_ONE_RELAY_COORDINATOR_KEYS`. El fichero TOML también permite `[[relays]]`; los endpoints admiten DNS, IPv4 e IPv6 entre corchetes y puertos 1–65535.

`relay_id` es obligatorio: generar una vez 16 bytes aleatorios con el RNG del SO, persistir sus 32 dígitos hex minúsculos y configurar exactamente el mismo valor en `ATENEA_ONE_RELAY_ID` del relay. El ID del ejemplo es solo para laboratorio; no derivarlo de DNS/IP/certificado ni regenerarlo con rotaciones o reinicios. No se aceptan IDs cero, mayúsculas, nombres vacíos, IDs/nombres duplicados ni más de cuatro relays; no se trunca la lista. Un cambio de ID exige actualizar ambos extremos y emitir tokens nuevos, sin alias ni compatibilidad relay-v1.

En contenedores monte el fichero con el UID del usuario del servicio y modo 0400. Se admiten 0400 y 0600; se rechazan, entre otros, 0440, 0640, 0644, 0604 y 0700.

Sin clave o sin relays, las peticiones autenticadas a `/v1/relay` reciben 503 `relay_unavailable`; el resto del servicio sigue funcionando. Clave configurada inválida o RELAYS inválido impiden arrancar. Relay tiene tablas independientes de rendezvous: ventanas móviles de una petición por par no dirigido cada 5 s y 10 intentos/minuto por dispositivo. El máximo compartido entre ambas direcciones es **cuatro concesiones direccionales por par y minuto**, equivalentes a dos emisiones HTTP exitosas; cada concesión incluye hasta cuatro tokens de audiencia. Así, dos relays generan cuatro tokens por emisión y cuatro relays generan ocho, sin consumir más peticiones ni recortar destinos: máximo 16 tokens reales/minuto/par. Los límites devuelven 429 `rate_limited` y las tablas llenas rechazan nuevas entradas. Sin presencia se conserva 409; autorización unilateral, otra red y par ausente conservan el mismo 404 que rendezvous. No se altera el intervalo configurable de rendezvous.

## Verificación (§7)

- `inspection_existing_vectors` (identity): válido, todos los negativos sin estado, aceptación explícita de errores antirrollback/reloj, identidad ajena estructuralmente válida, búsqueda entre múltiples anclas y raíz desconocida. Excepción del fixture existente `neg_wrong_device.bin`: además de cambiar el dispositivo deja un selector que referencia al dispositivo antiguo; se rechaza por `InvalidStructure` (paso 14), no por identidad local. Se conserva el vector original intacto y se prueba por separado la aceptación sin paso 10.
- `valid_config_replacement_expiry_and_sweeper`: anuncio válido, saneamiento/deduplicación, reemplazo, TTL y límite del lease exacto con reloj inyectado.
- `configurations_and_authentication_rejected_uniformly`: raíz distinta, configuración caducada o con firma inválida, device distinto, firma de petición inválida, desfase, cabecera inválida, nonce repetido.
- `mutual_authorization_and_uniform_unavailability`: mutuo válido, unilateral, no autorizado, ausente y red distinta con idéntico 404; 409 sin presencia.
- `long_poll_delivery_bounded_queue_and_event_expiry`: long-poll que despierta por evento, secuencia, máximo 16, descarte antiguo, caducidad a 30 s.
- `rate_presence_nonce_body_and_poll_limits`: límites announce/par/dispositivo, tabla de presencia, nonces y cuerpo.
- `cancelled_poll_releases_capacity_and_sweeper_runs`: cupo de polls, cancelación y barrido periódico.
- `device_nonce_quota_preserves_other_network` y `network_nonce_quota_preserves_other_network`: el exceso queda en su cuota y otra red sigue autenticándose.
- `device_poll_quota_preserves_other_network_and_cancellation` y `network_poll_quota_preserves_other_network`: concurrencia aislada y capacidad recuperada tras cancelación; métrica privada `atenea_one_long_polls`.
- `live_nonces_are_preserved_at_capacity_and_expired_nonces_are_reclaimed`: conservación antirrepetición y recuperación de capacidad al caducar.
- `bounded_and_refilled`: tabla de cubos acotada y reposición.
- `udp_binding_garbage_and_shared_rate_limit`: sockets UDP reales loopback, XOR-MAPPED-ADDRESS, basura ignorada, amplificación y límite por IP compartido entre puertos.
- `relay_two_and_four_audiences_inverse_events_and_grant_limits`: dos y cuatro relays conservan orden/endpoints, firma y 189 bytes por token, audiencia/red/origen/destino/identidad/ventana/TTL, IDs de token distintos, evento inverso sin token raíz, separación de rendezvous, cuota de 5 s compartida, dos emisiones/minuto independientemente del número de audiencias y recuperación a los 60 s.
- `relay_authorization_matches_rendezvous_and_missing_configuration`: igualdad de respuestas unilateral/no autorizado/otra red/ausente/sin presencia, autenticación requerida, 503 sin clave y/o relays sin afectar rendezvous.
- `relay_device_limit_and_shared_bounded_expiring_queue`: 10 solicitudes/min por dispositivo aun con cuatro relays, cola mixta de 16 con descarte antiguo y caducidad de relay a 30 s.
- `relay_config_validation_key_permissions_and_print_command`: ID obligatorio, tamaño/codificación estrictos/no cero, duplicados de ID/nombre, nombre vacío y quinta entrada rechazados antes de escuchar; cuatro relays válidos, endpoints inválidos, TTL 0 y >600, clave malformada/permisos abiertos, lectura JSON de RELAYS y salida pública de `--print-relay-key`.

```sh
cargo test -p atenea-one-identity -p atenea-one-coordinator
cargo clippy -p atenea-one-identity -p atenea-one-coordinator --all-targets -- -D warnings
```
