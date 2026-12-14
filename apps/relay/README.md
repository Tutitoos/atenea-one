# Relay de Atenea One

Reenvía únicamente datagramas cifrados entre asignaciones autorizadas y emparejadas.
No termina Noise, no recibe claves de sesión y no elige destinos suministrados por el cliente.

## Arranque

Construir con `cargo build -p atenea-one-relay --release`. Preparar una clave de firma
exclusiva para relay en el coordinator (no reutilizar claves de identidad/anclas):
`atenea-one-coordinator --print-relay-key` imprime su clave pública, que se configura
como `COORDINATOR_KEYS` en este proceso. La semilla privada permanece en el coordinator.

En el equipo del coordinator, con el directorio `/etc/atenea-one` preparado:

```sh
umask 077
openssl rand -hex 32 > /etc/atenea-one/relay-signing-key.hex
ATENEA_ONE_COORD_RELAY_SIGNING_KEY_FILE=/etc/atenea-one/relay-signing-key.hex \
  atenea-one-coordinator --print-relay-key
```

Configurar esa misma ruta en el servicio del coordinator y su lista `RELAYS`
con las entradas públicas UDP/TLS, `tls_name` y el mismo `relay_id` de cada instancia.
Generar una vez `openssl rand -hex 16` (rechazar cero), persistirlo y no reutilizarlo
entre relays distintos. `ATENEA_ONE_RELAY_ID` o `relay_id` es obligatorio: exactamente
32 hex minúsculos no cero. Rotar certificados no cambia esta audiencia.

Preparar certificado de servidor y clave privada PEM para el nombre público del
relay, emitidos por una CA confiable para los agentes. Para laboratorio se puede
usar una CA privada y configurar `relay_ca_file` en el agente. Restringir la clave
privada a modo 0600. No introducir claves ni certificados en Git; las pruebas
usan rcgen y material efímero, nunca certificados incorporados al repositorio.

Para un certificado efímero de laboratorio con OpenSSL ya instalado:

```sh
umask 077
openssl req -x509 -newkey ed25519 -nodes -days 1 \
  -keyout relay-key.pem -out relay-cert.pem \
  -subj /CN=localhost -addext 'subjectAltName=DNS:localhost'
```

Configurar `relay_ca_file` con ese certificado únicamente en clientes del
laboratorio; usar una CA y un certificado de servidor normales en producción.

Ejemplo de TOML local (rutas y clave pública sintéticas):

```toml
relay_id = "11111111111111111111111111111111" # sintético: generar uno propio
udp_listen = "0.0.0.0:443"
tcp_listen = "127.0.0.1:8443"
coordinator_keys = ["<clave-pública-Ed25519-hex-de-64-caracteres>"]
tls_cert_file = "/etc/atenea-one/relay-cert.pem"
tls_key_file = "/etc/atenea-one/relay-key.pem"
status_socket = "/run/atenea-one/relay.sock"
proxy_protocol = true
```

`ATENEA_ONE_RELAY_CONFIG=/etc/atenea-one/relay.toml atenea-one-relay` carga valores por defecto,
TOML y entorno, en ese orden. Crear previamente el directorio del socket de estado
con permisos de acceso apropiados. Una ruta de socket preexistente impide arrancar:
no se borra automáticamente un socket de otro proceso. SIGINT/SIGTERM detienen
listeners y conexiones y retiran el socket propio. Tras una caída abrupta, comprobar
que no existe otro proceso antes de retirar manualmente el socket residual.
`--print-config-example` imprime todos los valores por defecto en JSON (inspección;
para cargar un fichero se usa TOML).

UDP 443 es la entrada directa; HAProxy termina el encaminamiento TCP, **no TLS**,
y usa `send-proxy-v2` hacia TCP loopback 8443. También se puede escuchar TCP/TLS
directamente desactivando PROXY. Solo TLS 1.3, ALPN `atenea-relay/2`, sin 0-RTT.
PROXY exige loopback, comando PROXY y familia TCP4/TCP6; rechaza LOCAL, UNSPEC y
extensiones TLV. El plazo de handshake incluye la lectura de PROXY. La IP de esa
cabecera se usa para límites de asignación, tasa y conexiones. El límite global de
conexiones incluye sockets que todavía no han completado PROXY/TLS. Un error de
`accept` (p. ej. descriptores agotados, EMFILE) o de lectura UDP no detiene el
proceso: se registra con `tracing` y se espera 50 ms antes de reintentar; tras un
error de `accept` solo se pausan los listeners TCP y de estado, de modo que el UDP
sigue sirviéndose. El límite de descriptores (`nofile`) del proceso debe cubrir
TCP_TOTAL más los listeners; el relay no lo ajusta.

