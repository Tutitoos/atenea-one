# Infraestructura reproducible — fase 9

## Alcance y topología

ADR-009 propone un nodo principal IPv4+IPv6 con HAProxy L4, Caddy, PostgreSQL,
Dex, control plane, coordinator, relay y STUN, y un relay secundario en **otro
proveedor**. El principal no tiene failover automático: coordinator es efímero;
el control plane y la BD se recuperan desde copia. Los túneles establecidos
persisten solo mientras su configuración conserve el lease 300 s + tolerancia
30 s (ADR-002). La raíz privada nunca se instala en servidores (ADR-005).

Los ejemplos públicos usan `panel.example.test`, `relay.example.test`,
`relay2.example.test`, `192.0.2.0/24` y `2001:db8::/32`. No son destinos reales.
La elección y contratación del proveedor pertenece al responsable: ningún módulo
entregado contrata servidores ni este procedimiento autoriza despliegues reales.

**Nombres de las variables (ADR-042).** Las variables de entorno se llaman `ATENEA_ONE_*`. En la versión de transición
los nombres anteriores `ATENEA_*` siguen valiendo: si falta la nueva se usa la antigua y el servicio registra un aviso
que la nombra; con las dos, gana la nueva. Compose y Ansible pasan a los contenedores los dos nombres, para que un
retroceso a la imagen anterior siga configurado. La versión de retirada deja de leer los antiguos: antes de instalarla,
revisar que no quede ningún aviso.

Las mediciones de infraestructura publicadas abajo son anteriores al cutover wire-v2/relay-v2. El ejemplo y los fixtures actuales incluyen `relay_id` persistente; su nueva ejecución y la negociación ALPN `/2` quedan sin comprobar durante este cambio.

## Orden de instalación

1. Elegir proveedor principal y otro para el secundario; Debian 13, SSH por clave,
   consola de recuperación y reloj sincronizado. Confirmar IPv4 e IPv6.
2. Revisar el plan Tofu local. Adaptar explícitamente los módulos al proveedor
   autorizado; crear los registros A/AAAA para panel, relay y relay2. No publicar
   AAAA sin ruta IPv6 operativa. Esperar propagación antes de solicitar TLS.
3. Construir/verificar el release y su manifiesto firmado. Anotar referencias
   `repositorio@sha256:...`; no usar tags ni `build:` en despliegue.
4. Preparar los secretos y configuración según el Compose de
   `deploy/compose/prod/compose.yaml` y su bootstrap de laboratorio. En producción
   usar certificados confiables y un OIDC real, no contraseñas de laboratorio.
5. Copiar `infra/ansible/inventory.example.yml` a un inventario privado excluido
   (`inventory.yml`); definir claves públicas SSH y redes administrativas. Validar
   la huella SSH fuera de banda y poblar `known_hosts`: no se desactiva su comprobación.
6. Ejecutar `site.yml` desde `infra/ansible/` con `-i inventory.yml`, primero con
   acceso por consola disponible. La clave administrativa se instala **antes**
   de prohibir root/contraseña; el usuario administrativo tiene sudo por clave.
7. Ejecutar `relay.yml` sobre el segundo nodo, configurar el coordinator principal
   con ambos endpoints y sus `relay_id` distintos en `ATENEA_ONE_COORD_RELAYS` y comprobar conmutación desde fuera.
8. **Observabilidad: opcional, no se aplica por defecto.** `site.yml` no arranca
   Prometheus, Loki, Alloy ni Grafana: solo incluye el rol `observability_agent`,
   que no hace nada salvo que el operador defina el hook `observability_agent_tasks`
   con una ruta de tareas revisada por él. El overlay
   `deploy/compose/prod/observability.yaml` se activa a mano añadiéndolo con `-f`
   al Compose base. Solo se validó con `docker compose config`; su arranque real
   **no se ha ensayado**.
   Habilitar y ensayar las copias antes de una actualización.

El controlador Ansible también se ejecuta en contenedor: construir
`docker build -t atenea-one-infra-tools tests/infra`, montar el repo, inventario,
`known_hosts`, clave SSH y clave age como ficheros privados de solo lectura, y
establecer `SOPS_AGE_KEY_FILE` a su ruta **dentro del contenedor**. No montar el
socket Docker del Mac. Las herramientas instaladas en nodos son paquetes Debian;
no se instala nada en el anfitrión de administración.

### Variables del despliegue

- `atenea_one_compose_source`: directorio completo de `deploy/compose/prod`; el rol lo
  copia a `atenea_one_stack_dir` (predeterminado `/opt/atenea-one`) sin modificar el origen.
- `atenea_one_config_source`: directorio **público** que contiene `config/` y `certs/`;
  en el principal: `coordinator.toml`, `relay.toml`, `certs/relay.pem`.
- `atenea_one_env`: mapa no secreto para `.env`: `ATENEA_ONE_RUNTIME_DIR` igual a
  `atenea_one_stack_dir`, `PANEL_HOST`, `RELAY_HOST` y `CADDY_TLS` (correo ACME en producción).
  `PANEL_HOST` debe ser el host con el que se abre el panel: el compose lo usa como
  `ATENEA_ONE_CP_PUBLIC_URL=https://PANEL_HOST`; el WebSocket de eventos y las escrituras del panel
  con cookie rechazan (`403 invalid_origin`, con aviso en el registro del control plane)
  cualquier otro origen; el síntoma en el panel es «Desconectado» permanente y formularios que fallan.
- `atenea_one_stack_images`: mapa **completo servicio → referencia inmutable**:
  `haproxy`, `caddy`, `postgres`, `dex`, `control-plane`, `coordinator`, `relay`.
  El secundario recibe únicamente `relay` y `stun`. Se genera
  `compose.override.yaml`; `.env` recibe las referencias requeridas por Compose.
  Un release usa `repositorio@sha256:...`; el laboratorio admite IDs locales
  `sha256:...` obtenidos con `docker image inspect`, como `tests/stack/upgrade.sh`.
  No hay modo dry-run. Las imágenes deben estar precargadas en el nodo;
  `pull_policy: never` impide descargas implícitas y falla si falta una imagen.

SOPS descifra en memoria del controlador (`no_log`); cada secreto se copia a
`secrets/` con modo **0400**, uid/gid 65532 salvo los secretos PostgreSQL
`postgres-password` y `postgres-init.sql` (999). Directorios privados 0700,
`.env` 0600. El fichero cifrado y la identidad age no se copian al nodo. No usar
`--diff` ni depuración de Ansible con material real. El esquema no acepta nombres
con barras ni nombres que incluyan `root`; sigue siendo responsabilidad del
operador no disfrazar una raíz como otro secreto.
La configuración y los certificados **públicos** se instalan 0644 y sus
directorios 0755: no se preserva el umask privado del controlador. Un certificado
`relay.pem` 0600 de root provoca un fallo de arranque bajo UID 65532 aunque la
clave privada tenga dueño/modo correctos; la clave permanece exclusivamente en
`secrets/relay.key` 0400.

