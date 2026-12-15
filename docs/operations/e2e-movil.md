# E2E del núcleo móvil (fase 4, tarea 6 parcial)

- **Entorno:** laboratorio de la fase 3B (`tests/network-lab/run-e2e.sh e2e-mobile.sh`): PostgreSQL 17, Dex, control plane real y un agente real (A) con TUN en un espacio de red. El cliente es `atenea-one-mobile` (el mismo código que llevarán las apps) con el TUN sustituido por canales, tal como en el móvil.
- **Reproducir:** `tests/network-lab/run-e2e.sh e2e-mobile.sh > registro.txt` (salida distinta de cero si falla un caso). La imagen `atenea-one-lab` y el volumen del registro de Cargo deben existir (README del laboratorio). Después, `ATENEA_ONE_E2E_LOG=registro.txt pnpm --filter @atenea-one/desktop test` valida con los esquemas zod de la SPA la salida del núcleo.

## Resultados (última ejecución)

| Caso | Resultado |
| --- | --- |
| Alta del núcleo móvil con un token de un solo uso (`network_join` por dentro) | correcto; queda `pendiente_de_aprobacion` |
| El inventario del control plane muestra al dispositivo; reutilizar el token con otro dispositivo (claves ya creadas) | correcto; el servidor responde «token inválido, caducado o ya utilizado». (En la primera versión del script esta comprobación pasaba porque faltaban las claves, no porque el servidor rechazara el token; corregido) |
| Aprobación en el panel de laboratorio; el núcleo arranca con `network_start_config` + `start` y canales | `Running`, direcciones IPv4+IPv6 por IPAM, lease vigente |
| Ping ICMP IPv4 desde los canales del núcleo hasta A (agente real) | respuesta recibida |
| `Session::ping` (la orden `device_ping`: cinco ecos inyectados en los canales, ranura de 1 s) hacia A, con su IP validada contra el estado del agente (2026-12-04) | resumen con respuestas; ejecutado en el laboratorio, no en un teléfono |
| `network_status` (estado + salud) y `network_list` en marcha | salud `ok`, estado `conectada`; ambos pasan los esquemas zod de la SPA |
| Baja (`network_leave`) tras parar la sesión | el dispositivo queda `revoked` en el control plane y la carpeta local se borra |

## Qué no demuestra

- **El código de unión real.** Exige `https://`; el laboratorio sirve HTTP. La prueba construye el `JoinCode` a mano con URL loopback (el único `http` que acepta el núcleo móvil). La decodificación del código se prueba aparte (pruebas unitarias de `atenea-one-identity`).
- **El TUN del sistema** (Android `VpnService`, iOS `NEPacketTunnelProvider`) ni la SPA dentro del WebView: eso sigue siendo prueba con dispositivo (fase 3).
- **Tráfico más allá de un eco ICMP**, IPv6, NAT, relay ni datos móviles.
- **El socket del motor entre app y extensión en iOS** (primer riesgo de ADR-036): solo se probó el socket local en Linux.
- Hallazgos menores: con URL `http` el campo `server` sale `http:` (con `https` es el host); `join_status` conserva el valor del alta aunque luego se apruebe (igual que la CLI de escritorio; la SPA solo usa `state`).

## Fase 5: rutas, DNS, LAN local y cambio de red (2026-12-04)

- **Reproducir:** `tests/network-lab/run-mobile-red.sh` (Docker, sin control plane: la configuración la firma `atenea-one issue`). Un router de subred real (`r`, anuncia `192.168.50.0/24` y `fd50::/64`) y una VM de la LAN (`h`); el núcleo móvil corre en su propio espacio de red y lo orquesta la prueba ignorada `lab_routes_dns_conflict_and_roaming`.
- **Resultado de la última ejecución (todo OK):** `network_state` recibe las dos rutas aprobadas y el DNS dividido (`10.77.0.2`, solo `lab.internal`), y hay eco de la VM de la LAN por la ruta; con `set_local_prefixes(["192.168.50.0/24"])` la ruta pasa a `conflict` en el informe del agente y desaparece de `network_state().routes`, y regresa al entregar la lista vacía; una configuración nueva sin rutas ni DNS los retira y se pierde el eco; el router no recibe nunca `~.`.
- **Hallazgo y corrección:** el backend móvil devolvía siempre `existing_routes() == []`, así que una ruta aprobada que solapara la Wi-Fi local nunca se marcaba en conflicto y la VPN la habría tapado. Ahora la capa nativa entrega los prefijos locales (`Session::set_local_prefixes`: Android con `ConnectivityManager`, iOS con `getifaddrs`, cada 5 s) y el motor los trata como rutas de otra interfaz. Compila en Android e iOS; **no se ha ejecutado en un teléfono**.
- **Cambio de dirección de origen:** al quitar la dirección del núcleo móvil y poner otra en la misma red, el siguiente eco al router se contestó de inmediato (0 ms contados desde que el guion avisó). Solo demuestra que el camino de datos sobrevive a un cambio de origen visto desde un único `connect` UDP; **no** sustituye medir Wi-Fi → datos móviles, suspensión ni segundo plano en un dispositivo (fase 3).
- **Límite del test de conflicto:** inyecta paquetes en los canales sin pasar por la tabla de rutas del sistema; lo que corta el tráfico en el teléfono es que la app no declare la ruta en la VPN (`network_state().routes`), y eso es lo que se comprueba.