## Variables y límites

Todas tienen el prefijo `ATENEA_ONE_RELAY_`; el nombre del campo TOML es el sufijo en
minúsculas. Listas de entorno usan sintaxis Figment, por ejemplo
`ATENEA_ONE_RELAY_COORDINATOR_KEYS='["<hex>"]'`.

| Sufijo | Por defecto | Significado |
| --- | --- | --- |
| `CONFIG` | sin fichero | TOML opcional |
| `ID` | obligatorio | Audiencia persistente; TOML `relay_id`, 32 hex minúsculos no cero |
| `UDP_LISTEN` | `0.0.0.0:443` | Socket UDP |
| `TCP_LISTEN` | `127.0.0.1:8443` | Socket TCP |
| `METRICS_LISTEN` | `127.0.0.1:9103` | `GET /metrics` privado en listener HTTP separado; nunca HAProxy/Caddy; [operación](../../docs/operations/observabilidad.md) |
| `COORDINATOR_KEYS` | `[]` (obligatorio) | 1–32 claves públicas Ed25519 hex, no débiles |
| `TLS_CERT_FILE`, `TLS_KEY_FILE` | vacíos (obligatorios) | PEM del servidor |
| `PROXY_PROTOCOL` | `false` | Cabecera v2 obligatoria cuando se activa; listener loopback |
| `STATUS_SOCKET` | `/tmp/atenea-one-relay.sock` | Socket Unix de lectura |
| `MAX_ALLOCATIONS` | 4096 | Total de asignaciones, máximo 1.000.000 |
| `MAX_PER_NETWORK` | 1024 | Por red, no mayor que el total |
| `MAX_PER_IP` | 32 | Por IP de vinculación, no mayor que el total |
| `PACKETS_PER_SECOND` | 2000 | Cubo por asignación |
| `BITS_PER_SECOND` | 24000000 | Cubo por asignación, mínimo 8; precisión de un byte |
| `COOKIE_PER_SECOND` | 20 | Cubo COOKIE_REQ por IP |
| `ALLOC_PER_SECOND` | 10 | Cubo ALLOC por IP |
| `MAX_DATAGRAM` | 1530 | Tamaño máximo de carga DATA, no mayor que 1530 |
| `TCP_QUEUE` | 32 | Mensajes pendientes por conexión, máximo 65536; descarta el nuevo |
| `IDLE_SECS` | 90 | Inactividad de lectura TCP, máximo 86400. Solo una trama completa renueva el plazo: bytes sueltos de una trama sin acabar (slowloris) no mantienen la conexión |
| `TCP_PER_IP` | 8 | Conexiones por IP, no mayor que TCP_TOTAL. Con `PROXY_PROTOCOL` se aplica sobre la IP real al leer la cabecera PROXY (al aceptar, todas vienen del balanceador y no se cuentan por IP) |
| `TCP_TOTAL` | 2048 | Conexiones totales, máximo 65536 |
| `HANDSHAKE_SECS` | 10 | Plazo PROXY+TLS, máximo 300 |
| `ALLOC_SECS` | 5 | Primera asignación válida tras TLS, máximo 300 |
| `MAX_RATE_ENTRIES` | 65536 | Entradas origen/tipo de petición, máximo 1.000.000 |

Con todas las colas TCP llenas, la memoria retenida es como máximo
`TCP_TOTAL × TCP_QUEUE × (11 + MAX_DATAGRAM)` bytes: con los valores por defecto,
2048 × 32 × 1541 = 100 990 976 B (≈96 MiB), por debajo del `mem_limit: 256m` de los
compose de producción y del relay secundario (no incluye sesiones TLS, tablas ni el
resto del proceso). Subir TCP_QUEUE o TCP_TOTAL exige subir también ese límite.