### Relay secundario

`relay_node` consume `infra/ansible/relay-compose/compose.yaml`: únicamente `relay`
y `stun`, sin PostgreSQL, Dex ni claves privadas de firma de configuración o tokens.
`stun` ejecuta el binario coordinator con anclas **públicas**, sin
`relay_signing_key_file`, sin relays y HTTP en loopback del contenedor; no es un
segundo coordinator público. Se publican UDP 3478 y 3479 (los dos puertos STUN,
necesarios para distinguir el mapeo independiente del dependiente). El servicio relay sirve TLS directamente en TCP 443,
`proxy_protocol=false`, UDP 443. No necesita HAProxy ni Caddy.

Preparar `config/stun.toml`, `config/relay.toml` a partir de los `.example`,
`certs/relay.pem` y un SOPS separado cuyo único secreto sea `files.relay.key`.
Generar una sola vez por relay un identificador de 16 bytes con RNG del SO,
codificarlo en 32 hex minúsculos no cero y conservarlo como `relay_id` en su TOML
(equivalente a `ATENEA_ONE_RELAY_ID` en el proceso). Copiar **ese mismo valor** a la
entrada del coordinator; el secundario nunca reutiliza el ID del principal.
Ansible copia la configuración del operador: no genera ni renueva IDs al converger,
reiniciar Docker o rotar TLS. Mantenerlos en la copia de configuración pública.
El relay usa exclusivamente ALPN `atenea-relay/2`; actualizar todos los binarios
y configuraciones juntos, sin compatibilidad v1. Una concesión lleva un token
de 189 bytes por relay, no un token compartido entre principal y secundario.
En `atenea_one_env` necesita `ATENEA_ONE_RUNTIME_DIR`; `atenea_one_stack_images` fija `relay`
y `stun` por digest y el rol deriva `RELAY_IMAGE` y `COORDINATOR_IMAGE`.
El rol rechaza los servicios del principal y otros secretos **antes de arrancar**.
Los certificados de relay2 requieren renovación del operador, por DNS-01 u otro
canal que no abra puertos adicionales; no hay automatización ACME del secundario.

## Firewall y reloj

`base` instala chrony y unattended-upgrades. La tabla `inet atenea_one_host` es
propiedad del rol; se reemplaza atómicamente sin vaciar tablas ajenas de Docker.
Input y forward tienen política drop, IPv4+IPv6, respuestas established/related,
loopback e ICMP/ICMPv6 (necesario para PMTU y descubrimiento IPv6).

| Nodo | TCP entrante | UDP entrante |
| --- | --- | --- |
| Principal | 22 solo redes administrativas; 80; 443 | 443; 3478; 3479 |
| Relay secundario | 22 solo redes administrativas; 443 | 443; 3478; 3479 |

El control también se aplica al forwarding/DNAT: Docker puede eludir INPUT al
publicar puertos, por lo que se valida el **puerto original** de los flujos DNAT
antes de las cadenas Docker. Se permite egreso de los bridges Docker y sus
respuestas; ninguna aplicación puede publicar 5432/8080/8081 hacia Internet por
el mero hecho de usar `ports:`. No se añade al administrador al grupo docker.
El firewall externo debe repetir este contrato en ambos protocolos IP.

`atenea_one_extra_udp_ports` (lista, vacía por defecto) añade puertos UDP de entrada al principal o al relay. Un nodo que ejecuta además un **agente** necesita abrir el `51820/udp` (su puerto de escucha por defecto) para tener camino directo por Internet: con el firewall del rol, un paquete no solicitado a ese puerto se descarta. Solo afecta a la cadena `input` (el agente corre en el host, no en un contenedor); el `forward` de Docker no cambia. `tests/infra` cubre las dos ramas: el principal del ensayo abre el 51820 y el relay comprueba el comportamiento por defecto.

## OpenTofu y estado

`infra/tofu/modules/server` y `dns_records` son interfaces tipadas con
`terraform_data`: guardan una especificación y exponen salidas, **no crean VPS ni
DNS**. `examples/local` usa el backend local y provider incorporado
`terraform.io/builtin/terraform`, sin credenciales. `examples/rfc2136` es el único
ejemplo de proveedor concreto: `hashicorp/dns` 3.4.3, actualización RFC 2136 con
TSIG HMAC-SHA256. No se ha ejecutado contra un DNS real.

Antes de uso compartido seleccionar explícitamente un backend remoto cifrado con
versionado, acceso mínimo y bloqueo soportado (p. ej. S3 con mecanismo de bloqueo
compatible con la versión Tofu elegida). Migrar mediante `tofu init -migrate-state`
solo tras copia y autorización; no escribir contraseñas en configuración de backend
ni `-backend-config` versionado. Un backend local no coordina operadores en máquinas
distintas. Serializar los applies hasta haber ensayado el bloqueo remoto.
El estado puede contener secretos aunque una salida sea `sensitive`: tratarlo como
secreto, respaldarlo cifrado y jamás subirlo. `.terraform/`, estados, planes,
`*.tfvars` e inventarios privados están excluidos. Los lockfiles de providers no
son secretos; guardar el del proveedor elegido tras resolverlo y revisar hashes.

## Rotación SOPS/age

1. Generar una identidad age offline (`age-keygen` dentro del contenedor) en medio
   privado; guardar copias cifradas fuera de línea. Solo su destinatario público
   entra en la configuración SOPS privada basada en `infra/secrets/.sops.yaml`.
2. Cifrar un YAML del esquema `files` con `sops encrypt --age DESTINATARIO`;
   borrar el claro de forma acorde al medio. No introducir secretos ni identidades
   reales en este repositorio público, ni siquiera cifrados sin acuerdo expreso.
3. Para rotar acceso: añadir destinatario nuevo, montar la identidad antigua y
   ejecutar `bash infra/secrets/rotate.sh fichero.sops.yaml configuracion.yaml`
   **en el contenedor**. El script hace `updatekeys`, rota la clave de datos,
   verifica descifrado y reemplaza el cifrado con rename; ante fallo conserva el
   original. Retirar destinatarios anteriores y repetir, comprobando que el nuevo
   destinatario puede descifrar antes de retirar la última copia recuperable.
4. Rotar el destinatario age o la clave de datos **no rota** contraseñas, emisor,
   semilla del coordinator ni certificados TLS. Generar valores nuevos, actualizarlos
   en los servicios implicados, cifrar y redesplegar. Rotar emisor exige nuevo
   certificado offline con serial mayor (ADR-005; para solo **renovar** el certificado
   conservando la clave, ver [Renovación del certificado de emisor](renovacion-certificado-emisor.md)); renovar la raíz requiere su
   procedimiento de dos anclas o reincorporación, no este script.

