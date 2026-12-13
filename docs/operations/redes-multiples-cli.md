# Varias redes con la CLI (ADR-013 fases 2 y 3)

- **Estado:** fases 2 y 3 probadas en laboratorios Docker (Linux) y en la CI de macOS (runner desechable: instancia heredada + dos redes por `launchd`, commit `b81af18`); **nunca ejecutadas en el equipo del piloto**. Todos los valores de los ejemplos son sintéticos.
- **Referencias:** [ADR-013](../architecture/ADR-013-redes-multiples-y-union-por-codigo.md), [código de red v1](../protocol/join-code-v1.md), instalación en [Linux](instalacion-linux.md) y [macOS](instalacion-macos.md).
- **Alcance:** CLI Unix (Linux y macOS), sin interfaz gráfica. **Windows está aplazado**: `atenea-one network …` sigue devolviendo «no está soportado todavía en Windows»; servicio por red y adaptador Wintun por red requieren una fase propia con pruebas elevadas. El flujo de [instalación Windows](instalacion-windows.md) continúa con una sola red.

## Comandos

Todos aceptan `--root <dir>` (también `ATENEA_ONE_NETWORKS_DIR`). `join`, `up`, `down`, `leave` y `services publish` cambian el sistema y se ejecutan como root.
El indicador global `--backend auto|process|system` selecciona el gestor. `auto` usa systemd en Linux si es PID 1 y launchd en macOS; sin systemd conserva el arranque como proceso. `process` fuerza ese modo (laboratorios) y `system` fuerza el gestor nativo. Se conserva la selección en `network.json` (`service_backend`) y `list` la muestra como `backend`. Antes de cambiar de gestor hay que parar la instancia con su gestor actual.

```sh
atenea-one network inspect "ATENEA1-…" [--json]
sudo atenea-one network join "ATENEA1-…" [--name EQUIPO] [--yes] [--up] [--status-gid GID] [--stun-host HOST [--relay-ca RUTA]] [--insecure-http]
atenea-one network list [--json]
sudo atenea-one network up    <id|prefijo|sufijo|nombre>
sudo atenea-one network down  <id|prefijo|sufijo|nombre>
sudo atenea-one network leave <id|prefijo|sufijo|nombre> [--yes] [--offline]
sudo atenea-one network up <uuid> --backend system    # habilita el servicio para el siguiente arranque
sudo atenea-one network up <uuid> --backend process   # laboratorio: proceso, sin servicio
sudo atenea-one services publish <on|off> --network <id|prefijo|sufijo|nombre>   # ADR-024
```

