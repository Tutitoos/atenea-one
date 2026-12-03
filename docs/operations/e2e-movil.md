# E2E del núcleo móvil (fase 4, tarea 6 parcial)

- **Entorno:** laboratorio de la fase 3B (`tests/network-lab/run-e2e.sh e2e-mobile.sh`): PostgreSQL 17, Dex, control plane real y un agente real (A) con TUN en un espacio de red. El cliente es `atenea-mobile` (el mismo código que llevarán las apps) con el TUN sustituido por canales, tal como en el móvil.
- **Reproducir:** `tests/network-lab/run-e2e.sh e2e-mobile.sh > registro.txt` (salida distinta de cero si falla un caso). La imagen `atenea-lab` y el volumen del registro de Cargo deben existir (README del laboratorio). Después, `ATENEA_E2E_LOG=registro.txt pnpm --filter @atenea/desktop test` valida con los esquemas zod de la SPA la salida del núcleo.

## Resultados (última ejecución)

| Caso | Resultado |
| --- | --- |
| Alta del núcleo móvil con un token de un solo uso (`network_join` por dentro) | correcto; queda `pendiente_de_aprobacion` |
| El inventario del control plane muestra al dispositivo; reutilizar el token con otro dispositivo (claves ya creadas) | correcto; el servidor responde «token inválido, caducado o ya utilizado». (En la primera versión del script esta comprobación pasaba porque faltaban las claves, no porque el servidor rechazara el token; corregido) |
| Aprobación en el panel de laboratorio; el núcleo arranca con `network_start_config` + `start` y canales | `Running`, direcciones IPv4+IPv6 por IPAM, lease vigente |
| Ping ICMP IPv4 desde los canales del núcleo hasta A (agente real) | respuesta recibida |
| `network_status` (estado + salud) y `network_list` en marcha | salud `ok`, estado `conectada`; ambos pasan los esquemas zod de la SPA |
| Baja (`network_leave`) tras parar la sesión | el dispositivo queda `revoked` en el control plane y la carpeta local se borra |

## Qué no demuestra

- **El código de unión real.** Exige `https://`; el laboratorio sirve HTTP. La prueba construye el `JoinCode` a mano con URL loopback (el único `http` que acepta el núcleo móvil). La decodificación del código se prueba aparte (pruebas unitarias de `atenea-identity`).
- **El TUN del sistema** (Android `VpnService`, iOS `NEPacketTunnelProvider`) ni la SPA dentro del WebView: eso sigue siendo prueba con dispositivo (fase 3).
- **Tráfico más allá de un eco ICMP**, IPv6, NAT, relay ni datos móviles.
- **El socket del motor entre app y extensión en iOS** (primer riesgo de ADR-036): solo se probó el socket local en Linux.
- Hallazgos menores: con URL `http` el campo `server` sale `http:` (con `https` es el host); `join_status` conserva el valor del alta aunque luego se apruebe (igual que la CLI de escritorio; la SPA solo usa `state`).