## Cambio de nombre desde 0.1.45

La versión de transición de [ADR-042](../architecture/ADR-042-nombre-tecnico-atenea-one.md) renombra lo que el rol instala.
El primer `site.yml` o `upgrade.yml` de esa versión sobre un nodo de 0.1.45:

| Antes | Después |
| --- | --- |
| Variables `atenea_*` del inventario | `atenea_one_*`; si una falta, vale la `atenea_*` anterior |
| `/opt/atenea` | `/opt/atenea-one` (se mueve; `/opt/atenea` queda como enlace) |
| Proyecto Compose `atenea` / `atenea-relay` | `atenea-one` / `atenea-one-relay`; el anterior se retira con `down`, sin `-v` |
| `atenea-stack.service` | `atenea-one-stack.service` |
| `/etc/sudoers.d/atenea`, `sshd_config.d/00-atenea.conf` | `atenea-one` y `00-atenea-one.conf`, instalados antes de borrar los anteriores |
| Tabla `inet atenea_host` | `inet atenea_one_host` |
| Cliente OIDC `atenea-control-plane` | `atenea-one-control-plane` |
| Cookie `atenea_session` | `atenea_one_session` (la anterior se acepta y se sustituye) |

Los volúmenes conservan su nombre (`atenea_pgdata`, `atenea_caddy-data`, `atenea_atenea-state`, los de copias y
observabilidad), así que la base de datos, los certificados y el estado de dex no cambian; `tests/infra/compose-env.sh`
lo comprueba. La base de datos, sus roles y la stanza de pgBackRest siguen llamándose `atenea`. Retirar el proyecto
anterior corta el servicio unos segundos, hasta que el nuevo arranca.

Antes de desplegar, el operador añade el cliente `atenea-one-control-plane` al `dex.yaml` del fichero SOPS, con el mismo
secreto y la misma redirección, y **conserva** `atenea-control-plane` para poder volver a 0.1.45 (es lo que genera
`bootstrap.py`). Si existen a la vez `/opt/atenea` y `/opt/atenea-one` como directorios, el rol se detiene sin tocar nada.
Si `atenea_stack_dir` está fijado en el inventario, se respeta y no hay traslado. Compose 2.26 (Debian 13) evalúa
`${ATENEA_X:?}` aunque `ATENEA_ONE_X` tenga valor, así que el `.env` que escribe el rol repite cada `ATENEA_ONE_*` con
su nombre anterior; quien use Compose a mano debe definir también los dos (`.env.example`). `tests/infra` despliega la
infraestructura de 0.1.45 y la migra con la de este árbol y las variables antiguas antes de seguir con las nuevas.

## Actualización y rollback

Ejecutar `upgrade.yml` serialmente con `atenea_one_backup_verified=true` únicamente
tras verificar una copia restaurable y precargar los nuevos digests de
`atenea_one_stack_images`. Guarda en memoria del controlador todo lo desplegado que el rol
sobrescribe (distribución, `.env`, `compose.override.yaml`, `config/` y `certs/`) con su
propietario y sus permisos; los secretos no, porque salen del fichero cifrado.
El rol instala la distribución con modo `0644` sea cual sea el del controlador: un
árbol creado con `umask 077` dejaba `haproxy.cfg` y `Caddyfile` ilegibles para sus
servicios y la entrada en bucle de reinicio (incidente del despliegue de la 0.1.27).
Arranca PostgreSQL, ejecuta un contenedor efímero `control-plane --migrate` con
`migration-database-url` montado y `ATENEA_ONE_CP_APPLICATION_ROLE=atenea_app`, igual que
`deploy/compose/prod/migrate.sh`, **antes** de sustituir las aplicaciones.
Después ejecuta `up -d --wait --wait-timeout 180` y exige todos los healthchecks
(ocho servicios en el principal, incluido `netns`; dos en el secundario). El plazo es configurable
mediante `atenea_one_stack_health_timeout`. En error publica el estado de Compose;
los logs se consultan localmente para no volcar secretos en la salida de Ansible.
El mapa por digest `atenea_one_stack_images` debe incluir `netns` explícitamente en el
principal; normalmente reutiliza la referencia de `haproxy`. Las mediciones
históricas de siete servicios que siguen abajo preceden a esta corrección del
namespace, documentada en [Caídas y leases](caidas-y-leases.md).

El principal instala `atenea-one-stack.service` ligado por `PartOf/Requires/After` a
`docker.service`, habilitado en `docker.service.wants`. Espera la capa Caddy/BD/
control plane/Dex/coordinator y recrea netns/HAProxy/relay en orden Compose después
de cada arranque del motor. Detiene sus tres compartidores antes de parar Docker;
no elimina datos ni ejecuta migraciones en un reinicio. Ansible ejecuta los
handlers de Docker antes de desplegar y verificar salud, evitando un reinicio
diferido **después** de declarar el stack sano. Para retirar el principal,
deshabilite primero esta unidad; para reparar la entrada, reiníciela.

Se midieron tres `systemctl restart docker` fríos en el nodo anidado con la
unidad instalada: **36,753 / 36,817 / 37,038 s** hasta ocho servicios healthy,
probes correctos y mismo inode de namespace en netns/HAProxy/relay. Antes del
arreglo, uno de tres reinicios dejó los dos consumidores `exited/unhealthy`;
dockerd registró `cannot join network of a non running container`. El daemon de
esta reproducción fue Docker **26.1.5**, almacén clásico **vfs** (overlay2 no pudo
montarse), no se atribuye el fallo a overlay2. `live-restore=false` se usó solo
para forzar una restauración fría en diagnóstico; el rol conserva `true`, que
no sustituye la reconvergencia tras reboot/primer cambio del daemon.

Si falla, restaura esos ficheros con su contenido, propietario y permisos, vuelve a
arrancar los digests anteriores (recreando los contenedores si cambió algún fichero
montado, porque siguen viendo el inodo antiguo), comprueba todos sus healthchecks y
termina **con error**, aunque el rollback haya recuperado salud. No exige un puerto
HTTP público adicional para medir salud.
El rollback no deshace datos, migraciones ni secretos, y no borra los ficheros que la
versión nueva haya añadido.
No combinar una rotación incompatible con un cambio de versión. Respetar
expand/contract; no borrar columnas hasta retirar la versión anterior.
La salud Compose no demuestra compatibilidad de datos: el ensayo específico de
`tests/stack/upgrade.sh` exige actualmente las migraciones **0001–0005** de N+1 sobre N (0001/0002) y conserva datos entre ambos binarios; la evidencia histórica siguiente cubrió 0003, no acredita todavía el laboratorio con 0005;
el ensayo Ansible usa imágenes locales y no prueba un release publicado.