- **`inspect <código>`**: decodifica y muestra nombre, servidor, UUID, huella de la raíz y si lleva token; no requiere root, no toca el disco ni usa la red. Nunca muestra el token. Con `--json` imprime una sola línea con este formato (valores del vector sintético de [código de red v1](../protocol/join-code-v1.md)): `{"name":"Red de ejemplo","server":"control.example.test","network_id":"01020304-0506-0708-090a-0b0c0d0e0f10","root_fingerprint":"6c4b-fd0b-2585-9aae-61ad-9159-3650-be21","has_token":false}`. Un código inválido termina con error `código no válido: …`, salida distinta de cero y sin nada en stdout.
- **`join <código>`**: decodifica el código (cualquier error termina sin tocar el disco), **muestra y pide confirmación** (nombre de la red, servidor, id, **huella de la raíz**, si el código lleva token o es de solicitud, y el aviso de que una red puede instalar rutas privadas y DNS para dominios concretos). Sin terminal interactiva y sin `--yes` se niega; con `--yes` no pregunta. Después crea claves **nuevas para esa red** (`device-init`), genera el `agent.toml` con la raíz **fijada desde el código** (nunca desde el servidor) y registra el dispositivo: con token por `POST /api/v1/enroll`, sin token por `POST /api/v1/networks/{id}/join-requests` (red `con_solicitud`). Termina imprimiendo la huella del dispositivo, el estado (`pendiente_de_aprobacion` o `aprobada`) y el siguiente paso. Si falla antes de que el servidor acepte, **borra** el directorio de la red; si el servidor ya aceptó y falla algo local, lo conserva y lo explica. `--name` es el nombre del dispositivo (sin él, el del sistema). `--insecure-http` es solo de laboratorio: sustituye `https://` por `http://` en la URL del código.
  La opción `--status-gid <u32>` escribe `status_gid = N` en el `agent.toml` de esa red para permitir que ese grupo lea su socket de estado; sin ella se conserva el acceso exclusivo de root.
  Las opciones `--stun-host <host>` y `--relay-ca <ruta absoluta>` escriben la sección `[coordinator]` del `agent.toml` de esa red: `url` es la **del propio código** (la misma que `[sync]`), `stun` son `<host>:3478` y `<host>:3479` (el agente exige los dos puertos del mismo servidor) y `relay_ca_file` solo si el relay usa una CA propia. Los fija quien ejecuta el comando y no se toman del servidor; tienen prioridad sobre lo que lleve el código. Se validan **antes** de confirmar y de tocar el disco (`--stun-host`: nombre o IPv4 sin puerto; `--relay-ca`: ruta absoluta a un fichero existente; requiere `--stun-host`). Sin `--stun-host` ni bloque en el código el equipo solo se sincroniza (sin rendezvous ni relay, es decir, sin camino directo) y `join` lo avisa.
  **Conectividad desde el código (ADR-018).** Si el servidor está configurado para ello, el código lleva el host STUN y, opcionalmente, el SHA-256 de la CA del relay: `join` escribe `[coordinator]` sin más opciones. La CA no viaja en el código: `join` la descarga de `GET /api/v1/relay-ca` **después de confirmar y antes de tocar el disco o registrar nada**, la acepta solo si su SHA-256 (del DER) coincide con el del código y la guarda en `<red>/device/relay-ca.pem` (0644, `[coordinator].relay_ca_file`). Si no coincide, no responde o no es un único certificado, aborta sin dejar nada. `--stun-host` explícito **sustituye** el bloque del código entero (no se descarga CA y se avisa); `inspect` muestra la conectividad que lleva el código. Un código sin bloque se comporta como en la 0.1.8.
  **`--up`** arranca la red al terminar (`network up`); no espera a la aprobación. Si el servidor ya aceptó la solicitud pero `up` falla, la unión se conserva y el error indica `network up`. Sin `--up` no se arranca nada.
- **`list`**: nombre, id corto, servidor, interfaz, puerto y estado: `detenida`, `iniciada, sin configuración` (pendiente de aprobación o sin sincronizar), `conectada`, `conflicto: …` (la configuración solapa con otra interfaz o ruta, ver límites) o `desconocida` (sin permiso para atravesar el directorio de ejecución o leer el socket de estado, o agente que no contesta a tiempo). `--json` es estable para la app: array de objetos con los campos de `network.json` más `state` (`detenida`, `iniciada_sin_configuracion`, `conectada`, `conflicto`, `desconocida`) y `detail`. Las redes se sondean a la vez: tarda lo que la más lenta, no la suma de todas.
- **`up` / `down`**: arrancan o paran la instancia de esa red con su configuración; son idempotentes. La red se identifica por id completo, prefijo o sufijo único (≥ 4 caracteres) o nombre único; si es ambiguo se listan las candidatas.
- **`leave`**: confirma y **revoca el dispositivo en el servidor mediante una petición firmada con las claves de esa red**, también si la solicitud está pendiente de aprobación. Solo después para la instancia, ejecuta `atenea-one-agent cleanup` de esa red y **borra su directorio, claves incluidas** (irreversible). No toca ninguna otra red. Si el servidor no responde o rechaza, falla sin parar ni borrar nada; reintenta cuando esté disponible. Si la revocación ya se completó y falla la limpieza local, el error lo indica: el dispositivo **ya está revocado**, aunque queden ficheros locales. Repetir la revocación es seguro.
- **`leave --offline`**: salida de emergencia sin contactar con el servidor; conserva la confirmación y `--yes`, limpia y borra solo lo local. Emite un aviso explícito: el dispositivo **SIGUE registrado en el servidor** y un administrador debe revocarlo por la huella y el id mostrados. Sin las claves borradas ya no podrás firmar su retirada. La aplicación no ofrece esta opción: si el servidor falla, muestra el error del CLI.
- **`services publish <on|off> --network <red>`** (ADR-024, fase 5): fija `[services] publish` en el `agent.toml` de esa red, conservando el resto del fichero (comentarios, orden y espacios; solo cambia esa clave, o añade la sección `[services]` si no existe), con escritura atómica y el mismo modo, propietario y grupo que el original. Si el agente de la red está en marcha, le envía la orden `services-reload` y **no corta el túnel**: el agente relee solo `[services]` y la publicación empieza o se detiene en el siguiente informe (≤ 15 s). El comando espera a ver `services_publish` con el valor pedido en el estado; si el agente no lo adopta (por ejemplo, `[services]` inválido) o es anterior a esta orden, **restaura el fichero** y falla con un error. Con la red parada solo edita el fichero y avisa. Es idempotente; un fichero inválido no se toca; imprime como última línea `publish=on` o `publish=off`. Solo Unix: en Windows devuelve «no está soportado todavía».

