# Cliente macOS (fase 8)

macOS es **solo cliente**: consume rutas aprobadas y DNS dividido; rechaza `advertise_routes` y no instala pf, SNAT ni forwarding. La política y el protocolo son los mismos que Linux. Requiere macOS, herramientas nativas (`ifconfig`, `route`, `netstat`) y root para abrir utun/configurar red. No usa NetworkExtension ni extensiones de kernel externas.

Para estar en varias redes a la vez y unirse con un código (`atenea-one network join`), véase [Varias redes con la CLI](redes-multiples-cli.md).

Desde ADR-013 fase 3, `sudo atenea-one network up <UUID>` genera un LaunchDaemon `one.atenea.network.<id8>` (root:wheel 0644); `down` lo deshabilita y para, y `leave` además lo retira y borra la identidad local. La etiqueta `one.atenea.agent` y su configuración heredada no se convierten ni se reutilizan. Cada instancia limpia únicamente sus resolutores marcados; los antiguos pertenecen solo a la heredada. La desinstalación conserva claves y directorios de red. La aceptación de multiinstancia (instancia heredada + dos redes) pasó en la CI de macOS en un runner desechable: **no ejecutar esos scripts en el Mac del piloto**. Más detalles en [servicios por red](redes-multiples-cli.md#servicios-por-red-y-compatibilidad).

## Construcción sin instalar

```sh
cargo build --release -p atenea-one-agent -p atenea-one-cli --bins
packaging/macos/build-pkg.sh
pkgutil --payload-files target/macos-package/atenea-cli-*.pkg
```

El script usa `pkgbuild --root` y `productbuild`, un directorio temporal y la salida `target/macos-package` (ignorada por git). **No instala ni ejecuta el servicio**, no usa sudo y no modifica la red. El paquete contiene CLI, agente, plist, lanzador y desinstalador, no claves ni configuraciones. Es específico de la arquitectura del binario compilado (arm64 o x86_64), no universal.

**Instalador único con la aplicación (ADR-022).** El release publica además `atenea-one-<v>-macos-<arq>.pkg`, que contiene este mismo paquete del cliente (con su `postinstall`) y `Atenea One.app` en `/Applications` como propiedad de root. Se construye con `packaging/macos/build-suite-pkg.sh CLIENTE.pkg APP|DMG VERSION SALIDA` y se comprueba con `check-suite-pkg.sh`; se instala igual que el del cliente (`sudo installer -pkg atenea-one-*-macos-*.pkg -target /`). Sin firma ni notarización, y **sin comprobar su instalación en un Mac real**.

El `.pkg` no está firmado ni notarizado. La distribución fuera de pruebas requiere Apple Developer ID Application para firmar ejecutables y Developer ID Installer para el paquete, hardened runtime según el proceso de firma elegido, envío con `xcrun notarytool submit --wait`, `xcrun stapler staple` y validación con Gatekeeper. La cuenta, certificados, perfiles y política de distribución son **decisión pendiente del responsable**; no se simulan ni se incluyen credenciales en CI. No se debe eludir Gatekeeper como estrategia de distribución.

## Verificar la descarga

El `.pkg` que se descarga de GitHub Releases (`atenea-one-<v>-macos-<arq>.pkg`) debe comprobarse **antes** de instalarlo: hasta la `0.1.29`, `SHA256SUMS` no va firmado, así que no prueba procedencia (quien sustituya el `.pkg` en el release sustituye también ese fichero); las versiones posteriores añaden `SHA256SUMS.sig`, que `--published` comprueba si se descarga junto a él. El instalador no lleva firma de Apple. La comprobación válida es la del manifiesto firmado (Ed25519), con `scripts/release/` del repositorio (el del tag del release, si ya incluye `--published`), en un directorio que contenga solo lo descargado (el `.pkg`, `release-manifest.json` y `release-manifest.json.sig`):

```sh
bash scripts/release/verify.sh --published DESCARGAS /ruta/confiable/release.pub COMMIT_DEL_TAG VERSION
sudo installer -pkg DESCARGAS/atenea-one-*-macos-*.pkg -target /
```

La clave pública del responsable, el commit del tag y la versión se obtienen por un canal independiente del release; la clave que viaja junto al instalador no es confianza. La verificación pasa solo si la firma es válida, el commit y la versión coinciden y cada fichero descargado figura en el manifiesto con su tamaño y SHA-256; un fichero alterado o ajeno la hace fallar. Requiere Python 3.11 o posterior y OpenSSL 3 con Ed25519. Detalle y límites: [release.md](release.md#verificar-un-release-publicado).

## Instalación y configuración (administrador, máquina de pruebas)

Estos comandos **sí cambian el host**. No ejecutarlos para comprobar únicamente la construcción:

```sh
sudo installer -pkg target/macos-package/atenea-cli-*.pkg -target /
```

Sin `/Library/Application Support/Atenea One/agent.toml`, el postinstall no registra ni arranca el demonio. `RunAtLoad` es falso; `KeepAlive/PathState` solo mantiene el servicio cuando existe ese fichero. El lanzador vuelve a comprobarlo, crea `/var/run/atenea-one` (0700 root:wheel, o 0750 root:`status_gid` si la configuración define `status_gid`; ver más abajo) y limpia resolutores propios antes de ejecutar el agente. El plist ejecuta como root:wheel y conserva stdout/stderr en `/var/log/atenea-one-agent.log` (administrar rotación de logs con las herramientas del sistema). No sustituye una configuración firmada por valores de ejemplo.

Los ejecutables se instalan en `/Library/Atenea One/bin` (root:wheel 0755; `/etc/paths.d/atenea-one` lo añade al `PATH` de las shells nuevas), nunca bajo `/usr/local`: ahí el directorio puede pertenecer al usuario administrador (Homebrew en Intel) y quien pueda escribirlo sustituiría un binario que launchd ejecuta como root. El lanzador exige además, antes de ejecutar, que `/Library`, `/Library/Atenea One`, `bin` y los dos ficheros pertenezcan a root y no sean escribibles por grupo ni otros (si no, termina con error y no arranca el agente). Una instalación anterior en `/usr/local/bin` no se limpia sola: eliminar `atenea`, `atenea-one-agent`, `atenea-uninstall.sh` y `/usr/local/libexec/atenea-launchd.sh` a mano tras actualizar.

Crear las claves con `atenea-one device-init` en un directorio privado y obtener una configuración firmada vigente del administrador de red. Un TOML local orientativo (sustituir identificadores/ancla por los emitidos):

```toml
interface = "utun"
listen = "0.0.0.0:51820"
ipc_socket = "/var/run/atenea-one/control.sock"
noise_key_file = "/Library/Application Support/Atenea One/device/noise.key"
identity_key_file = "/Library/Application Support/Atenea One/device/identity.key"
config_file = "/Library/Application Support/Atenea One/config.bin"
state_dir = "/Library/Application Support/Atenea One/state"
network_id = "77777777777777777777777777777777"
device_id = "22222222222222222222222222222222"
trust_anchor = "1111111111111111111111111111111111111111111111111111111111111111"
```

`utun` pide al kernel un índice libre; `utunN` solicita ese índice concreto y falla si está ocupado. El nombre real se utiliza para rutas, MTU y exclusión de candidatos. No usar `atenea0` en macOS. Las rutas de ficheros son ejemplos del paquete, no valores predeterminados nuevos del programa. Claves y TOML deben ser 0600 root; el directorio de configuración, 0711 root:wheel (atravesable, no listable: `atenea-one network list` y la aplicación leen sin root `networks/<uuid>/network.json`, que no contiene secretos; antes de v0.1.3 era 0700 y `list` sin root fallaba con «permiso denegado»). En Linux `/var/lib/atenea` es 0711 root:atenea por la misma razón (hasta la `0.1.25` era 0700 y `list` solo funcionaba como root); la aplicación sigue sin probarse en Linux.

Tras colocar configuración y claves:

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/one.atenea.agent.plist
sudo atenea-one status --socket /var/run/atenea-one/control.sock
```

Para consultar estado sin root, configurar `status_socket` y el GID numérico `status_gid` de un grupo local autorizado: **el lanzador del servicio crea entonces `/var/run/atenea-one` como 0750 root:grupo** para que ese grupo pueda atravesarlo (sin `status_gid`, o con un valor no numérico, queda 0700 root:wheel; el agente nunca cambia los permisos del directorio y rechaza uno escribible por grupo u otros). Antes de este cambio el lanzador lo dejaba siempre en 0700 y había que modificarlo a mano; el efecto (estado sin root inaccesible bajo `launchd`) se dedujo al leer el lanzador y el código del agente, no se llegó a observar. **Observado después (2026-10-27) en un Mac real, con el servicio bajo `launchd`:** con `status_gid = 20` el estado se lee sin `sudo`. El análisis de `status_gid` con valores válidos y no válidos se comprobó aparte. **No está comprobado** con el paquete `.pkg` ni tras reiniciar el Mac. El socket de control sigue en 0600 y valida la identidad Unix del par; el de estado es 0660 y no acepta órdenes de control. No conceder lectura de claves al grupo. El backend reutiliza `peer_cred`, chown y persistencia privada Unix (0600 y fsync); no añade código unsafe al agente.

**Migración al modelo de redes (ADR-013 §10).** La instancia heredada de esta sección se puede importar como una red más con `sudo atenea-one network migrate-legacy` (ver [redes múltiples](redes-multiples-cli.md#migrar-la-instalación-heredada-adr-013-10)). Tras migrar no existe `/Library/Application Support/Atenea One/agent.toml`: `one.atenea.agent` queda deshabilitada, su `KeepAlive/PathState` no la relanza y `postinstall` solo la recarga si ese fichero existe. El socket `/var/run/atenea-one/status.sock` pasa a `/var/run/atenea-one/<id8>/status.sock`. **No comprobado en un Mac real** (solo pruebas unitarias y el ensayo Linux).

## Red y limpieza

Las direcciones se aplican con `ifconfig`, MTU firmada y alias IPv4/IPv6; IPv6 usa `inet6 -dad` (flag nativo documentado en `ifconfig(8)`) antes de añadir el alias con `prefixlen`. utun es punto a punto: se añade explícitamente la ruta IPv4 del prefijo del túnel, sin inventar gateway. Las rutas de subred usan `route -n add/delete -inet|-inet6 -net PREFIJO -interface utunN`. `netstat -rn -f inet|inet6` alimenta la política común de conflictos; las direcciones candidatas se extraen de `ifconfig` sin libc/getifaddrs, excluyendo utun, loopback, link-local y direcciones tentativas/deprecated/duplicadas. Los fixtures de pruebas son sintéticos, con direcciones de documentación, sin inventario del propietario.

El DNS se escribe exclusivamente en `/etc/resolver/<dominio>` con `nameserver IP`. No modifica DNS global, `/etc/resolv.conf` ni la ruta predeterminada. Rechaza dominio vacío, raíz `.` y nombres que no sean etiquetas DNS; nunca sobrescribe un resolutor ajeno. La primera línea `# Atenea One: resolver administrado` identifica los únicos ficheros que puede retirar. Hay una instancia de sistema de Atenea: la limpieza abarca sus resolutores propios, aunque cambie el índice utun tras una caída. Los cambios de rutas/direcciones se retiran al cerrar el descriptor; los resolutores se limpian al parar, arrancar y ejecutar:

```sh
sudo atenea-one-agent cleanup --config '/Library/Application Support/Atenea One/agent.toml'
```

`cleanup` puede ejecutarse después de SIGKILL. No destruye interfaces ajenas. Para parar sin que KeepAlive lo reinicie, usar `launchctl bootout system/one.atenea.agent`; una orden `atenea-one down` aislada permite el reinicio de launchd mientras siga existiendo la configuración.

**Prioridad del servicio.** Hasta la 0.1.34 el plist de cada red llevaba `ProcessType = Background`, con el que macOS frena el agente si el equipo va cargado. Desde [ADR-030](../architecture/ADR-030-cambio-de-red-y-despertar.md) no lo lleva, y el `.pkg` quita ese valor (y solo ese) de los plists de red ya instalados antes de recargar el servicio (`normal_priority`; prueba sin privilegios en `tests/macos/test_plist_priority.py`). **Sin comprobar** con el `.pkg` real instalado sobre un Mac con redes unidas.

**Residual tras una caída sin limpieza** (SIGKILL, pánico, corte de energía): `/etc/resolver/<dominio>` es global del sistema, no se retira con la utun, y sigue apuntando a IPs del túnel hasta que launchd relanza el lanzador (`ThrottleInterval` de 10 s mientras exista `agent.toml`), que ejecuta `cleanup` antes de `run`. En ese intervalo, en una red no confiable, las consultas de esos dominios pueden salir por el adaptador físico. Si el agente no se relanza (configuración retirada, `bootout`, ruta del lanzador rechazada), ejecutar `cleanup` a mano. Un fichero ajeno o no UTF-8 en `/etc/resolver` no impide la limpieza: solo se retiran los que comienzan por la marca de Atenea y se leen únicamente esos primeros bytes.

## Aplicación de escritorio

`apps/desktop` (Wails v3 en Go, ADR-019) pone el casco en la barra de menús con un punto de color y abre una ventana con el estado. Los paquetes (DMG con `Atenea One.app`, sin notarizar) y sus avisos de primer arranque están en [instalacion-escritorio.md](instalacion-escritorio.md). **Solo lee** el socket de estado (`/var/run/atenea-one/status.sock`, o el de `ATENEA_STATUS_SOCKET`) y no necesita `sudo`. Se construye sin instalar nada en el sistema: primero el frontend (`pnpm install --frozen-lockfile && pnpm --filter @atenea-one/desktop run build`, que genera `apps/desktop/build/client`) y después `cd apps/desktop && go build -trimpath -o atenea-one-desktop .`, porque el binario embebe esos ficheros al compilar.

- **Punto de color:** verde (todos los pares en directo), naranja (error de sincronización o de coordinator, o algún par por relay o sin camino), rojo (sin lease o error de configuración), gris (agente parado o sin acceso al socket). El menú de la bandeja solo tiene «Abrir Atenea One» y «Salir»: el resumen del estado lo da el punto de color y su descripción (al pasar el ratón), y conectar, desconectar o copiar la IP de una red se hace en la ventana. Cerrar la ventana la oculta; la aplicación sigue en la bandeja. **Avisos del sistema** (activables en la ventana; por defecto activados): pérdida y recuperación de la conexión, un par que lleva un minuto por relay tras haber estado directo y certificado de la red a 14 días o menos de caducar, a lo sumo uno al día. Se muestran con `osascript`; que el aviso se vea depende de los permisos de notificaciones del sistema, y esa comprobación visual no se ha hecho.
- **Ventana (tres paneles):** barra lateral (Dispositivos, Diagnóstico), lista con buscador (por nombre, IP o clave) en «Local» (este equipo), «Servidor» (el control plane, coordinator y relay al que está conectado el agente, con su estado y sus asignaciones de relay; solo si hay sincronización configurada) y «Pares», y el detalle del elegido: direcciones IPv4/IPv6 del túnel, camino en uso y alternativos listos, bytes recibidos y enviados con su tasa, última sesión, dirección remota y clave pública copiable. «Este dispositivo» añade lease, NAT, control plane, coordinator y relays. Diagnóstico enseña errores, asignaciones y descartes del relay y todos los contadores.
- **Sin interruptor de conexión:** conectar o desconectar exige el socket de control, que es de root; la aplicación es de solo lectura (ADR-011). `Atenea One --open` abre la ventana al arrancar.
- **Nombres (ADR-012):** cada dispositivo se enseña con el nombre que tiene en su sistema (en macOS, el «Nombre» de Ajustes del Sistema). Lo informa el propio agente, lo guarda el control plane y lo reparten a los pares el endpoint `GET /api/v1/device/peers` y el estado del agente (`peers[].name`, `hostname`). **No va en la configuración firmada**: es un dato solo de visualización, nunca se usa para identificar, autorizar ni enrutar. Orden de prioridad: alias local de la aplicación (se guarda en el webview, solo en ese equipo) > nombre de la red (el del sistema o el fijado por un administrador en el panel) > IP del túnel > clave abreviada. Un nombre fijado a mano en el panel deja de seguir al del sistema. Requiere el control plane y el agente de esta versión; con un agente anterior solo se ve la clave abreviada.
- **Latencia:** el agente mide RTT por relay, no por directo; en directo sale vacía.
- **Verificado:** compilación, pruebas y clippy; lectura de un agente real y ventana con tráfico en vivo. **Sin verificar:** el menú de la bandeja con clic, varios monitores, macOS anterior a 27, Windows y Linux en ejecución. Sin firma ni notarización (Gatekeeper pedirá permiso en otro Mac) y no arranca con la sesión.

## Actualizar el `.pkg` con redes unidas

Instalar un `.pkg` nuevo reinicia los servicios de las redes que estaban activas (los túneles se cortan unos segundos) y no
conecta las detenidas. **Problema conocido de la 0.1.13:** su `postinstall` fijaba `/var/run/atenea` a `0700` aunque ya existiera,
y con eso un usuario sin privilegios dejaba de poder leer los sockets de estado: `atenea-one network list` y la aplicación
enseñaban todas las redes como «detenida» aunque los agentes y los túneles siguieran en marcha. Si ocurre, se arregla con
`sudo chmod 0755 /var/run/atenea` (o reiniciando el Mac). **Desde la versión que lleva el arreglo** el instalador solo crea ese
directorio si falta y nunca baja los permisos de uno existente (`ensure_run_dir` en `atenea-network.sh`), y **repara el
estado que dejó la 0.1.13**: sube de `0700` a `0755` únicamente si el directorio es de root, no hay instalación heredada (`agent.toml`;
su lanzador es quien fija `0700` o `0750` a propósito) y existe al menos una red por instancia (`repair_run_dir`; pruebas:
`tests/macos/test_run_dir.py`). No toca `0750` (`status_gid`) ni ningún otro modo. **Comprobado en un Mac real** (2026-11-04): con
`/var/run/atenea` forzado a `0700`, las tres redes reales por instancia y sin `agent.toml`, `ensure_run_dir` lo dejó en `0700` y
`repair_run_dir` lo subió a `0755`. **Comprobado también con el `.pkg` único publicado de la v0.1.15** sobre ese mismo estado (`0700` con las tres redes reales): el instalador lo dejó en `0755` y las redes pasaron de `detenida` a `conectada` sin intervención. **Sin comprobar:** el caso con una instalación heredada activa; la prueba privilegiada de CI (`tests/macos/run.sh`) ejecuta el `postinstall` completo, pero con un servicio heredado activo, y este recorre otro camino.

## Cambio de nombre desde 0.1.45 (ADR-042)

Instalar esta versión sobre la `0.1.45` o anterior lo traslada todo sin intervención. El `postinstall` comprueba primero que no haya estado a la vez en `/Library/Application Support/Atenea` y en `/Library/Application Support/Atenea One` (si lo hay, falla con un mensaje que nombra las dos rutas y no toca nada); después descarga los servicios de red cargados y el heredado y ejecuta `migrate-names`, que

- mueve el estado a `/Library/Application Support/Atenea One` y deja la ruta antigua como enlace;
- reescribe en cada `agent.toml` de ese directorio las rutas de estado y de sockets (`/var/run/atenea` pasa a `/var/run/atenea-one`);
- reescribe los plists `one.atenea.network.<id8>` (lanzador, raíz y registro); las etiquetas launchd y el recibo `one.atenea.client` no cambian;
- borra los binarios de `/Library/Atenea/bin` y `/etc/paths.d/atenea`, y deja `/Library/Atenea` como enlace a `/Library/Atenea One`.

Luego vuelve a cargar las redes que estaban cargadas y la heredada si tiene `agent.toml`; una red detenida sigue detenida. Los lanzadores crean `/var/run/atenea` como enlace a `/var/run/atenea-one` (se vacía al reiniciar), así que `atenea-one status --socket /var/run/atenea/<id8>/status.sock` sigue funcionando. Los `agent.toml` de redes unidas con `--root` fuera de ese directorio no se reescriben y siguen funcionando por ese enlace. Repetir la instalación es seguro, también tras un corte a medias. **No hay vuelta automática a la 0.1.45 en macOS**: su lanzador rechaza las rutas con enlaces. **Sin comprobar en un Mac real**: lo prueba la aceptación de CI (`tests/macos/smoke.py`, con un estado 0.1.45 sintético) y `tests/macos/test_migrate_names.py`.

## Desinstalación

```sh
sudo '/Library/Atenea One/bin/atenea-uninstall.sh'
```

Descarga launchd, limpia resolutores propios, elimina binarios/plist/sockets y olvida el recibo `one.atenea.client`. **Conserva claves, configuración, estado antirrollback y logs** deliberadamente. El administrador puede eliminarlos manualmente solo cuando retire la identidad del dispositivo; no se borran secretos ni el estado por una actualización o una desinstalación accidental.

## Evidencia y límites

El job `macos` (solo cuando se lanza la CI a mano; véase [CI](ci.md)) ejecuta fmt, clippy (`-D warnings`), tests de túnel/agente/CLI y check del workspace sin privilegios; construye/lista el paquete sin instalarlo. `tests/macos/run.sh` exige root y `GITHUB_ACTIONS=true` y solo se destina a una VM desechable: emite claves/configuraciones v1/v2 al momento, abre la utun real, comprueba IPv4/IPv6, MTU, rutas de subred y ruta por defecto intacta, resolutor dividido, permisos 0600/0660, rechazo de otro usuario, ecos reales con `atenea-one-testpeer`, parada y SIGKILL seguido de cleanup y limpieza de arranque.

El supervisor acota cada orden externa (10 s por defecto), cada lectura IPC (3 s), el proceso del par (100 s), cada ejecución del agente (240 s) y la aceptación completa (alarma de 540 s y watchdog externo de 600 s). `ping` usa salida numérica; IPv4 añade `-t 3` además de `-W`, que en Darwin no es un deadline global. No se ejecuta código Python entre fork y exec para cambiar de usuario. Cada fase se escribe inmediatamente a stderr y `trap EXIT` vuelca ambos logs, `ifconfig`, `netstat -rn` y el contenido de `/etc/resolver`, mata los grupos de procesos y ejecuta cleanup con plazo; no depende del `finally` de la prueba. El paso de CI tiene límite de 12 minutos y el job de 20.

Las regresiones del supervisor se ejecutan sin privilegios con `python3 -m unittest discover -s tests/macos -p 'test_*.py'`; usan procesos simulados y temporales, sin red. La ejecución CI 40146048454 confirmó compilación, clippy, pruebas y construcción/listado del paquete; la aceptación privilegiada quedó bloqueada tras la última emisión registrada y se canceló. Aquel script no registraba fases ni acotaba todas las órdenes y la limpieza, por lo que ese último mensaje no identifica por sí solo dónde se bloqueó; el siguiente runner debe aportar el diagnóstico y confirmar conectividad, no solo ausencia de bloqueo.

La ejecución 40148518370 alcanzó utun, direcciones y aplicación de v1, y localizó el timeout en `/usr/bin/python3` ejecutado como nobody para probar permisos. **No alcanzó los pings ni v2**: el checkpoint «IPv4 en utun» comprueba asignación de dirección, no conectividad. La prueba usa ahora el binario Rust `atenea-one-ipc-probe` (del paquete de laboratorio `atenea-one-testpeer`): un rechazo solo cuenta si `connect` devuelve `PermissionDenied`, nunca por ENOENT, fallo de ejecución o timeout. Un socket público de control positivo comprueba primero que nobody ejecuta el mismo binario y atraviesa todos los directorios; luego se comprueba que root sí conecta al control y nobody no. El temporal reside bajo `/private/tmp`, no bajo un TMPDIR de root potencialmente inaccesible. El binario de sonda no se distribuye en el paquete del cliente.

Los logs se vuelcan completos a stderr con delimitadores y tamaño, quitando ANSI; se solicita además salida sin colores a los procesos. Ante una excepción se vuelcan **antes** de terminar agente/par y trap vuelve a hacerlo como respaldo. Los ecos imprimen su salida, código y confirmación explícita de IPv4/IPv6 para no confundir una interfaz configurada con tráfico verificado.

La ejecución 40149724549 confirmó la sonda IPC, aplicación de v2 y rutas IPv4/IPv6 por utun, además de crear el resolutor dividido; falló antes de los pings en la comprobación auxiliar `route -n get fd88::1` (`bad address`, exit 68), no al añadir la ruta. La aceptación comprueba ahora **el prefijo exacto y su columna Netif** en `netstat -rn -f inet|inet6`: normaliza abreviaturas Darwin como `10.88/24`, exige la bandera de ruta activa `U` y la interfaz esperada, y rechaza rutas ausentes o ambiguas. Una ruta predeterminada, más amplia o de host no sustituye al prefijo aprobado. El mismo criterio se usa para ambas familias; no depende de resolver un gateway.

Escribir el job **no prueba su resultado**: la aceptación privilegiada queda pendiente del push y del resultado del runner. No se ejecuta en el Mac del propietario. También quedan pendientes instalación real del paquete, ciclo de vida real de launchd, firma/notarización y matriz de interoperabilidad Linux↔macOS↔Windows en máquinas del responsable (incluidos suspensión/reanudación, cambios de Wi-Fi y relays).