## Ensayo reproducible y límites

Ejecutar `bash tests/infra/run.sh` con `atenea-one-infra:local` ya preaprovisionada
(o `INFRA_IMAGE` apuntando a otra imagen local construida con
`tests/infra/Dockerfile`). El runner no construye ni descarga herramientas:
si falta la imagen falla antes de arrancar el nodo. Construirla puede requerir
APT y registros; en un entorno sin red requiere autorización/preparación previa.
El Dockerfile incluye los paquetes base y Docker anidado para que los roles
encuentren todo instalado; el inventario de ensayo desactiva solo la actualización
de índices APT (`atenea_one_apt_update_cache=false`). Producción mantiene esa
actualización activada por defecto.
Las imágenes deben corresponder a las fuentes actuales, incluido el healthcheck
Rust del relay. `INFRA_RELAY_IMAGE` permite cargar una imagen local alternativa
para comprobarlo sin modificar la etiqueta protegida `atenea-one/relay:local`.
Los alias `atenea-one-infra-pin/haproxy:pinned` y `atenea-one-infra-pin/caddy:pinned` deben
estar preaprovisionados: el runner ya no crea ni cambia etiquetas del host.

`bash tests/infra/preparar-imagenes.sh` deja listo todo eso en el Docker local: construye `atenea-one-infra:local`, las tres imágenes propias y `atenea-one/tools:local` desde el árbol actual y descarga las de terceros por los digests de `deploy/compose/prod/compose.yaml`, poniéndoles los alias y etiquetas que usa `run.sh`. **Sustituye** las etiquetas `atenea-one/*:local`, `atenea-one-infra:local` y `postgres:17` del Docker donde se ejecuta, y necesita red y tiempo de compilación (~5 min en un runner de 4 núcleos). Es lo que ejecuta el job `infra` de la [CI](ci.md) (2026-11-16: ensayo completo en ~15 min más ~5 min de imágenes); `run.sh` monta `/var/lib/docker` del nodo en un volumen anónimo para que el Docker anidado no dependa del sistema de ficheros del contenedor.

Usa un único Debian 13 con systemd, privilegios y cgroup v2, `--network none`,
sin socket del anfitrión. Transfiere imágenes **locales** mediante
`docker save | docker exec -i ... docker load`, resuelve sus IDs SHA-256 en el
host y genera claves SSH/age, secretos válidos y certificados dentro del nodo.
La raíz offline nunca se copia al directorio desplegado.

El ensayo implementado comprueba:

- SOPS/age real y rotación con equivalencia del contenido descifrado.
- Syntax-check, `ansible-lint --offline --profile production`, yamllint y
  Tofu `fmt -check`, `init`, `validate`, `plan` local sin providers externos.
- Convergencia de `site.yml`, migraciones y ocho servicios reales healthy.
- Panel HTTPS verificado contra la CA interna de Caddy a través de HAProxy.
- SSH endurecido, nftables deny-by-default y puertos publicados exactos de
  Docker (`docker compose ps` + `docker inspect`), secretos 0400 con UID/GID
  999 o 65532 y segunda convergencia `changed=0`.
- Namespace obsoleto provocado por reiniciar solo netns: HAProxy/relay deben ser
  unhealthy y sus probes fallar; la unidad reconstruye los tres compartidores.
  Después, tres reinicios reales consecutivos de Docker exigen ocho healthy,
  mismo inode de red en los tres y probes correctos, sin recreación manual.
- Upgrade feliz a un digest local distinto (misma aplicación, metadatos nuevos).
  Otro digest existente pero incompatible como coordinator fuerza fallo de salud;
  exige error del playbook, restauración exacta del mapa/entorno y salud recuperada.
- Tras apagar el principal, `relay.yml` con relay+STUN reales, sus puertos
  restringidos, único secreto `relay.key` y segunda convergencia sin cambios.

### Ensayo opcional entre dos revisiones reales (N → N+1)

Si se cargan imágenes de dos revisiones, el laboratorio añade una fase tras el
upgrade/rollback anterior. Sin esas variables el comportamiento no cambia.

1. `bash tests/infra/rehearsal-images.sh <worktree> <etiqueta>` construye sin red
   `atenea-one-rehearsal/{control-plane,coordinator,relay}:<etiqueta>` de **una** revisión
   (compila con la caché local y solo sustituye binarios e identidad sobre las bases
   `atenea/<servicio>:local`, como `scripts/release/build-local.sh`, pero sin su
   `cargo metadata`, que pide fuentes de otras plataformas ausentes de la caché). Se
   ejecuta una vez con un worktree de la etiqueta anterior y otra con el del HEAD.
   El **panel web de esas imágenes es el de las bases `:local`, no el de la revisión**.
2. `INFRA_CONTROL_PLANE_IMAGE`, `INFRA_COORDINATOR_IMAGE` e `INFRA_RELAY_IMAGE` fijan N;
   `INFRA_NEXT_CONTROL_PLANE_IMAGE`, `INFRA_NEXT_COORDINATOR_IMAGE` e
   `INFRA_NEXT_RELAY_IMAGE`, N+1; `INFRA_N_COMMIT` e `INFRA_NEXT_COMMIT` activan la
   comprobación del commit que informa cada binario en ejecución.
3. `INFRA_N_MIGRATIONS`, `INFRA_N_ROLES` e `INFRA_NEXT_MIGRATIONS` describen el par: el
   historial de migraciones y el número de columnas `role` de N, y el historial tras
   migrar a N+1. Por defecto son los de 0.1.5 → 0.1.6 (`1,…,7`, `0` y `1,…,8`); para
   0.1.25 → 0.1.26, `1,…,10`, `2` y `1,…,11`. Con el mismo historial en ambos, el fallo
   forzado no ocurre después de una migración.

La fase reconverge con N, siembra dos usuarios sintéticos, ejecuta `upgrade.yml` con
control-plane N+1 y un coordinator que no puede llegar a `healthy` (**el fallo ocurre
después de aplicar la migración**) y comprueba: mensaje de rescue, mapa de digests y
`.env` restaurados byte a byte, los tres servicios otra vez en la imagen N, historial
de N+1 (el rescue no deshace migraciones), columnas `role` presentes bajo el binario
N, datos sembrados intactos y salud completa. Después repite `upgrade.yml` con
N+1 en los tres servicios (migración ya aplicada), con identidad de imagen, commit,
el mismo historial, datos y panel HTTPS.