`join`, `leave` y la asignación de interfaz/puerto se serializan con un bloqueo exclusivo del directorio raíz (`File::lock`); también `up` y `down` lo respetan. La asignación reserva los recursos declarados de la instancia heredada aunque esté parada, y comprueba los puertos contra el sistema.

## Administración delegada (ADR-026)

Si un administrador concedió permisos a este dispositivo en una red, estas órdenes los ejercen con la clave de identidad de esa red. **Solo existen en esta CLI: ninguna concede permisos** (eso es del panel). Todas llevan `--network <id|prefijo|sufijo|nombre>` y `--json` (imprime la respuesta del servidor tal cual), se ejecutan con los mismos privilegios que `join` (root en Linux y macOS; consola elevada en Windows) y necesitan un control plane con las rutas `/api/v1/device/admin/`; con uno anterior responden «el servidor no admite administración delegada».

```sh
sudo atenea-one network permissions --network RED
sudo atenea-one network devices     --network RED
sudo atenea-one network join-code   --network RED [--ttl 600]
sudo atenea-one network approve HUELLA --network RED
sudo atenea-one network revoke  DISPOSITIVO --network RED [--yes]
sudo atenea-one network policy list   --network RED
sudo atenea-one network policy add    --network RED --from A --to B [--proto tcp --ports 22]
sudo atenea-one network policy remove ID --network RED [--yes]
sudo atenea-one network grants     --network RED
sudo atenea-one network grant DISPOSITIVO --network RED --permission read:devices[,…] [--scope devices --devices A,B]
sudo atenea-one network ungrant DISPOSITIVO --network RED [--yes]
```

- **`permissions`**: los permisos y el alcance de las escrituras de este dispositivo. **`devices`** y **`policy list`** muestran toda la red (permisos `read:devices` y `read:policies`); `devices` marca con `*` lo que está dentro del alcance.
- **`join-code`** (`write:join-codes`): código de un solo uso de 60 a 3600 s (600 por defecto) y sin aprobación automática. Se imprime **una sola vez** y no se guarda en disco. El equipo que lo use entra pendiente.
- **`approve <huella>`** (`write:approve-devices`): exige la huella completa (8 grupos de 4 hex en minúsculas, la que muestra el equipo al unirse). Busca el dispositivo con esa huella, comprueba que está pendiente y envía la aprobación **con la huella**; el servidor la vuelve a comparar. Si no hay ninguno o ya no está pendiente, no se envía nada.
- **`revoke <dispositivo>`** (`write:revoke-devices`) y **`policy remove <id>`** (`write:policies`): piden confirmación; sin terminal interactiva exigen `--yes`.
- **`policy add`** (`write:policies`): `--from` y `--to` son id o nombre (un nombre debe ser único entre los no revocados) y solo se envían dispositivos, nunca `any` ni prefijos. `--proto` es `any` (por defecto), `icmp`, `tcp`, `udp` o `icmpv6`; `--ports` (`22` o `8000-8100`) solo con tcp o udp.
- **`grants`, `grant` y `ungrant`** ([ADR-027](../architecture/ADR-027-concesion-delegada-de-permisos.md); permiso `write:grants`, que concede un administrador desde el panel): `grants` lista las concesiones de los dispositivos del alcance y quién las dio. `grant <dispositivo> --permission P[,P…] [--scope devices --devices A,B]` concede o sustituye los permisos de un dispositivo del alcance; `--scope devices` (por defecto) pide una lista contenida en el propio alcance, y `enrolled` o `network` solo valen si el propio alcance es toda la red. No se puede dar más de lo que se tiene, ni `write:grants`, ni cambiar los propios permisos o los de un administrador. `ungrant <dispositivo>` retira lo que diste tú (y lo que ese dispositivo hubiera dado) y pide confirmación; sin terminal interactiva exige `--yes`.
- Los errores del servidor se traducen a un mensaje: sin permiso (`grant_missing`), fuera de alcance (`out_of_scope`), huella distinta, demasiados códigos vivos, etc. Un `401` suele indicar el reloj del equipo o un dispositivo revocado.

