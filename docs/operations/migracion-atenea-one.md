# Migración al nombre técnico `atenea-one`

Guía para pasar un despliegue de la `0.1.45` a la versión de transición N de [ADR-042](../architecture/ADR-042-nombre-tecnico-atenea-one.md). En N, todos los nombres instalados pasan a `atenea-one` y los antiguos siguen funcionando como enlaces, alias o respaldos. En la versión de retirada (N+1) desaparecen los antiguos, así que **N+1 solo se instala sobre N**: saltar de la `0.1.45` a N+1 no está soportado.

Publicar N, desplegarla e instalarla en cada equipo son entregas separadas y cada una necesita su orden.

N es la `0.1.46`. Desde N+1, la documentación de instalación de este repositorio describe solo N+1; los enlaces de los pasos de N llevan a la de la etiqueta `v0.1.46`.

## Orden

Primero el servidor y después los clientes. Un cliente 0.1.45 funciona con un servidor N, y un cliente N con un servidor 0.1.45, porque el protocolo, las configuraciones firmadas, los tokens y los ALPN no cambian. Aun así, conviene actualizar el servidor primero para que solo haya un punto de vuelta atrás.

1. **Servidor principal.** Hacer una copia completa con pgBackRest y `backup-verify` (RC 0) y llevarla fuera del nodo. Después:
   - añadir al `dex.yaml` del fichero SOPS el cliente `atenea-one-control-plane`, con el mismo secreto y la misma redirección que `atenea-control-plane`, **sin quitar el anterior**;
   - precargar los digests de N;
   - ejecutar `upgrade.yml` con `atenea_one_backup_verified=true`.

   El rol mueve `/opt/atenea` a `/opt/atenea-one` y deja un enlace. Además, retira el proyecto Compose `atenea` (unos segundos sin servicio, sin borrar volúmenes), la unidad, la regla de sudo, el drop-in de sshd y la tabla nftables anteriores. Detalle en [Infraestructura](https://github.com/Tutitoos/atenea-one/blob/v0.1.46/docs/operations/infraestructura.md#cambio-de-nombre-desde-0145). El inventario puede seguir con las variables `atenea_*` en N; pasarlas a `atenea_one_*` antes de N+1.
2. **Relay secundario**, si lo hay: `relay.yml`, que hace lo mismo con `atenea-one-relay`.
3. **Linux.** Instalar el `.deb` de N encima. El paquete sigue llamándose `atenea` en N. Ver [Instalación en Linux](https://github.com/Tutitoos/atenea-one/blob/v0.1.46/docs/operations/instalacion-linux.md#cambio-de-nombre-desde-0145-adr-042).
4. **macOS.** Instalar el `.pkg` de N encima. Ver [Instalación en macOS](https://github.com/Tutitoos/atenea-one/blob/v0.1.46/docs/operations/instalacion-macos.md#cambio-de-nombre-desde-0145-adr-042).
5. **Windows.** Instalar el `.exe` de N encima. Ver [Instalación en Windows](https://github.com/Tutitoos/atenea-one/blob/v0.1.46/docs/operations/instalacion-windows.md).
6. **Escritorio.** La aplicación pasa a `atenea-one-desktop`. El alias `atenea-desktop` queda en N para que el autoarranque antiguo siga funcionando, y la propia aplicación reescribe esa entrada al abrirse. Ver [Instalación del escritorio](https://github.com/Tutitoos/atenea-one/blob/v0.1.46/docs/operations/instalacion-escritorio.md).

El iPhone y Android no cambian: sus identificadores (`one.atenea.*`) se quedan como están.

## Comprobaciones en cada paso

| Paso | Qué mirar |
| --- | --- |
| Servidor | `upgrade.yml` termina sin `failed` ni `rescued`. `/opt/atenea` es un enlace a `atenea-one`. `systemctl is-enabled atenea-one-stack` devuelve `enabled`. `docker compose ls` solo muestra `atenea-one`. Ocho contenedores `healthy`. Las migraciones siguen intactas. El panel inicia sesión, y una sesión abierta antes de actualizar sigue dentro: la cookie `atenea_session` se acepta y se sustituye por `atenea_one_session`. |
| Relay | Dos contenedores `healthy` en `atenea-one-relay`. Los clientes que van por el relay siguen conectados. |
| Linux | `systemctl status 'atenea-one-network@*'` muestra activas las mismas redes que antes. `/etc/atenea` y `/var/lib/atenea` son enlaces. `atenea-one network list` lista las mismas redes. `ping` a otro dispositivo por el túnel responde. |
| macOS | `launchctl list \| grep one.atenea` muestra las mismas redes. `/Library/Atenea` es un enlace. `atenea-one network list` lista las mismas redes. `ping` por el túnel responde. |
| Windows | Los servicios `AteneaOneNetwork-<id8>` están en marcha (los `AteneaNetwork-*` ya no existen). `%ProgramFiles%\Atenea` es una unión. `ping` por el túnel responde. |

En ningún caso hace falta volver a inscribir un dispositivo: las claves, el bundle y el estado se mueven, no se regeneran.

## Volver atrás

- **Servidor.** Si `upgrade.yml` falla, restaura la distribución anterior (con `name: atenea`) y arranca los digests anteriores. Los volúmenes son los mismos y la base de datos no retrocede de migración. Para volver a la `0.1.45` a mano, desplegar su distribución sobre `/opt/atenea-one` (o restaurar la copia si hubiera que deshacer datos). dex conserva el cliente anterior, así que su configuración inicia sesión.
- **Linux.** Instalar el `.deb` de la `0.1.45` encima. El `prerm` de N devuelve el estado a `/var/lib/atenea` y las redes arrancan con la misma identidad. Volver a instalar N migra de nuevo.
- **macOS y Windows.** No hay vuelta automática a la `0.1.45`: su lanzador o su comprobación de binario de confianza rechaza los enlaces y uniones de N. Volver atrás exige desinstalar y unirse de nuevo.

## Antes de N+1

N+1 retira los enlaces de `/opt/atenea`, `/etc/atenea`, `/var/lib/atenea`, `/run/atenea`, `/Library/Atenea` y `%ProgramFiles%\Atenea`, los alias `atenea`, `atenea-agent` y `atenea-desktop`, las variables `ATENEA_*` y `atenea_*`, la cookie y el cliente OIDC anteriores, y las claves antiguas del almacenamiento del panel y del escritorio. Requisitos:

- todos los equipos y servidores en N;
- inventario y `.env` con los nombres nuevos;
- ningún script propio que use los nombres antiguos.

Mismo orden que para N: servidor (copia verificada y `upgrade.yml`), relay, Linux, macOS, Windows. Sobre un equipo que siga en la `0.1.45`, el instalador de N+1 se detiene sin tocar nada y pide instalar antes N:

- el rol de Ansible, si `/opt/atenea` es un directorio;
- el `.deb` (`atenea-one`), si el paquete `atenea` 0.1.45 está instalado (lo impide `Breaks`) o si `/etc/atenea` o `/var/lib/atenea` son directorios con contenido;
- el `.pkg` y el `.exe`, si la carpeta de estado antigua es un directorio y no un enlace o una unión.

El cliente `atenea-control-plane` del `dex.yaml` de SOPS se puede quitar cuando N+1 esté desplegada (solo usa `atenea-one-control-plane`); mientras siga, volver a N inicia sesión. Volver de N+1 a N con su instalador funciona en Linux (`dpkg -i`, como una actualización); en el servidor, con `upgrade.yml` y los digests de N.

## Ensayo en laboratorio

`tests/network-lab/upgrade-rename.sh` arranca el coordinator, el relay y dos pares compilados desde la etiqueta `v0.1.45`, con el camino directo bloqueado para que el tráfico pase por el relay. Después actualiza a N el servidor y luego los pares, uno a uno, con los mismos ficheros y claves. Por último, un par vuelve a la `0.1.45` y otra vez a N. En cada paso comprueba `ping` en los dos sentidos y que los dos pares van por el relay.

Los demás tramos los ensayan otras pruebas:

- servidor 0.1.45 → N con su base de datos y sus variables antiguas: `tests/infra/run.sh`;
- paquete Linux 0.1.45 → N → 0.1.45 → N: `tests/packaging/upgrade-rename.sh`;
- macOS: `tests/macos/smoke.py` en CI;
- Windows: `tests/windows/installer-checks.ps1` en CI.

Resultado del ensayo (2026-12-14, Docker en Linux x86_64, toolchain 1.100.1 de la imagen del laboratorio para los dos árboles):

| Paso | Camino a / b | Tiempo hasta alcanzarse |
| --- | --- | --- |
| Todo en 0.1.45 | relay-udp / relay-udp | 10,4 s |
| Servidor en N, pares en 0.1.45 | relay-tls / relay-tls | 20,1 s |
| a en N, b en 0.1.45 | relay-udp / relay-tls | 6,0 s |
| Todo en N | relay-udp / relay-udp | 5,7 s |
| b vuelve a 0.1.45 | relay-udp / relay-udp | 65,9 s |
| b otra vez en N | relay-udp / relay-udp | 5,7 s |

Claves y bundle de los dos pares, idénticos antes y después: nadie se ha vuelto a inscribir. Como control negativo, se repitió el ensayo sin arrancar el relay de N y falló en el segundo paso, como debía.

**Límites del ensayo:**
- Las configuraciones de los pares se emiten sin control plane; la parte de servidor con su base de datos la cubre `tests/infra`.
- Los pares se arrancan con `atenea up` y no como servicio instalado: el traslado de ficheros lo cubre `tests/packaging`.
- No cubre dos redes en un mismo equipo durante la actualización, ni equipos macOS o Windows reales.
- El paso del retroceso tardó 65,9 s frente a los 6 s de los demás; no se ha investigado la causa.