El contenedor exterior y sus volúmenes anónimos se eliminan al salir; todos
los contenedores/redes/volúmenes del Docker anidado desaparecen con él. No se
tocan recursos de otros laboratorios ni se publica en GHCR.
Para diagnóstico, `KEEP_INFRA=1` conserva el contenedor tanto si falla como si pasa;
su nombre aparece en la salida. Eliminarlo después con `docker rm -fv NOMBRE`;
no usar esa opción como almacenamiento de secretos o copias.

### Resultado real (2026-10-25)

Una ejecución completa de
`KEEP_INFRA=1 INFRA_IMAGE=atenea-one-infra:local bash tests/infra/run.sh`
terminó con código **0** en **182,82 s** de pared (183 s en el contador del
script); la primera convergencia real consumió **44 s**, incluidas migraciones.
Se usó la imagen de herramientas preaprovisionada con autorización previa;
esa preparación no forma parte del tiempo del ensayo offline.

```text
Passed: 0 failure(s), 0 warning(s) on 15 files. Profile 'production' was required, and it passed.
principal inicial:       ok=37 changed=20 unreachable=0 failed=0
principal convergencia:  ok=30 changed=0  unreachable=0 failed=0
PASS principal: 7 healthy; docker ps/inspect y nftables puertos exactos; secretos 0400/UID; SSH
PASS panel HTTPS tras HAProxy/Caddy con CA interna
upgrade feliz:           ok=23 changed=5  unreachable=0 failed=0
upgrade forzado:         ok=26 changed=6  unreachable=0 failed=1 rescued=2
Actualización fallida; rollback al mapa de digests anterior saludable.
PASS principal: 7 healthy
PASS upgrade feliz y upgrade fallido con rollback al mapa anterior
relay inicial:           ok=36 changed=9  unreachable=0 failed=0
relay convergencia:      ok=33 changed=0  unreachable=0 failed=0
PASS relay: 2 healthy; docker ps/inspect y nftables puertos exactos; secretos 0400/UID; SSH
Success! The configuration is valid.
Plan: 2 to add, 0 to change, 0 to destroy.
INFRA OK: stack real, migraciones, HTTPS, digests, upgrade/rollback, relay+STUN, secretos e idempotencia.
Ensayo terminado: 183 s; código=0; red externa deshabilitada
```

Syntax-check de los tres playbooks, yamllint, comprobación de modos públicos
0644/directorios 0755 y `tofu fmt -check -recursive` también terminaron sin error.
El fallo del upgrade forzado es intencionado: el runner exige tanto ese error
como la recuperación saludable y la restauración exacta de ambos manifiestos.
No se modificó el Compose productivo ni el mensaje genérico de error del relay.
El diagnóstico previo aisló `relay.pem` 0600 de root como causa del fallo:
cambiar únicamente su modo a 0644 recuperó los siete servicios; el rol corrige
ahora esos permisos explícitamente, sin relajar los secretos.

**Descargas durante esta ejecución: ninguna.** El nodo exterior tiene
`--network none`, los procesos auxiliares offline también y Compose prohíbe pull.
La imagen de herramientas (1,15 GB locales) y las etiquetas
`atenea-one-infra-pin/haproxy:pinned`, `atenea-one-infra-pin/caddy:pinned` se conservan
para repetir el ensayo; no son despliegues. Los dos contenedores propios usados
para diagnóstico y ejecución final se eliminaron; no quedan sus redes, volúmenes
ni contenedores anidados.

**SIN COMPROBAR:** contratación/proveedor real, DNS real/RFC2136, backend remoto y
bloqueos, consola/SSH remoto, NTP real del VPS, firewall externo, alcanzabilidad
IPv4/IPv6 UDP/TCP 443 y UDP 3478, ACME público y su renovación, conmutación entre
proveedores, y actualización desde un release publicado firmado.
Esta evidencia es de laboratorio: no tocó infraestructura real ni publicó imágenes.

### Revalidación tras gestionar el ciclo Docker (2026-10-25)

Dos ejecuciones completas **consecutivas y secuenciales** de
`INFRA_RELAY_IMAGE=atenea-one-stack-relay-health:local INFRA_IMAGE=atenea-one-infra:local bash tests/infra/run.sh`
terminaron con **código 0**, en **487 s / 476 s** según el runner
(488,57 / 476,16 s de pared exterior). Convergencia inicial: **57 / 55 s**.
Ambas segundas convergencias del principal y relay devolvieron
`ok=33 changed=0 failed=0`; ambas exigieron ocho servicios healthy en el principal,
upgrade feliz, fallo forzado con rollback, HTTPS verificado y relay+STUN.

Cada ejecución reinició solo netns para dejar los consumidores en la red vieja:
HAProxy y relay se volvieron **unhealthy**, sus probes devolvieron **1**, y
`systemctl restart atenea-stack.service` recuperó los ocho. Se observaron a
**170,036 / 168,235 s**, incluyendo los 30 reintentos de salud existentes y probes
finales; no son tiempos de detección instantánea ni de recuperación.
Los tres reinicios posteriores de Docker (`live-restore=true` productivo)
convergieron a ocho healthy en **26,205 / 26,222 / 26,149 s** y
**25,922 / 25,996 / 25,936 s**. Se comprobaron inodos iguales en los tres
compartidores y probes 0 en cada repetición; la unidad, no el script, recreó la entrada.

Salida final literal en las dos pasadas:

```text
PASS namespace obsoleto: probes fallan; unidad reconstruye entrada
PASS Docker restart after: 3 repeticiones reales
PASS panel HTTPS tras HAProxy/Caddy con CA interna
PASS upgrade feliz y upgrade fallido con rollback al mapa anterior
PASS relay: 2 healthy; docker ps/inspect y nftables puertos exactos; secretos 0400/UID; SSH; idempotencia si se solicita
INFRA OK: stack real, migraciones, HTTPS, digests, upgrade/rollback, relay+STUN, secretos e idempotencia.
```