## Disposición en disco

Raíz por defecto: `/var/lib/atenea-one/networks` (Linux) y `/Library/Application Support/Atenea One/networks` (macOS).

```
<raíz>/<uuid>/                 # UUID en minúsculas, modo 0711 (ver nota)
├── network.json               # 0644: metadatos NO secretos
└── device/                    # 0700
    ├── noise.key  identity.key  bundle.bin   # claves nuevas para esta red
    ├── agent.toml             # 0600: raíz del código, sync contra la URL del código
    ├── config.bin  state/     # los crea el agente
    └── agent.log
```

`network.json`: `network_id`, `name`, `server`, `url`, `root_anchor_fingerprint`, `device_id`, `device_fingerprint`, `interface`, `listen_port`, `created` (segundos Unix) y `join_status`. **El token del código no se guarda nunca en ningún fichero.**

Nota (decisión fuera del contrato): el directorio de la red es 0711 en vez de 0700 para que `list` funcione sin root leyendo `network.json`. Otros usuarios locales pueden así leer, sabiendo el UUID, el host del servidor, el id y el nombre de la red, las huellas (de la raíz y del dispositivo), la interfaz y el puerto; nunca claves ni token (`device/` es 0700 y `agent.toml` 0600). Sin acceso al socket de estado `list` muestra `desconocida`.

| Recurso | Regla |
| --- | --- |
| Interfaz | `atenea-one<N>` con la N libre más baja (según los `network.json` y, en Linux, `/sys/class/net`); las redes migradas desde 0.1.45 conservan su `atenea<N>` |
| Puerto UDP | el primero libre ≥ 51820 que no usen otras redes y que se pueda abrir (bind de prueba) |
| Sockets | `/run/atenea-one/<id8>/control.sock` y `status.sock` (Linux) o `/var/run/atenea-one/<id8>/…` (macOS); `ATENEA_ONE_RUN_DIR` lo sustituye (laboratorio). Los crea `up` (0755 root; el agente exige directorio de root y no escribible por grupo/otros) |

`<id8>` son los **últimos** 8 dígitos hex del UUID: los UUIDv7 del servidor comparten el prefijo temporal, de modo que los 8 primeros colisionan. `join` rechaza una colisión.

## Servicios por red y compatibilidad

La instancia heredada continúa con `atenea-one-agent.service` y `/etc/atenea-one/agent.toml` (Linux), o `one.atenea.agent` y `/Library/Application Support/Atenea One/agent.toml` (macOS). No se convierte ni se reutiliza como servicio de una red. Puede coexistir con varias redes; se reservan su interfaz y puerto, y los sockets por red quedan separados.

### Linux (systemd)

El `.deb` instala `atenea-one-network@.service` con el mismo endurecimiento que la unidad heredada. `network up` escribe un drop-in root para la configuración `<root>/<UUID>/device/agent.toml`, limita la escritura al dispositivo de esa red y configura `RuntimeDirectory=atenea-one/<id8>`; después ejecuta `systemctl enable --now atenea-one-network@<UUID>.service`. Así vuelve tras arrancar el sistema. El lanzador `/usr/lib/atenea-one/network-agent` valida el UUID y prepara el directorio de ejecución propio como root:atenea-one 0750. El padre compartido se conserva para que parar la instancia heredada no retire los sockets de otras redes.

`network down` ejecuta `systemctl disable --now` (no vuelve tras reiniciar); `leave` además elimina el drop-in y las claves locales. Una actualización con `dpkg -i` reinicia únicamente las instancias que estaban activas (incluida la heredada); una instalación nueva no activa nada. Remove/purge paran y deshabilitan todas las instancias, limpian sus interfaces y **conservan claves, configuraciones y directorios de red**. No es lo mismo que `network leave`.