Todos los límites son positivos. Cubos con ráfaga de un segundo; la renovación
no reinicia los cubos de DATA. Las cuotas por origen (tasas COOKIE/ALLOC,
MAX_PER_IP y TCP_PER_IP) agrupan IPv6 por prefijo /64 (IPv4 y direcciones
IPv4-mapped por dirección exacta); con IPv6 detrás de NAT/proxy, un /64 comparte
cuota. Si la tabla de tasas se llena se expulsan los cubos ya repuestos (barrido
acotado a uno cada 100 ms y en el ciclo de 5 s), de modo que orígenes nuevos
progresan bajo rotación de IP; solo se rechaza lo que excede su cuota. Por TCP,
antes de la primera asignación solo se admiten tramas ALLOC (otra trama cierra la
conexión); la asignación se detecta por el ALLOC_OK emitido, sin recorrer la
tabla. El barrido de asignaciones es cada 5 s; la vinculación deja de servir tráfico en su
instante de expiración aunque el barrido todavía no haya pasado. Las renovaciones
mantienen alloc_id y sustituyen la vinculación anterior; el tráfico no prolonga
la vida autorizada. Solo un ALLOC nuevo puede renovarla (máximo 120 s y nunca más
allá de not_after+30). Las lecturas TCP parciales están acotadas a una trama y un
bloque de lectura de 2048 bytes. Longitudes 0 y >2048 cierran la conexión. Las claves
de COORDINATOR_KEYS se validan y descomprimen al arrancar, no en cada ALLOC; la
verificación Ed25519 del token y de la prueba del dispositivo se ejecuta con el
estado compartido bloqueado.

**Límite conocido (decisión del 2026-11-14).** Cada ALLOC que supera la cookie, la cuota de su
origen y el `relay_id` cuesta una verificación Ed25519 por clave de coordinator, y el reenvío UDP
espera mientras tanto: un origen queda limitado por `alloc_per_second`, pero muchos orígenes
distintos (por ejemplo, prefijos IPv6 /64 de una /48) pueden gastar la CPU del relay en firmas
inválidas. No se saca la verificación del cerrojo ni se añade un presupuesto global de ALLOC:
con un solo hilo de trabajo (`cpus: 0.5` en los Compose) lo primero no libera CPU, y lo segundo
cambiaría la saturación de CPU por el rechazo de las asignaciones legítimas. La defensa es de
despliegue: más CPU o un segundo relay, y el filtrado de red delante. Corresponde al residual de
T20 del modelo de amenazas («fuentes independientes pueden consumir capacidad global»).

### Dimensionar varios dispositivos tras una IP

Una asignación es **dirigida**, no un par completo: una malla de N agentes requiere
N·(N−1) asignaciones, no N·(N−1)/2. Si K de esos agentes comparten la IP pública,
esa IP consume K·(N−1) asignaciones cuando todos usan relay. Con el valor 32 caben
6 agentes totalmente tras una IP (30 asignaciones), pero no 7 (42); N=8 requiere
56. En la topología home con un agente en otra NAT, N=6 consume 25 en NAT1 y
N=8 consume 49. No es un límite al número total de pares directos.

Para dimensionar ese despliegue, `ATENEA_ONE_RELAY_MAX_PER_IP=64` (o
`max_per_ip = 64` en el TOML) reutiliza la opción existente; no cambia el valor
por defecto. Rango: 1..=MAX_ALLOCATIONS (este último como máximo 1.000.000).
Respetar también MAX_PER_NETWORK/MAX_ALLOCATIONS y las cuotas independientes de
COOKIE/ALLOC. Si se exige TLS, TCP_PER_IP=8 limita conexiones dirigidas por IP:
subir MAX_PER_IP por sí solo no eleva esa capacidad ni elimina cuotas del coordinator.

## Estado

Cada conexión al socket Unix obtiene un objeto JSON seguido de salto de línea y
EOF. Proteger el directorio del socket para limitar quién puede leer metadatos.
No incluye IPs, identidades, tokens, cookies, firmas ni cargas.

```json
{
  "allocations": 2,
  "bound_udp": 1,
  "bound_tcp": 1,
  "tcp_connections": 1,
  "traffic": {
    "forwarded_packets": 2,
    "forwarded_bytes": 80,
    "udp_packets": 1,
    "udp_bytes": 40,
    "tcp_packets": 1,
    "tcp_bytes": 40,
    "drops": {"no_peer": 1},
    "rejects": {"1": 1}
  }
}
```

