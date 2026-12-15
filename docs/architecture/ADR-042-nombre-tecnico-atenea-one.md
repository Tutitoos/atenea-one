<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-042: Nombre técnico `atenea-one` y migración en dos versiones

- **Estado:** **Aceptado** el 2026-12-13, con la propuesta OpenSpec `renombrar-a-atenea-one` (#553). **Implementado**: la versión de transición en las fases 1 a 10 (#554–#566, versión `0.1.46`) y la de retirada en la fase 11, que se publica cuando el piloto entero esté en la de transición. El avance está en `openspec/changes/renombrar-a-atenea-one/plan.md`.
- **Relacionados:** [ADR-008](ADR-008-clientes-windows-macos.md) (reemplazo duradero de ficheros), [ADR-013](ADR-013-redes-multiples-y-union-por-codigo.md) §10 (migración de la instancia heredada), [ADR-017](ADR-017-redes-por-instancia-en-windows.md) (servicio por red en Windows).

## Contexto

El producto se llama Atenea One, pero crates, paquetes npm, comandos, rutas, servicios, grupo, interfaces y variables de entorno se llaman `atenea`. Muchos de esos nombres son contratos con algo que ya existe: el estado de cada dispositivo (claves e identidad de cada red) vive en `/var/lib/atenea`, `/Library/Application Support/Atenea` y `%ProgramData%\Atenea`; las unidades y servicios por red llevan el nombre en su identificador; los operadores tienen scripts con `atenea` y variables `ATENEA_*`; el agente busca la CLI y el escritorio en rutas fijas y por el prefijo de su línea de versión.

Cambiarlo todo en una versión rompe cualquier equipo a medio actualizar y cualquier script del operador sin aviso. Renombrar solo las instalaciones nuevas deja dos nombres para siempre.

## Decisión

1. **Nombre técnico `atenea-one`** en crates (`atenea-one-*`, la CLI es `atenea-one-cli`), paquetes npm (`@atenea-one/*`), binarios (`atenea-one`, `atenea-one-agent`, `atenea-one-desktop`, `atenea-one-control-plane`, `atenea-one-coordinator`, `atenea-one-relay`), variables (`ATENEA_ONE_*`), rutas y servicios. En Linux: `/etc/atenea-one`, `/var/lib/atenea-one`, `/run/atenea-one`, `/usr/lib/atenea-one`, grupo `atenea-one`, `atenea-one-agent.service`, `atenea-one-network@.service` e interfaces nuevas `atenea-one<N>` (13 caracteres como máximo, cabe en `IFNAMSIZ`). En macOS y Windows las carpetas llevan el nombre visible, como manda cada plataforma: `/Library/Atenea One/bin`, `/Library/Application Support/Atenea One`, `%ProgramFiles%\Atenea One`, `%ProgramData%\Atenea One`, servicios `AteneaOneNetwork-<id8>`.
2. **Dos versiones.** La de transición (N) usa los nombres nuevos y entiende los anteriores: alias `atenea` (enlace en Linux y macOS, copia `atenea.exe` en Windows) que avisa por la salida de error sin cambiar la salida estándar; variables `ATENEA_*` leídas cuando falta la `ATENEA_ONE_*` equivalente, con aviso; rutas antiguas como enlaces simbólicos (uniones de directorio en Windows) a las nuevas; cookie `atenea_session` aceptada. La de retirada (N+1) quita todo eso y no se publica hasta que el piloto entero esté en N.
3. **Migración del estado.** El instalador de N mueve el estado con `rename` en el mismo sistema de ficheros (atómico), deja el enlace y reescribe las rutas absolutas de los `agent.toml`. Se puede repetir: lo ya migrado no cambia. Con estado real en las dos rutas se detiene sin tocar nada. Los servicios por red se recrean con el nombre nuevo en el mismo estado (en marcha o detenido, habilitado o no). El grupo Linux se renombra con `groupmod`, que conserva GID y miembros.
4. **Retroceso.** De N a la versión anterior funciona sin pasos extra: las rutas antiguas son enlaces a las nuevas y las rutas reescritas apuntan a ficheros que existen.
5. **Paquete Debian.** N sigue llamándose `atenea` (y el del escritorio `atenea-desktop`), porque una actualización ejecuta `prerm upgrade`, que recuerda qué redes estaban en marcha; con otro nombre y `Conflicts`, dpkg desinstala el viejo con `prerm remove`, que no lo recuerda y deshabilita todas. El nombre pasa a `atenea-one` en N+1. Los artefactos sí se llaman `atenea-one-cli-*` desde N, con el alias `atenea.deb`.
6. **N+1 exige pasar por N.** Si encuentra estado real en una ruta antigua, se detiene y pide instalar antes N. En Debian, el paquete `atenea-one` declara `Breaks: atenea (<< N)`, que hace que dpkg lo rechace sobre la 0.1.45 antes de ejecutar nada, y `Conflicts`/`Replaces: atenea (>= N)` para sustituir a N; N declara a su vez `Conflicts`/`Replaces: atenea-one` para poder volver a ella. Al sustituirse, el `prerm` del paquete saliente recibe `remove in-favour <otro>` y recuerda lo que estaba en marcha como en una actualización.
7. **Se quedan como están:**
   - identificadores de dominio inverso `one.atenea.*` (etiquetas launchd, recibo de `pkgutil`, carpeta y autoarranque del escritorio, aplicaciones móviles): siguen el dominio, no el nombre técnico;
   - formatos y firmas: `AOCF`, `ATV1`, dominios `atenea-one/…`, ALPN `atenea-relay/2`, marca `ATENEA-DESKTOP-VERSION-FLAG-1`;
   - prefijos de token `atsvc_` y `atinv_`, propiedades SBOM `atenea:commit` y `atenea:target`, formato `atenea-audit-snapshot/1`;
   - adaptador Windows `atn_<id8>`, clave de desinstalación `AteneaOne`, uid del panel de Grafana;
   - en el servidor, la base `atenea`, el rol `atenea_app` y la stanza `atenea` de pgBackRest, y los nombres de los volúmenes de Compose (se fijan con `name:` al cambiar el proyecto a `atenea-one`).
   - añadidos al preparar la retirada: el prefijo `ATENEA1` del código de unión, las herramientas MCP `atenea_*` del plugin, la cookie `atenea_oidc` y el dominio `atenea-csrf-v1`, el prefijo `atenea_<interfaz>` de las tablas nftables y las interfaces `atenea<N>` de redes migradas, las rutas dentro de los contenedores que nombran las configuraciones ya generadas, y los scripts `atenea-*.sh` y el `.pkg` `atenea-cli-*` de macOS. Las métricas Prometheus sí pasan a `atenea_one_*` en la retirada. La lista completa, con su motivo, está en `scripts/nombre-permitidos.txt`.
8. **Guardia.** `scripts/check-nombre.py` impide que aparezcan nombres `atenea` nuevos. Durante la transición, los existentes estaban en una lista base que solo se encogía; la versión de retirada la vacía y la quita, y lo que se queda para siempre está en `scripts/nombre-permitidos.txt`.

## Consecuencias

- Durante N conviven dos nombres en cada equipo (comando, enlaces, variables): la documentación de operación usa solo los nuevos y explica los antiguos una vez.
- Un script del operador sigue funcionando en N y avisa; en N+1 rompe. El aviso de N es la única señal: la guía de migración del piloto pide revisar los avisos antes de N+1.
- Los identificadores de las aplicaciones móviles (`one.atenea.spike` y `.spike.tunnel`, App Group, grupo de Keychain, `applicationId`) quedan fuera: cambiarlos equivale a una aplicación nueva, y el sufijo `spike` se quita al publicar en las tiendas.
- **Enmienda del 2026-12-15, nombres internos móviles.** Pasan a `atenea-one`: el crate `atenea-mobile` (ahora `atenea-one-mobile`, con la biblioteca `atenea_one_mobile`, el paquete de Kotlin `uniffi.atenea_one_mobile` y `AteneaOneMobile.xcframework`), los tipos de Swift y Kotlin (`AteneaOnePlugin`, `AteneaOneVpnService`, `AteneaOneViewController`, `AteneaOneApp`, `AteneaOneTunnel`), el nombre del plugin entre la SPA y el nativo (`AteneaOne`), los nombres de hilos y etiquetas de registro, el paquete `@atenea-one/mobile` y las variables de los scripts de compilación y ensayo móviles (`ATENEA_ONE_MAC_SSH`, `ATENEA_ONE_TEAM_ID`, `ATENEA_ONE_BUNDLE_PREFIX`, `ATENEA_ONE_APP_VERSION`, `ATENEA_ONE_APP_BUILD`, `ATENEA_ONE_E2E_*`). Ninguno está instalado ni publicado con ese nombre, así que se cambian sin transición. Se quedan el directorio de datos de Android (`files/atenea/`, con la configuración y la clave sellada de las instalaciones existentes), la interfaz `atenea0`, el nombre visible de la app (`Atenea`) y el esquema de Xcode `AteneaSpike`, que se renombran con los identificadores.
- El material histórico (`docs/superpowers/`, cambios OpenSpec archivados, notas de versiones publicadas) conserva los nombres de su época.

## Sin comprobar

- El orden real de dpkg, launchd, Compose y el instalador de Windows al migrar: se ensaya en laboratorio en las fases 5 a 10 del plan.