### macOS (launchd)

El CLI genera `/Library/LaunchDaemons/one.atenea.network.<id8>.plist` como root:wheel 0644, con `KeepAlive/PathState` sobre su configuración. Ejecuta `launchctl enable` y `bootstrap` para esa etiqueta; `down` hace `disable` y `bootout` para que no vuelva tras reiniciar. El lanzador `atenea-launchd.sh [UUID [ROOT]]` conserva exactamente el modo heredado sin argumentos y valida UUID, ruta absoluta, cadena de propietarios root y ausencia de enlaces o escritura de grupo/otros. No se admite un `--root` bajo `/tmp` ni una ruta de usuario para un servicio; en modo proceso sí sirve para pruebas.

Las redes llevan `resolver_owner = "<id8>"` en su TOML; los resolutores tienen la marca `# Atenea One: resolver administrado (<id8>)`. Solo la instancia heredada usa la marca antigua sin id. Cada parada/cleanup retira exclusivamente sus propios ficheros: nunca sobrescribe ni borra los de otra instancia ni los ajenos. Un dominio ya reclamado provoca `dns_domain_conflict` en `config.last_error` **antes de aplicar direcciones, rutas o DNS**, también al actualizar solo DNS.

El desinstalador retira servicios/plists y limpia cada red sin borrar sus claves ni directorios, esperando (hasta 20 s) a que cada servicio quede descargado antes de ejecutar su `cleanup` fuera de línea: `bootout` es asíncrono y, si el `cleanup` corría mientras el agente aún se paraba, ambos competían por los mismos ficheros de resolver y sockets (el desinstalador llegó a salir con 1 en la CI). Por la misma razón, la limpieza de DNS del agente en macOS trata como éxito que un fichero propio ya no exista; `postinstall` conserva el comportamiento heredado y reinicia solo las redes cargadas, no las deshabilitadas, esperando a que cada servicio quede descargado antes de volver a cargarlo (`bootout` es asíncrono). Esto se comprobó en la CI de macOS; **no ejecutar `tests/macos/run.sh`, `postinstall`, desinstaladores ni `launchctl` en el equipo del piloto**. La CI no ejercita en macOS `network_overlap` ni `dns_domain_conflict` (solo pruebas unitarias y, el solape, el laboratorio de Linux).

## Migrar la instalación heredada (ADR-013 §10)

Una red = una instancia. La instalación heredada (un único `agent.toml`) se importa como una red más; sin redes unidas el equipo no está conectado a nada. Todos los valores de los ejemplos son sintéticos.

```sh
atenea-one network legacy [--json]                      # sin root: {"present": true|false}
sudo atenea-one network migrate-legacy [--name EQUIPO] [--yes]
```

- **`legacy`** solo comprueba con `Path::exists` si existe el `agent.toml` heredado (`/etc/atenea-one/agent.toml` o `/Library/Application Support/Atenea One/agent.toml`) y que su red no esté ya importada. Texto: «Hay una instalación heredada pendiente de importar» / «No hay instalación heredada».
- **`migrate-legacy`** (root; Windows: «no soportado») valida todo antes de tocar nada (UUID bien formado, sin colisión de id corto con otras redes, claves presentes, nombre válido y no repetido; sin `--name` se usa el servidor), **muestra red, servidor y huella de la raíz y avisa de que se parará la instancia heredada y el túnel se cortará unos segundos**. Sin terminal y sin `--yes` se niega. Después: para y deshabilita la heredada (systemd `disable --now` / launchd `disable`+`bootout`) y ejecuta `cleanup`; **mueve** (no copia) claves, `bundle.bin`, `config.bin` y `state/` a `<raíz>/<uuid>/device/`; reescribe `agent.toml` con rutas nuevas, sockets en `<run>/<id8>/`, `resolver_owner = <id8>`, mismo puerto UDP, interfaz y `status_gid`; escribe `network.json` (`join_status = aprobada`); deja el respaldo `<raíz>/<uuid>/legacy-agent.toml.bak` (0600); borra el `agent.toml` heredado y arranca la red como cualquier otra (`network up`).
- **Si algo falla después de parar la heredada**, se devuelven los ficheros, se borra el directorio de red a medias y se reinicia la heredada; el error lo cuenta. Si la restauración misma falla, se conserva el directorio nuevo (con el respaldo) y el error lo dice. Repetirlo con la red ya importada da un error claro sin cambios.
- **La heredada no vuelve sola:** sin `agent.toml` heredado, `atenea-one-agent.service` no arranca (`ConditionPathExists=/etc/atenea-one/agent.toml`) y `one.atenea.agent` tampoco (`KeepAlive/PathState` sobre su `agent.toml`; además queda deshabilitada). El `.deb` solo reinicia en una actualización las unidades que estaban activas (`prerm` registra las activas; `postinst` arranca únicamente esas), y el `.pkg` solo recarga `one.atenea.agent` si `agent.toml` existe (`postinstall`); ninguno la resucita.
- **Un host que nunca migra** sigue funcionando igual.