## Pruebas en un iPhone real (2026-12-15)

iPhone 15 Pro Max con la app 0.1.46 (build 46, que ya lleva #537, #538 y #548–#550), unido a dos redes del piloto. Las hizo el operador a mano mientras el asistente miraba el servidor; los tiempos son los que vio en pantalla, no medidos.

| Prueba | Resultado |
|---|---|
| #550, pulsar Conectar con la red ya conectada | Responde al instante y sin error (antes: espera de 60 s y «El túnel no ha conectado en 60 s»). |
| #550, conectar otra red con una activa | Sale «Ya hay otra red conectada: desconéctala antes de conectar esta» al instante, sin cambiar la red activa. |

Durante las dos, la red conectada no se cayó (lo dice el operador; el servidor la mostraba `online` antes y después, pero sus registros no guardan eventos de presencia, así que no la prueban por sí solos).

**Sin probar en dispositivo:** #538 y #549 (fallo al aplicar o arrancar el túnel; difíciles de provocar y cubiertos por pruebas de lógica) y #548 (clave de almacenamiento perdida; exige borrar el Keychain).

### Build con Swift 6 (#592), mismo día

Compilado desde `main` (`a34a152`) en la sesión gráfica del Mac, firmado con el mismo equipo y bundle, e instalado con `devicectl` **encima de la 0.1.46, sin desinstalar** (queda 0.1.47, build 47, app y extensión).

- Al reemplazar la extensión el túnel se cayó (`4mans` pasó a `stale` y el ping no respondía): es lo esperado al actualizar un túnel activo.
- Tras pulsar Conectar en la app: conectó en unos 3 s (tiempo visto por el operador) y sin error; `4mans` volvió a `online` y el ping desde el servidor a su dirección de red respondió dos veces seguidas (rtt medio 85–103 ms).
- `4mans` seguía unida: la app la mostró y conectó sin volver a unirla (la otra red del teléfono no se miró).

**#537 (cambio a una LAN que solapa una ruta aprobada): solo probada en el banco, decisión del responsable.** Se intentó prepararla en el teléfono y no hay con qué: ninguna de las dos redes del iPhone tenía rutas (solo `kena`, a la que no está unido, tiene `10.40.1.0/24`), así que ni el wifi de casa (`192.168.1.0/24`) ni ningún otro solapa nada. Probarla exigiría crear y aprobar una ruta `192.168.1.0/24` en `4mans`, una red real, y el responsable decidió no hacerlo. Queda cubierta por la prueba con el motor real de #537 (instalada → conflicto → instalada) y el banco de la fase 5 de arriba, que no pasan por la tabla de rutas de iOS.

### Cambio de red y bloqueo largo en el iPhone (0.1.47, mismo día)

**No cierra P4:** [ADR-030](../architecture/ADR-030-cambio-de-red-y-despertar.md) habla del agente de los equipos (`netwatch`, macOS y Linux). El iPhone usa el camino móvil y delega en iOS, así que estas medidas son del cliente móvil, no del agente de escritorio.

Medido desde otro dispositivo de la red (un PC de `4mans`, con un ping cada segundo al iPhone en las fases 1 y 2 y cada 10 s en la 3). Las acciones las hizo el operador a mano. Los relojes del PC, el servidor, el Mac y GitHub coincidían.

| Prueba | Resultado |
|---|---|
| Wifi → datos móviles | Corte de unos 2 s y otro de 18 s pocos segundos después; recuperado y estable en unos 24 s desde el primer corte, sin tocar el teléfono. Después, 2 min sin cortes. |
| Datos móviles → wifi | Corte de 6 s (4 pings perdidos). El rtt bajó de 50–110 ms a 4–8 ms. Después, 2 min 25 s sin cortes. |
| Bloqueado 36 min con wifi, ping cada 10 s | 0 de 222 pings sin respuesta, ningún corte. La mediana de rtt pasó de 8–36 ms a 114–168 ms a partir de las 19:18 UTC, lo que cuadra con una radio en reposo; que el teléfono estuviera bloqueado todo ese tiempo lo dice el operador, no lo comprueba nada. |

Límites: el log crudo de las fases 1 y 2 se perdió por un error al cambiar de monitor (las cifras de la tabla se habían extraído antes); la primera vez que el operador dio por hecha la fase 3 habían pasado 3 minutos y no 30, y se repitió; el ping a 10 s no resuelve menos de unos 10 s ni detecta cortes más cortos entre dos pings; el ping mantiene tráfico en el túnel, así que no mide un teléfono sin recibir nada.

Sin probar: cambio de red real con un teléfono en un trayecto (varias redes seguidas), uso prolongado con datos móviles y las pruebas #538, #548 y #549 de arriba. **P4 sigue abierto:** falta la suspensión real de un equipo con el agente de escritorio y el cambio de wifi real en un equipo, medidos de extremo a extremo.