Ambos contenedores y sus volúmenes anónimos se eliminaron, igual que el nodo
retenido de diagnóstico. No se descargaron ni instalaron imágenes, crates,
paquetes o herramientas; Docker anidado estuvo `--network none`. No se alteraron
tags protegidos del host. El detalle frío antes/después y las limitaciones están
en [Caídas y leases](caidas-y-leases.md#ampliación-reinicio-del-motor-docker).

## Unirse con solo el código: dos overlays opcionales e independientes (ADR-018, fase 5)

Son **opcionales** (como `backup.yaml`): `site.yml` copia los ficheros pero solo se aplican si el inventario los añade a `COMPOSE_FILE` (rutas absolutas, después de `compose.yaml` y `compose.override.yaml`). Sin ellos el stack es el de la 0.1.8. Se pueden activar por separado y **no tienen el mismo riesgo**:

| Overlay | Qué hace | Efecto en la confianza |
| --- | --- | --- |
| `union-codigo.yaml` (conectividad) | El control plane anuncia en el código `ATENEA_ONE_STUN_HOST` y el SHA-256 de la CA del relay (`certs/ca.pem`, montada de solo lectura) y sirve esa CA pública en `GET /api/v1/relay-ca`. | Ninguno: es información pública que el cliente verifica contra el hash del código. No abre listeners. |
| `anclas-remotas.yaml` (anclas) | El control plane abre un listener **interno** en el 8082 (sin `ports:`, solo red `backend`) con `GET /internal/v1/root-anchors` y secreto Bearer; el coordinator lo consulta. | **El coordinator pasa a aceptar las redes que cree el control plane** (ADR-018 § 4): solo con la creación de redes restringida a personas de confianza. |

Pasos para la **conectividad**: en `atenea_env`, `ATENEA_ONE_STUN_HOST` y `COMPOSE_FILE` (con `union-codigo.yaml`); `site.yml`. Pasos para las **anclas remotas** (además): (1) añadir al fichero SOPS el secreto **`anchors-token`** (≥ 16 caracteres imprimibles, aleatorio; el rol lo instala 0400 con el UID de los servicios); (2) añadir `anclas-remotas.yaml` a `COMPOSE_FILE`; (3) añadir a `coordinator.toml` **de la fuente de configuración** (no solo al servidor) `[anchors_source]` con `url = "http://control-plane:8082/internal/v1/root-anchors"` y `secret_file = "/run/secrets/anchors-token"`; (4) `site.yml`. Sin el segundo overlay una red nueva sigue necesitando su ancla manual en el coordinator (ADR-013 §12); con solo el primero, `join CÓDIGO` escribe `[coordinator]` y baja la CA, pero el coordinator rechaza la raíz hasta que se añada. **Retroceso:** quitar el overlay de `COMPOSE_FILE` (y `anchors_source` en el caso de las anclas) y converger; el CLI y los códigos sin bloque siguen funcionando.

**Ensayo (2026-11-03, `bash tests/infra/run.sh`):** etapa 1 con solo `union-codigo.yaml` (`site.yml` real, ocho servicios sanos, puertos publicados sin cambios, **8082 cerrado** en la red `backend`, `GET /api/v1/relay-ca` servido por HAProxy/Caddy con el mismo SHA-256 que `certs/ca.pem` y sin sesión); etapa 2 con ambos (secreto 0400 y UID correcto), siembra de una red con una raíz que el coordinator no tiene estática, `200` con el secreto y `401` sin él o con otro desde la red `backend`, **la ruta interna no responde por HAProxy/Caddy ni con el secreto correcto**, y el coordinator registra «anclas remotas actualizadas» sin avisos.

**Ensayo de subida 0.1.8 → HEAD (2026-11-03, `INFRA_*` con imágenes locales de `v0.1.8` y de `49bf582`, migraciones `1..8`, 798 s, código 0, con los dos overlays ya partidos):** línea base N sana; upgrade que falla **después** de migrar y rescue que restaura mapa y `.env` byte a byte con los datos sembrados intactos y la `0008` aplicada; reintento correcto con los tres servicios en el commit nuevo; y a continuación las dos etapas de overlays sobre esas imágenes nuevas. El dato de la fase 7 (un dispositivo de una red nueva aceptado de extremo a extremo) está en el [laboratorio de dos redes](../../tests/network-lab/README.md). **Siguen sin probarse** los overlays en el piloto real y que un `join CÓDIGO --up` real contra el servidor desplegado funcione (fase 8).

## Lecciones del piloto (2026-10)

Un nodo Debian desplegado con este rol, con `v0.1.0` y actualizado después a `v0.1.1` y `v0.1.2` (imágenes por digest `linux/amd64`). Este repositorio es público: los nombres, direcciones, tamaños, orígenes de administración, rutas de acceso y secretos reales viven en un inventario privado fuera del repositorio, y aquí solo quedan las medidas y los hallazgos que sirven a cualquier operador de este rol. No añadas aquí topología ni orígenes SSH reales: `scripts/audit/check-docs.py` rechaza una IP pública en `docs/`, pero no ve el resto.

### Despliegue

**Verificado en el nodo y desde Internet:** los ocho servicios `healthy`; migraciones 1–5; certificado del panel emitido por Let's Encrypt con HTTP-01 (el puerto 80 es alcanzable desde fuera); HTTPS con la cadena pública sin desactivar la verificación y redirección 80→443; relay por TLS 443 con su SNI y ALPN `atenea-relay/2` verificado contra la CA del piloto, y rechazo del ALPN `atenea-relay/1`; STUN 3478/udp y relay 443/udp (IPv4) con COOKIE válida y silencio ante un `relay_id` ajeno; login OIDC real (Dex) con cookie `Secure` y escritura sin CSRF rechazada; SSH solo desde las fuentes configuradas, con `root` y contraseña desactivados; segunda convergencia con `changed=0` (33 tareas correctas).

**Hallazgos:**

- Un nodo que traiga Docker CE (repositorio de Docker) no es compatible con el rol, que instala el motor de Debian: **hay que retirar Docker CE y su repositorio antes de converger**. El rol no gestiona esa migración.
- **IPv6 no se sirve:** Docker publica los puertos solo en IPv4 (`0.0.0.0`), por lo que un registro AAAA apunta a una dirección sin servicio aunque el nodo tenga IPv6. Hay que publicar solo registros A mientras el stack no escuche en IPv6. Un AAAA sin servicio **rompe además el relay**: el agente usa la primera dirección que resuelve (sin alternar entre familias), así que con AAAA hacia un nodo que solo escucha en IPv4 el relay TLS fallaba con `tcp_connect`. Tras borrar los AAAA, un agente recuperó el relay UDP; el otro solo tras pedir una concesión nueva (conserva la anterior mientras el camino directo funcione).
- Un `ANSIBLE_REMOTE_TEMP` fijo creado por `root` en la primera fase impide a otro usuario trabajar en la segunda: usar el predeterminado por usuario.
- El cortafuegos del rol no abre el UDP 41641 de Tailscale: si la administración va por Tailscale, funcionará por relay DERP, con más latencia.
- El certificado TLS del relay lo firma una CA propia del piloto (caduca a los 90 días, renovación manual): los agentes necesitan `relay_ca_file`.
- **El coordinator no era alcanzable por el proxy (corregido en `c05871c`).** El agente firma la ruta exacta de cada petición y el `Caddyfile` publicaba el coordinator en `/coord/*` quitando el prefijo, así que la firma no podía coincidir y el agente recibía `acceso denegado`. `tests/stack` no lo detectó porque el agente habla directo con el coordinator. Ahora se publica `/v1/*` sin reescribir la ruta y los agentes usan `coordinator.url = "https://PANEL_HOST"`.
- **Un cambio en un fichero montado no llegaba al contenedor (corregido).** `ansible.builtin.copy` reemplaza `Caddyfile`, `haproxy.cfg`, las configuraciones públicas y los secretos de forma atómica (inodo nuevo) y los contenedores seguían montando el inodo antiguo: el host mostraba la configuración nueva mientras Caddy servía la antigua, y `compose up -d` no recrea el servicio porque su definición no cambia. Hubo que recrear Caddy a mano. Ahora `apply.yml` ejecuta `docker compose up -d --force-recreate --wait` cuando la distribución, la configuración pública o los secretos cambian y ya había contenedores (en el primer despliegue no hace nada extra; un upgrade que solo cambia digests no lo dispara). Se recrean todos los servicios juntos para conservar la unión netns/HAProxy/relay, con la interrupción breve que eso implica. Regresión en `tests/infra/in-container.sh`: añade una marca a `coordinator.toml`, converge y exige que el contenedor en ejecución la vea y se haya recreado. Con el rol anterior ese test falla (verificado con el árbol de `HEAD`); con el arreglo, `tests/infra` completo termina en `INFRA OK` (554 s).
- **El STUN quedaba sin clasificar (corregido en la 0.1.7):** el Compose solo publicaba el 3478/udp y el agente necesita también el 3479 para distinguir mapeo independiente de dependiente; sin él informa `mapping = "unknown"` (degradado, no roto). Desde la 0.1.7 se publican ambos y el firewall del nodo los permite; el firewall del proveedor sigue abriéndolo el operador.

### Caminos reales entre agentes

Una red con el certificado de emisor firmado por la raíz offline (30 días) y agentes de `v0.1.0` en el nodo (`.deb` del release, hash igual al del manifiesto) y en un equipo macOS (binarios del release, hash comprobado contra el manifiesto firmado), enrolados con token de un solo uso y aprobados comparando la huella del bundle. Medido por cada camino:

| Camino | Resultado medido |
| --- | --- |
| Directo por una VPN ajena | Funciona: el agente ofrece la IP de la VPN como candidato. Ping 30/30, 16 MiB con SHA-256 íntegro. No prueba conectividad por Internet público. |
| Directo por Internet (sin la VPN) | Con el firewall del rol por defecto **no se estableció** (ambos agentes sin camino 135 s). Tras abrir el `51820/udp` de entrada con `atenea_extra_udp_ports`, **se establece**: endpoints públicos en ambos lados, ping 20/20 sin pérdida, 8 MiB íntegros en 1,54 s (≈44 Mbit/s). La causa era el firewall de entrada del nodo, no el NAT del otro lado. |
| Relay UDP | Ambos agentes en `relay-udp`: 6/6 descargas (64 KiB, 1 MiB y 8 MiB, dos rondas) con el **mismo SHA-256**; 8 MiB en 4,8–5,9 s (≈11–14 Mbit/s); ping 20/20 sin pérdida. |
| Relay TLS (HAProxy 443, SNI + ALPN) | Ambos agentes en `relay-tls`: 6/6 descargas íntegras (8 MiB en 3,4–7,3 s); ping 20/20 sin pérdida. |

Método: tabla `nft` temporal en el nodo (retirada siempre al terminar) para bloquear el UDP 51820 de la VPN y del otro agente, y después el UDP 443 de ambos hacia el nodo, con la transferencia HTTP servida por el otro extremo a través del túnel. Un intento previo dio un falso «SHA-256 distinto» por un servidor HTTP viejo que contestaba 404 y por un error de la comparación en awk, no por el relay.

**Un nodo con agente debe abrir su UDP de escucha.** Sin `51820/udp` abierto en el firewall del rol, dos agentes (uno de ellos tras un NAT doméstico) no conseguían camino directo por Internet y quedaban sin camino hasta tener relay; abierto el puerto, el directo se establece en segundos. Para agentes en equipos normales (sin firewall de entrada estricto) no hace falta.

**Tercer par y revocación.** Un tercer agente (Linux arm64 en un contenedor, con el agente y la CLI compilados sin red desde el árbol de trabajo) se enroló y se aprobó comparando la huella. Mallado de tres: tercer par → nodo 40/40 por el `51820/udp` abierto, y tercer par ↔ equipo macOS 40/40 y 6/6 por la red local. Un agente tarda hasta 60 s en conocer a un par nuevo (ciclo de sincronización). **Límite:** el tercer par comparte NAT con el equipo macOS, así que no prueba tres redes distintas. La revocación con tráfico en marcha (muestreo cada 2 s, corte = 3 fallos seguidos) cortó tercer par → nodo a los **19 s** y el resto a los **49 s**; dependen del ciclo de sincronización de 60 s de cada agente, no del lease de 330 s. El servidor negó la configuración al dispositivo revocado (`sync_denied`, «acceso denegado»), liberó su IP y los demás dejaron de listarlo como par. El agente revocado conserva su última configuración hasta que expire su lease, pero ningún par lo acepta. No se midió la revocación estando todos por relay ni con más pares.

**Reinicio en frío del nodo** (`systemctl reboot`, sin intervención): los servicios vuelven solos y con 9/9 contenedores sanos en menos de tres minutos. Los nueve contenedores arrancan en orden (`netns` → `haproxy` → `relay`, gracias a `atenea-stack.service`); tras cada arranque el planificador hace una copia completa nueva, el archivado de WAL continúa sin fallos y el agente vuelve a anunciarse. 0 unidades fallidas y el UDP 51820 persiste en `nftables`. El reinicio aplicó además el kernel pendiente (`reboot-required` limpio).

**SIN COMPROBAR:** el directo por Internet con ambos agentes tras NAT domésticos distintos, revocación por relay o con más pares, restauración de copias en un VPS nuevo, soak de 72 h, ACME del relay, cobertura IPv6, el rendimiento más allá de 8 MiB, el efecto del firewall de entrada del proveedor más allá de los puertos probados y un reinicio con la red de administración caída.

**Un cliente Linux en un LXC sin privilegios** también funcionó como tercer par (directo por la red local y por Internet, sin pérdida tras el primer apretón de manos, 2–5 s); detalles de instalación y la trampa de DNS en [instalación Linux](instalacion-linux.md#cliente-en-un-contenedor-lxc-de-proxmox-verificado-2026-10-27).

**Hallazgo de herramientas de medición.** Un recolector lanzado por `launchd` con el Python de Homebrew no podía llegar a máquinas de la red local (`No route to host`): el permiso de «Red local» de macOS bloquea a los binarios sin firma de Apple y sin interfaz, mientras que `ssh`, `ping` y el Python del sistema funcionan. Además, con más de un par `peers[0]` no es estable: hay que identificar al par por su clave pública.

### Actualizaciones a `v0.1.1` y `v0.1.2`

Se aplicaron con `upgrade.yml` (`atenea_backup_verified=true`) tras tomar y **verificar** una copia completa (`backup-verify`, 35 s y 88 s) y traerla al equipo del operador. Solo cambiaron las tres imágenes propias, ya fijadas por el digest del `images.json` firmado de cada versión (verificado antes con `verify.sh` y la clave pública del responsable): se descargaron antes al nodo (`linux/amd64`, los IDs coinciden con los `config_digest` del release) y un ensayo con `--check --diff` mostró exactamente esas tres referencias y las tres variables del entorno. En modo comprobación el playbook acaba con un fallo en «Validar nombres de secretos» porque no descifra secretos: es un artefacto de `--check`, no del despliegue.

Resultado de la ejecución real de `v0.1.1`: `ok=27 changed=5 failed=0 rescued=0` (sin rollback), 173 s. Los nueve contenedores quedaron `healthy`; los tres propios imprimen `0.1.1` y el commit `5e3a268`. La migración `0006_device_names` se aplicó y las cinco anteriores **conservan sus checksums**. HTTPS del panel 200; `GET /api/v1/device/peers` sin firma responde 401 igual que `config`. Los agentes `0.1.0` siguieron sincronizando sin errores contra el control plane nuevo (compatibilidad hacia atrás observada en vivo). `v0.1.2` repitió el procedimiento con el mismo resultado (`ok=27 changed=5 failed=0 rescued=0`; control plane, coordinator y relay imprimen `0.1.2 (9e80d7b…)`; las seis migraciones siguen aplicadas y correctas; el agente `0.1.1` del equipo macOS siguió sincronizando sin denegaciones).

**Agentes.** Se actualizó el `.deb` (suma comprobada contra el manifiesto firmado) en el nodo y en el contenedor de pruebas. **Hallazgo:** `dpkg -i` sobre un agente en marcha lo **dejó parado** (`prerm upgrade` lo detenía y `postinst` no lo arrancaba); en el nodo el túnel estuvo caído hasta arrancarlo a mano. Corregido en `packaging/deb/{prerm,postinst}` (se recuerda si estaba activo y solo entonces se reinicia; una instalación nueva sigue sin arrancar nada): probado con un `systemctl` simulado en cuatro casos (actualización con agente activo y parado, instalación nueva y desinstalación) y con `dpkg` y systemd reales (contenedor con systemd como PID 1): el `prerm` instalado (0.1.1) es el antiguo y no recuerda el estado, así que en la primera actualización se creó a mano la marca que escribiría el `prerm` nuevo (el agente cambió de PID, quedó activo y sin marca residual); a continuación se **reinstaló la misma versión sin ninguna ayuda**, con `prerm` y `postinst` nuevos: de nuevo PID distinto, activo y sin marca. En el nodo el agente quedó activo y habilitado **sin arranque manual**. No está en `v0.1.1` pero sí en `v0.1.2`. Tras reiniciar dos agentes a la vez, ese par tardó unos tres minutos en volver al camino directo (el resto, menos de un minuto). Lo que queda sin ejercitar: una actualización real `0.1.2 → siguiente` con el `prerm` nuevo ya instalado de origen.

**Agente de macOS.** Lo actualiza el propio operador con `update.sh` (privado, con `sudo`): comprueba los dos binarios contra el manifiesto del release, los instala en `/Library/Atenea/bin` y lo deja como servicio de `launchd` con el lanzador del repo. Resultado observado: servicio `running`, agente `0.1.1 (5e3a268…)` y **el socket de estado legible sin `sudo`**, que valida en un Mac real y bajo `launchd` la corrección del lanzador (`status_gid` abre el directorio a su grupo). El tiempo sin túnel durante el cambio no se midió. No comprobado: arranque del servicio tras reiniciar el equipo, el flujo con el paquete `.pkg` y el agente macOS con `v0.1.2`.

**Nombres.** Con los agentes `0.1.1` el control plane recibió el nombre de sistema de los tres dispositivos activos (`devices.hostname`). Después se aplicó `use_system_name` a los tres por la API (acción con auditoría; los nombres tecleados a mano se sustituyeron por el del sistema, y siguen siendo recuperables desde el panel). La aplicación de escritorio mostró de punta a punta el nombre propio, los de los pares y sus direcciones IPv4/IPv6 (comprobado con captura de la ventana).

**Sin comprobar:** el rollback automático de `upgrade.yml` (no se activó), la restauración de la copia previa a la migración y el despliegue desde cero en un host nuevo con estas versiones.

### Segunda vía de administración por SSH: el túnel de Atenea

La lista `atenea_one_ssh_sources` del rol `base` decide qué orígenes alcanzan el SSH del nodo. Una sola fuente ajena (una VPN de terceros) deja la administración dependiente de ese servicio, así que se puede añadir una segunda que **no depende de terceros**: la dirección del túnel de Atenea del equipo del operador, como `/32` IPv4 y `/128` IPv6 (no toda la red del túnel). No cambia código: solo el inventario privado, con la forma `atenea_one_ssh_sources: ["<rango de la VPN>", "<dirección del túnel del operador>/32", "<dirección IPv6 del túnel>/128"]`.

Se aplica con un playbook mínimo que ejecuta solo el rol `base` (no hay etiquetas en `site.yml`; converger todo el stack para tocar una regla de firewall añadiría riesgo sin necesidad). El ensayo con `--check --diff` mostró únicamente las dos reglas nuevas y la ejecución real dejó `ok=12 changed=2`. La plantilla recrea solo su tabla `atenea_host` en una transacción atómica: no hay una ventana sin reglas y no toca tablas ajenas (la del soak, `atenea_soak`, sobrevivió).

**Comprobado:** SSH al nodo por la dirección del túnel y por su dirección IPv6 del túnel, con el origen que ve `sshd` igual a la dirección del túnel (no la de la VPN) y la clave de host ya conocida (`HostKeyAlias`, sin aceptar una nueva a ciegas), también con el equipo del operador fuera de su red habitual. **Negativos:** desde otro equipo del mismo túnel, el puerto 22 del nodo queda filtrado mientras el 443 sí responde por el mismo camino; y el 22 por la IP pública sigue cerrado.

**Límites:** (1) es una *segunda* vía, no una alternativa total: depende de que el agente del nodo y el túnel funcionen; si el agente cae, o el equipo del operador pierde el túnel, solo queda la otra fuente o la consola del proveedor. (2) Quien controle esa dirección del túnel (el equipo del operador) tiene SSH al nodo: hay que tratar su clave y su agente como credenciales de administración. (3) No se ha probado el acceso con el nodo recién reiniciado ni con el agente parado.