### Reversión manual

Con la red ya importada (`<id>` = su UUID): `sudo atenea-one network down <id>`; `sudo atenea-one network leave` **no** (borraría las claves). En su lugar: mover `<raíz>/<id>/device/{noise.key,identity.key,bundle.bin,config.bin,state}` a las rutas de `legacy-agent.toml.bak`, copiar ese fichero a la ruta heredada con el modo original (0640 root:atenea-one en Linux), quitar el drop-in/plist de la red (`/etc/systemd/system/atenea-one-network@<id>.service.d` o `/Library/LaunchDaemons/one.atenea.network.<id8>.plist`), borrar `<raíz>/<id>` y arrancar la heredada (`systemctl enable --now atenea-one-agent` / `launchctl enable system/one.atenea.agent` + `bootstrap`). Hazlo con el equipo sin tráfico crítico.

### Herramientas que cambian de ruta

El socket de estado heredado `/var/run/atenea-one/status.sock` (macOS) o `/run/atenea-one/status.sock` (Linux) **deja de existir**; el nuevo es `<run>/<id8>/status.sock` (el `<id8>` son los 8 últimos hex del UUID). Hay que actualizar: los scripts de soak del propietario, `atenea-one status --socket …` y `ATENEA_STATUS_SOCKET` de la aplicación (que lee el estado de las redes por `network list --json`). Los sockets de control pasan igual a `<run>/<id8>/control.sock`; `journalctl -u atenea-one-agent` pasa a `journalctl -u atenea-one-network@<UUID>`; en macOS el registro pasa de `/var/log/atenea-one-agent.log` a `<raíz>/<uuid>/device/agent.log`.

## Aplicación de escritorio

La sección **Redes** de la aplicación (ADR-013 fase 4, [ADR-011 §2](../architecture/ADR-011-aplicacion-de-escritorio.md)) usa solo estos comandos: `list --json` y `inspect --json` sin privilegios, y `join`, `up`, `down` y `leave` con la autorización del sistema operativo (macOS: diálogo de administrador; Linux: `pkexec`) en cada operación. Unirse ejecuta `join … --yes --status-gid <grupo primario del usuario>` y a continuación `up`, en una sola autorización. El token de un código con token es visible un instante en la línea de órdenes de esa operación. Windows no está soportado. **La elevación real no se ha probado**; consulta los límites de ADR-013 §9.

## Administración delegada en la aplicación (ADR-026, fase 6)

Si un administrador concedió permisos al equipo, el detalle del **propio equipo** muestra «Administración»: la concesión y su alcance, el código de unión, los pendientes (aprobar comparando la huella completa), los dispositivos (revocar) y las políticas (crear y borrar entre dispositivos del alcance). **Las lecturas no piden autorización:** el agente consulta `/api/v1/device/admin/{grant,devices,policies}` cada 30 s (solo `GET` firmados; las dos últimas solo si la concesión incluye `read:devices` o `read:policies`) y las expone en `status.admin` del estado local; sin concesión es `null`, con un servidor anterior no aparece. Un cambio puede tardar hasta 30 s en verse.