Todos los contadores son enteros no negativos. `bound_udp + bound_tcp = allocations`:
toda asignación está vinculada. Los contadores de transporte describen la dirección
de **salida**; bytes son solo datagramas cifrados, sin sobrecarga. Para TCP cuentan
la aceptación en cola (no confirman recepción remota). `drops` omite motivos con
cero eventos; motivos: `malformed`, `cookie`, `cookie_rate`, `unexpected`, `unbound`,
`size`, `allocation_rate`, `no_peer`, `udp_write`, `tcp_queue`, `tcp_closed`,
`tcp_capacity`, `tcp_protocol`. `rejects` usa claves de texto `1`–`11` de ALLOC_ERR
según [relay-v2](../../docs/protocol/relay-v2.md); omite códigos no observados.
Rechazos sin cookie no generan respuesta. Cada token189 y prueba ALLOC298 fija
una audiencia; no hay compatibilidad v1 ni token compartido entre relays.

## Pruebas y cobertura de §8

`cargo test -p atenea-one-relay`; `cargo clippy -p atenea-one-relay --all-targets -- -D warnings`;
`cargo fmt -p atenea-one-relay`. Todo funciona en loopback, sin privilegios ni Linux.

| Prueba | Cobertura |
| --- | --- |
| `udp_tls_and_mixed_bidirectional` | ALLOC UDP/TLS, ambos sentidos UDP↔UDP/TLS↔TLS/UDP↔TLS, estado Unix |
| `unpaired_unbound_and_rebinding` | Pareja ausente, origen no vinculado, renovación desde otra dirección |
| `invalid_tokens_proofs_cookies_and_time` | Emisor distinto, caducado, estructura mala, posesión mala, ts fuera de ventana, cookie inválida/de otro origen, red incorrecta sin pareja |
| `capacity_rates_size_and_tcp_frames` | Capacidad total/por IP, cookie por segundo, tamaño, longitud TCP 0/>2048 |
| `partial_frames_and_alloc_idle_handshake_deadlines` | Lecturas parciales, plazos handshake/ALLOC/inactividad |
| `bytes_sueltos_de_una_trama_sin_acabar_no_mantienen_viva_la_conexion` | Un byte cada 300 ms de una trama sin completar no renueva `IDLE_SECS` |
| `con_proxy_las_conexiones_pendientes_no_cuentan_contra_la_ip_del_balanceador` | Con PROXY, varias conexiones aún sin cabecera no se cierran por `TCP_PER_IP` |
| `proxy_v2_real_ip_and_alpn_rejection` | PROXY loopback, IP real en límite de conexiones, ALPN incorrecto |
| `tls12_and_connection_limits` | TLS 1.2 rechazado, límites TCP global/por IP |
| `expired_cookie_sweep_and_peer_state` | Reloj inyectado: cookie caducada, caducidad, barrido, avisos de pareja |
| `allocation_ip_network_packet_and_byte_limits` | Reloj inyectado: capacidad total/red/IP, ALLOC por segundo, cubos DATA paquetes/bytes |
| `refresh_rebind_pair_and_expire` | Tabla pura: renovación, pareja, caducidad y liberación de índices |
| `refill_and_bounds` | Reloj inyectado: recarga de cubos y tabla de tasas acotada |
| `ipv6_is_grouped_by_64` / `full_table_evicts_refilled_buckets_under_rotation` | Agrupación /64 y progreso de orígenes nuevos con la tabla llena bajo rotación |
| `per_ip_quota_covers_the_whole_ipv6_64` | MAX_PER_IP por /64 |
| `tcp_frame_before_alloc_closes_connection` | Trama TCP no ALLOC previa a la asignación cierra la conexión |
| `full_tcp_queue_drops_new_packet` | Cola llena descarta nuevo mensaje y cuenta sin crecer |
| `default_tcp_queues_fit_inside_the_container_memory_limit` | Peor caso de las colas TCP (conexiones × cola × 1541 B) no supera la mitad del `mem_limit` de 256 MiB |
| `accept_errors_do_not_stop_the_relay` | Listeners TCP y de estado con `accept` fallando de forma persistente: el relay sigue vivo y sirve UDP |

El rechazo de PROXY externo se garantiza además por validación de configuración
(listener solo loopback) y comprobación de la dirección del socket aceptado. La
caducidad de cookies y asignaciones usa reloj inyectado en pruebas puras, evitando
esperas de minutos. Laboratorios NAT y regresiones del agente/coordinator pertenecen
a sus respectivos componentes, no a este paquete.