**Cada escritura sí pide la autorización de administrador del sistema** y es una sola llamada a la CLI con argumentos validados (UUID, huella de 8 grupos de 4 hex, protocolo, puertos): `network join-code --network ID --ttl N --json`, `network approve HUELLA --network ID`, `network revoke ID --network ID --yes`, `network policy add --network ID --from ID --to ID --proto P [--ports R]` y `network policy remove ID --network ID --yes`. La página recibe del código de unión solo el código y su caducidad. **En Windows la aplicación no hace estas escrituras todavía:** se usa la CLI de arriba. El servicio vinculado pasa de 14 a **15 métodos** (`AdminApply`).

## Privilegios

La CLI **no se autoeleva** (opción A de ADR-013 §3.4): se ejecuta como root o con `sudo`; no invoca `sudo` ni `pkexec`. Sin permisos devuelve «permiso denegado: ejecuta con sudo». El token del código es visible en la línea de órdenes (historial, `ps`): para códigos con token se recomienda un historial desactivado.

## Límites y seguridad

- **Socket de estado.** El de una red unida sin `--status-gid` es solo de root, y su directorio de ejecución (`<run>/<id8>`) queda en 0700 (macOS) o 0750 de grupo `atenea-one` (Linux): `list` sin root muestra `desconocida` cuando no puede atravesar ese directorio o leer el socket, porque no sabe si el agente está en marcha. Un socket ausente, o que existe pero al que no se conecta nadie, se muestra como `detenida`. Un agente que acepta la conexión y no responde en 5 s, o la cierra sin responder (por ejemplo, con el equipo saturado), es `desconocida` con `detail` «el agente no respondió»: está en marcha, aunque no se sepa su estado.
- **Modo proceso:** solo en contenedores sin systemd o con `--backend process`; no vuelve tras reiniciar. Linux/systemd y macOS/launchd sí tienen servicio persistente por red.
- **Solapamiento.** El CIDR no viaja en el código: se detecta al llegar la primera configuración verificada, no en `join`. `NetConf::overlap_with_host`, antes de `configure_link`, rechaza con `network_overlap` y detalle si otra interfaz tiene una ruta **igual o más específica** que un prefijo de `network_prefixes` (mismo CIDR o `10.77.0.128/25` ajeno dentro de `10.77.0.0/24`). Una ruta más ancha (`10.0.0.0/8` de VPN/Docker/LAN) no es conflicto: gana la más específica. Ignora siempre las rutas host (/32 o /128) de las propias `tunnel_addrs`, aunque macOS las liste en `lo0`; otra Atenea con el mismo CIDR se detecta por su ruta de red. El dispositivo TUN creado al arrancar queda vacío si se rechaza. No se comprueban solapes entre rutas de pares ni subredes anunciadas. La colisión de dominios DNS se comprueba por separado en macOS (apartado anterior). Hay pruebas de parseo con fixtures sintéticos de formato real `netstat`/`ip -j route` y pruebas de extremo a extremo Linux; **no con dos redes reales en un Mac**.
- **Salida offline.** Solo `leave --offline` deja el registro remoto activo; requiere revocación administrativa posterior por huella. La salida normal revoca antes de destruir las claves (ADR-013 §11).
- **Consentimiento.** Una red hostil puede ofrecer rutas privadas y DNS para dominios concretos (ADR-007, nunca la ruta por defecto): compara nombre, servidor y **huella de la raíz por otro canal** antes de confirmar. El código no autentica (solo detecta erratas).
- En macOS la interfaz se nombra `atenea<N>` en `agent.toml` pero el sistema usa `utunN`; la comprobación contra el sistema es solo de metadatos. Sin probar en macOS.
- **Segunda red en el mismo servidor (probado en un piloto real, 2026-11).** Requisitos que `join` no cubre:
  - **Ancla en el coordinator.** Cada red tiene su propia raíz y el coordinator solo acepta anuncios de las raíces listadas en `anchors` de su `coordinator.toml` (hex de `root.pub`). Sin la de la red nueva responde `403 invalid_config`, el agente informa `acceso denegado` y los pares quedan sin candidatos, sin handshake y sin relay. Añadirla a la **fuente** que Ansible copia (`atenea_config_source/config/coordinator.toml`), no solo al servidor: `site.yml` y `upgrade.yml` sobrescriben ese fichero. Después, reiniciar solo el contenedor del coordinator.
  - **Sección `[coordinator]` en el `agent.toml` de cada dispositivo.** Hasta v0.1.7 `network join` solo escribía `[sync]`; con `--stun-host` (y `--relay-ca` si el relay usa una CA propia) ya escribe `[coordinator]` (ver arriba). Sin ella no hay rendezvous ni relay: el estado muestra `coordinator: null`. En un `agent.toml` ya existente se sigue añadiendo a mano, con copia previa del fichero, y se reinicia solo esa red (`down` y `up`).
  - El paquete exige la glibc de Debian 13 (probado: Debian 12 falla con `GLIBC_2.39 not found`).
  - **Camino directo con el agente detrás del NAT de un anfitrión.** Si el agente está en un contenedor o VM cuya salida hace SNAT el anfitrión (caso típico de Proxmox), el par **puede** quedarse en `relay-udp` aunque el NAT sea `independent`. Observado en un piloto real: con el puerto UDP del agente conservado por el SNAT del anfitrión, los paquetes del otro extremo llegaron al puerto UDP del anfitrión, nadie los reenviaba y su entrada de `conntrack` (`[UNREPLIED]`) chocaba con la salida SNAT del agente. Se resolvió con un reenvío estático del puerto UDP del agente en el anfitrión (`dnat` de ese puerto al contenedor, en una tabla de `nftables` propia y cargada al arrancar): de `relay-udp` (~200 ms) a `direct` (~30 ms). Abre ese puerto UDP a Internet hacia el agente. **No es universal:** en un segundo caso, otro agente detrás del mismo anfitrión (cuyo puerto el SNAT **no conservó**, porque el 51820 ya lo usaba otro contenedor) y un par detrás de un NAT doméstico con mapeo independiente formaron `direct` por hole punching **sin** ningún reenvío. Conclusión práctica: comprobar el camino tras el `join` y añadir el reenvío solo si el par no pasa a `direct`.

## Laboratorio `two-networks`

```sh
tests/network-lab/run-two-networks.sh   # requiere Docker y la imagen atenea-one-lab ya construida
```

Control plane real, PostgreSQL 17, Dex y un cliente unido con `atenea-one network join` a dos redes (A con código de token, B con código de solicitud aprobado comparando la huella) más un peer por red, y una tercera red de CIDR solapado. Comprueba: claves distintas, interfaz/puerto/sockets propios, ping en ambas, aislamiento (ni el cliente ni los pares cruzan A↔B, con captura), `leave` de A sin pérdida en B ni cambios en sus ficheros y recursos, revocación de B sin afectar a A, código manipulado rechazado sin tocar disco y red solapada en `conflicto`. Detalles y límites en `tests/network-lab/README.md`. Usa contenedores privilegiados; no ejecutarlo en una máquina con cargas de producción.

El ensayo de servicios Linux se ejecuta con `ATENEA_ONE_PACKAGING_IMAGE=atenea-one-infra:local ATENEA_ONE_PACKAGING_NO_DNS=1 tests/packaging/run.sh`: systemd PID 1, instalación/actualización/retirada del `.deb`, legacy más dos redes, TCP real, habilitación y `daemon-reexec`, conservando claves tras remove/purge. Se reutiliza una imagen existente sin red ni descargas. **No se ejercita DNS dividido con systemd-resolved ni shellcheck en este modo**; el ensayo completo por defecto sigue requiriendo la imagen de `tests/packaging/Dockerfile`, reservada a CI o preaprovisionamiento autorizado.

El mismo ensayo termina migrando la heredada (`tests/packaging/migrate-legacy.sh`, con systemd y dpkg reales): comprueba la negativa sin `--yes`, la validación previa sin parar nada, que la red queda conectada por `atenea-one-network@<UUID>` (tráfico firmado, mismo puerto e interfaz), que la unidad heredada queda inactiva, deshabilitada y sin `agent.toml`, que no vuelve con `systemctl start`, `daemon-reexec` ni una actualización del `.deb`, la idempotencia y que remove/purge conservan las claves migradas. No ejerce el camino de restauración con systemd (solo las pruebas unitarias, en modo proceso) ni macOS.

## Fuzzing del código

`JoinCode::decode` tiene el objetivo `join_code_parse` con semillas del vector fijo y entradas truncadas o alteradas (`fuzz/README.md`).

