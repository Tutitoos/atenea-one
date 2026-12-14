---
name: "renombrar-a-atenea-one"
description: "El nombre técnico pasa de atenea a atenea-one: versión de transición con nombres nuevos que entiende los anteriores y migra el estado, y versión de retirada"
created_at: "2026-12-13T18:36:39Z"

created_by:
  tool: "omp"
  model:
    name: "Claude Opus"
    version: "5.5"
    reasoning_effort: "low"
---

# Renombrar el nombre técnico a `atenea-one`

## Goal

El producto se llama Atenea One, pero crates, paquetes, comandos, rutas, servicios y variables se llaman `atenea`. Este cambio los pasa a `atenea-one` en dos versiones: la de transición (N) usa los nombres nuevos, entiende los anteriores y migra el estado de cada instalación sin reinscribir; la de retirada (N+1) quita la compatibilidad. El piloto se actualiza sin perder identidades, redes ni datos del servidor.

## Decisions

- ADR: escribir ADR-042 «Nombre técnico `atenea-one` y migración en dos versiones» antes del código (fase 1). Toca dónde viven las claves del dispositivo y cómo se trasladan; ADR-013 §10 (migración de la instancia heredada) y ADR-017 (servicio por red en Windows) siguen aplicando.
- Dos versiones, no una: con una sola, un equipo a medio actualizar o un script del operador rompe sin aviso. Descartado también renombrar solo las instalaciones nuevas: dejaría dos nombres para siempre.
- Nombres nuevos: comando `atenea-one` (crate `atenea-one-cli`), `atenea-one-agent`, `atenea-one-desktop`, `atenea-one-control-plane`, `atenea-one-coordinator`, `atenea-one-relay`; crates `atenea-one-*`; paquetes npm `@atenea-one/*`; variables `ATENEA_ONE_*`; Linux `/etc/atenea-one`, `/var/lib/atenea-one`, `/run/atenea-one`, `/usr/lib/atenea-one`, grupo `atenea-one`, unidades `atenea-one-agent.service` y `atenea-one-network@.service`, interfaces nuevas `atenea-one<N>` (13 caracteres como máximo, cabe en IFNAMSIZ); macOS `/Library/Atenea One/bin` y `/Library/Application Support/Atenea One`; Windows `%ProgramFiles%\Atenea One`, `%ProgramData%\Atenea One`, servicios `AteneaOneNetwork-<id8>` y tuberías `atenea-one-*`. En macOS y Windows las carpetas llevan el nombre visible, como manda cada plataforma.
- Alias `atenea` en N: enlace simbólico en Linux y macOS, copia `atenea.exe` en Windows (un enlace exige privilegios). La CLI detecta que la invocaron como `atenea` y avisa por la salida de error sin cambiar la salida estándar.
- Variables: N lee `ATENEA_ONE_X` y, si falta, `ATENEA_X` con aviso. En los servidores son dos capas `Env::prefixed` de figment, la nueva encima. En CLI, agente, túnel, escritorio y plugin, una función local de pocas líneas por componente (`shortcut:` se borra en N+1, no merece un crate común). Las variables de build y de pruebas (`ATENEA_BUILD_COMMIT`, `ATENEA_TEST_DATABASE_URL`, `ATENEA_E2E_*`…) se renombran sin compatibilidad: no las escribe ningún operador.
- Estado: se mueve con `rename` en el mismo sistema de ficheros (atómico) y la ruta antigua queda como enlace simbólico (unión de directorio en Windows) hasta N+1. Con estado real en las dos rutas la instalación se detiene sin tocar nada. Las rutas absolutas de los `agent.toml` generados y del `agent.toml` principal se reescriben al mover, para que N+1 pueda borrar los enlaces.
- Retroceso de N a 0.1.45: funciona porque las rutas antiguas siguen siendo enlaces a las nuevas y las rutas reescritas apuntan a ficheros que existen.
- Paquete Debian: N sigue llamándose `atenea` (y el del escritorio `atenea-desktop`); el cambio de nombre a `atenea-one` y `atenea-one-desktop` va en N+1. Motivo: con `Conflicts`, dpkg desinstala el paquete viejo con `prerm remove`, que no recuerda qué redes estaban en marcha y deshabilita todas; con el mismo nombre es una actualización (`prerm upgrade`) que sí lo recuerda (`packaging/deb/prerm`). Los artefactos sí pasan en N a `atenea-one-cli-<v>-linux-<arch>.deb`, con el alias `atenea.deb`.
- Grupo Linux: `groupmod -n atenea-one atenea` conserva GID y miembros, así que `status_gid` numérico y los usuarios del grupo siguen valiendo.
- N+1 se niega a instalarse sin pasar por N (en Linux el paquete viejo ya quedó desinstalado por `Conflicts`, pero el estado sigue intacto): migrar dos veces de forma distinta no compensa.
- Se quedan como están, y la guardia de nombres los permite: identificadores de dominio inverso (`one.atenea.*`: launchd, recibo `pkgutil`, carpeta y autoarranque del escritorio, móviles), formatos y firmas (`AOCF`, `ATV1`, dominios `atenea-one/…`, ALPN `atenea-relay/2`, marca `ATENEA-DESKTOP-VERSION-FLAG-1`), prefijos de token `atsvc_` y `atinv_`, propiedades SBOM `atenea:commit` y `atenea:target`, formato `atenea-audit-snapshot/1`, adaptador Windows `atn_<id8>`, clave de desinstalación `AteneaOne`, uid del panel de Grafana, y en el servidor la base `atenea`, el rol `atenea_app` y la stanza `atenea` de pgBackRest (renombrarlos exige ventana, `ALTER` y una copia completa nueva para un nombre que nadie ve).
- Cookie del panel: N emite `atenea_one_session` y acepta `atenea_session`; N+1 solo la nueva (cierra la sesión de quien no haya entrado desde N).
- Fuera de alcance: identificadores móviles (`one.atenea.spike`, App Group, Keychain, crate `atenea-mobile` y su biblioteca), que van en un cambio aparte después de este (opción C); `docs/superpowers/` y las notas de versiones publicadas, que son históricas; el nombre del repositorio y de las imágenes GHCR, que ya es `atenea-one`. Publicar N y N+1, desplegarlas en el piloto e instalarlas en los equipos son entregas aparte con orden expresa; N+1 no se publica hasta que el piloto entero esté en N.

## Phases

### Phase 1: ADR y guardia de nombres

ADR-042 aceptado y una comprobación en `scripts/check.sh` que impide que aparezcan nombres `atenea` nuevos fuera de la lista de permitidos. No cambia ningún comportamiento.

**Contracts**

```text
# CLI
scripts/check-nombre.py            # falla si un fichero supera su recuento de la lista base o aparece uno nuevo
scripts/nombre-baseline.txt        # <recuento> <ruta>; solo se encoge (patrón de scripts/check-allows.py)
scripts/nombre-permitidos.txt      # tokens permitidos para siempre (sección Decisions) y rutas excluidas
```

**Tests**

- `scripts/check-nombre.py --self-test`: cuenta `atenea` y `ATENEA_` que no sigan de `-one`, `_one`, `_ONE` ni `.one`; ignora los tokens permitidos y las rutas excluidas (`docs/superpowers/`, `openspec/changes/archive/`, notas de versión publicadas, código móvil); falla si un recuento sube y si baja sin actualizar la lista base.

- [x] Escribir `docs/architecture/ADR-042-nombre-tecnico-atenea-one.md` con los nombres, la estrategia en dos versiones, la migración de estado, el retroceso y lo que no cambia; enlazarlo en `docs/architecture/README.md`.
- [x] Escribir `scripts/check-nombre.py` siguiendo `scripts/check-allows.py` (lista base que solo se encoge), generar la lista base y engancharlo en `scripts/check.sh`. Añadir la fila en la tabla de convenciones de `AGENTS.md`.
- [x] Verificar con `scripts/check.sh`, más una mutación de control: añadir un `atenea` nuevo en un fichero y comprobar que la guardia falla.
  - `scripts/check.sh` pasa con la guardia enganchada (5111 nombres pendientes en 564 ficheros). Mutación: una línea más con `/usr/bin/atenea` en `docs/operations/release.md` hace fallar la guardia con el fichero, las líneas y el recuento; al quitarla vuelve a pasar. `tests/ci/nombre.sh` prueba además nombre nuevo, ruta excluida, token permitido, recuento que baja y `--shrink`.

### Phase 2: nombres internos

Crates, paquetes npm, scripts, CI y etiquetas locales pasan a `atenea-one`. Nada instalado cambia: los `[[bin]] name` y los textos de `--version` se mantienen hasta la fase 4.

**Contracts**

```toml
# Cargo: crates del workspace (salvo crates/mobile, fuera de alcance)
atenea-one-core, atenea-one-protocol, atenea-one-crypto, atenea-one-identity, atenea-one-policies,
atenea-one-relay-core, atenea-one-nat-traversal, atenea-one-observability, atenea-one-tunnel,
atenea-one-enroll, atenea-one-windows, atenea-one-testpeer, atenea-one-agent, atenea-one-cli,
atenea-one-control-plane, atenea-one-coordinator, atenea-one-relay
```

```json
// npm
"@atenea-one/web", "@atenea-one/site", "@atenea-one/desktop", "@atenea-one/api-client", "@atenea-one/ui-tokens"
```

**Tests**

- Ninguna nueva: el cambio es mecánico y lo cubre `scripts/check.sh` completo (compila, clippy, tests y filtros pnpm).

- [x] Renombrar los paquetes Cargo y sus `[workspace.dependencies]`, y reescribir `use atenea_*` → `use atenea_one_*`. Mantener `[[bin]] name` actuales. Actualizar `scripts/check-pure-crates.py`, `scripts/check.sh` (clippy de `atenea-one-windows`), `deny.toml` si nombra crates y `.github/workflows/*.yml`.
- [x] Renombrar los paquetes npm `@atenea/*` (salvo `@atenea/mobile`) y sus filtros: `scripts/check.sh`, `.github/workflows/pages.yml`, `.github/workflows/release.yml`, `deploy/images/control-plane/Dockerfile`, los `@import` de `@atenea/ui-tokens` en `apps/desktop/app/styles.css` y `apps/site/src/styles/global.css`, `scripts/mobile/*.sh`.
- [x] Renombrar variables de build y pruebas (`ATENEA_BUILD_COMMIT`, `ATENEA_VERSION`, `ATENEA_BIN_DIR`, `ATENEA_WINTUN_DLL` en CI, `ATENEA_TEST_DATABASE_URL`, `ATENEA_REGENERATE_IDENTITY`, `ATENEA_LOAD_*`, `ATENEA_SEALED_TEST_CHILD`), etiquetas locales (`scripts/release/build-local.sh`, `scripts/release/bootstrap.sh`), cachés de build de `deploy/images/*/Dockerfile` y los binarios de `crates/testpeer`.
  - `ATENEA_WINTUN_DLL` la lee el túnel en ejecución: pasa a la fase 3 con las demás de operador. `ATENEA_VERSION` y `ATENEA_BUILD` de `apps/ios` y `scripts/mobile/ios-build.sh` se quedan para el cambio móvil. El secreto `ATENEA_RELEASE_ED25519_PEM` del environment de GitHub queda en la lista de permitidos (cambiarlo es un ajuste del repositorio).
  - Las pruebas de `tests/stack` que compilan una revisión anterior (`rollback-0045.sh`, `upgrade.sh`) eligen el nombre del paquete según la revisión; las `rollback-00xx` más antiguas solo valen para su época y no se adaptan (solo cambian sus variables y etiquetas).
- [x] Actualizar READMEs y documentos vivos que citen esos nombres; encoger la lista base de la guardia.
  - Los informes de ejecuciones pasadas (`caidas-y-leases.md`, `rendimiento-y-presupuestos.md`, `diagnostico-control-plane-escala.md`, `movil-spike-resultados.md` y la evidencia de `stack-produccion.md`) conservan los nombres de su época.
- [x] Verificar con `scripts/check.sh` y, para la integración del control plane, `ATENEA_ONE_TEST_DATABASE_URL=… apps/control-plane/tests/run.sh`.
  - `scripts/check.sh` en verde (831 pruebas Rust, panel, sitio y escritorio); `apps/control-plane/tests/run.sh` con PostgreSQL local, 200 pruebas en verde. Guardia: de 5111 a 3552 nombres pendientes. No comprobado aquí: los jobs `macos`, `windows`, `android`, `desktop` e `infra` (solo CI) ni los laboratorios Docker, que necesitan reconstruir sus imágenes y volúmenes con los nombres nuevos (`atenea-one-lab`, `atenea-one-lab-target`, …).

### Phase 3: variables `ATENEA_ONE_*`

Todas las variables que escribe un operador aceptan el prefijo nuevo; las antiguas siguen valiendo con aviso.

**Contracts**

```rust
// apps/control-plane/src/config.rs, apps/coordinator/src/config.rs, apps/relay/src/config.rs
// Env::prefixed("ATENEA_CP_") y encima Env::prefixed("ATENEA_ONE_CP_"); lo mismo para *_CONFIG y *_FILE.
// apps/cli/src/network.rs, crates/core/src/platform/linux.rs, crates/core/src/run.rs, crates/tunnel/src/windows.rs
fn env_var_os(name_after_prefix: &str) -> Option<std::ffi::OsString>; // ATENEA_ONE_<x>, si no ATENEA_<x> con aviso
```

```go
// apps/desktop/internal/backend/networks.go
func envVar(suffix string) string // ATENEA_ONE_CLI / ATENEA_CLI, ATENEA_ONE_RUN_DIR / ATENEA_RUN_DIR
```

```yaml
# deploy/compose/prod/compose.yaml, infra/ansible/relay-compose/compose.yaml
ATENEA_ONE_BIND_IP: ${ATENEA_ONE_BIND_IP:-${ATENEA_BIND_IP:-0.0.0.0}}
```

**Tests**

- `apps/control-plane/src/config.rs` (pruebas del módulo): solo la antigua, solo la nueva, ambas distintas gana la nueva, y `_FILE` con los dos prefijos. Una sola suite de servidor: coordinador y relay usan la misma construcción.
- `apps/cli` (pruebas de `network.rs`): `ATENEA_ONE_NETWORKS_DIR` gana a `ATENEA_NETWORKS_DIR`.
- `apps/desktop/internal/backend/networks_test.go`: lo mismo para `CLIPath` y `RunDir`.
- `packages/ai-atenea-one/mcp/config.test.ts`: `ATENEA_ONE_AI_URL` y el respaldo `ATENEA_AI_URL`.
- `tests/infra`: `docker compose config` con solo las variables antiguas y con solo las nuevas da el mismo resultado.

- [x] Servidores: segunda capa figment con prefijo `ATENEA_ONE_` y aviso por cada variable antigua usada (con `tracing`, como el resto de avisos de arranque).
  - El respaldo y los avisos de los tres servidores están en `atenea_one_observability::env`, que ya comparten; no merecía tres copias.
- [x] CLI, agente, túnel, escritorio y plugin: función local de respaldo con comentario `shortcut: se borra en N+1`.
  - La CLI, el agente, el escritorio y el plugin avisan por la salida de error (el agente lee `ATENEA_ONE_LOG` antes de configurar el registro); el túnel, con `tracing`.
- [x] Compose, `.env.example`, `infra/ansible` (`env.j2`, `relay-compose`, `apply.yml`) y documentación de operación con los nombres nuevos y el respaldo anidado.
  - Las variables de contenedor van con los dos nombres en la versión de transición: la imagen nueva lee `ATENEA_ONE_*` y la anterior, a la que vuelve un retroceso de Ansible, `ATENEA_*`. Por lo mismo, los `ENV` de las imágenes (`deploy/images/*/Dockerfile`) siguen con el nombre antiguo hasta la retirada: con el nuevo, el valor por defecto de la imagen ganaría a un `ATENEA_CP_*` que fijara el operador. `env.j2` no cambia: escribe los nombres que trae el inventario.
  - La guardia de nombres sube a mano en los ficheros con esta compatibilidad (lista base, `AGENTS.md`); la fase 11 la quita.
- [x] Verificar con `scripts/check.sh` y `tests/infra/run.sh`.
  - `scripts/check.sh` en verde (834 pruebas Rust, panel, sitio, escritorio); `tests/infra/compose-env.sh` (nuevo, en el job `infra` de CI) da el mismo `docker compose config` con las variables antiguas y con las nuevas. Mutaciones de control: invertir las capas figment hace fallar la prueba del control plane, preferir la antigua en la CLI hace fallar `apps/cli/tests/variables.rs`, y quitar el respaldo de `ATENEA_BIND_IP` hace fallar `compose-env.sh`. `tests/infra/run.sh` necesita las imágenes del laboratorio: lo cubre el job `infra` de CI. Sin comprobar aquí: el túnel en Windows (`ATENEA_ONE_WINTUN_DLL`, job `windows`).

### Phase 4: binarios y comando `atenea-one`

La CLI, el agente y los servidores se llaman `atenea-one*`, `--version` imprime el nombre nuevo y el comando `atenea` queda como alias con aviso. Las carpetas de instalación todavía no cambian. El escritorio cambia de binario en la fase 8, junto con su arranque al iniciar sesión, que apunta a la ruta del binario.

**Contracts**

```rust
// crates/core/src/versions.rs
impl Component { pub fn binary(self) -> &'static str } // "atenea-one-agent" | "atenea-one" (el escritorio, en la fase 8)
// rutas fijas: /usr/bin/atenea-one, /Library/Atenea/bin/atenea-one, %ProgramFiles%\Atenea\atenea-one.exe (las carpetas cambian en las fases 5-7)
```

```text
# apps/cli: invocada como `atenea` (nombre del ejecutable sin extensión) → aviso en la salida de error, misma salida estándar y código
```

**Tests**

- `crates/core/src/versions.rs`: `the_version_line_has_one_strict_shape` con los prefijos nuevos; una línea con el prefijo antiguo se descarta.
- `apps/cli/tests` (prueba de proceso): ejecutar el binario copiado como `atenea` y como `atenea-one` con `--version` y `status` da la misma salida estándar y código; solo el primero escribe el aviso.
- `tests/packaging/in-container.sh`: tras instalar el `.deb`, `atenea-one --version`, `atenea --version` y el agente arrancan; las unidades apuntan a `/usr/bin/atenea-one-agent`.

- [x] Cambiar `[[bin]] name` y `print_version` de agente, CLI, control plane, coordinador y relay; el escritorio en `apps/desktop` y `.github/workflows/ci.yml`; los asertos de `.github/workflows/release.yml` y `scripts/release/build-local.sh`; `deploy/images/*/Dockerfile` (`/usr/local/bin/atenea-one-*`).
  - El escritorio pasa a la fase 8 (ver arriba). `release.yml` también corrige las raíces del SBOM, que la fase 2 dejó con los nombres de crate antiguos.
- [x] `crates/core/src/versions.rs`: binarios y rutas fijas nuevos. `apps/desktop/internal/backend/networks.go` y `paths_windows.go`: ruta por defecto de la CLI; `trust_windows.go`: ruta de confianza.
- [x] Alias: `packaging/deb/build.sh` (enlace `/usr/bin/atenea`), `packaging/macos/build-pkg.sh` (enlace), `packaging/windows/installer.nsi` (copia `atenea.exe`); aviso en `apps/cli/src/main.rs` sin `eprintln!` (el mecanismo de mensajes que ya usa la CLI).
  - El mecanismo de mensajes de la CLI es `eprintln!` (permitido en todo el crate), así que el aviso lo usa. Windows instala además `atenea-agent.exe`: es el binario de los servicios de red ya creados hasta que la fase 7 los recree.
- [x] Unidades systemd, `packaging/systemd/network-agent`, scripts launchd y `installer.nsi`/`installer-ops.ps1` apuntan a los binarios nuevos; `packaging/desktop` (`.desktop`, `nfpm.yaml`, `check-version.sh`); `apps/desktop/app/lib/wizard.ts` acepta `atenea-one-cli-*.deb` y `atenea-cli-*.deb`. Artefactos de release `atenea-one-cli-*` y `atenea-one-desktop-*` con el alias `atenea.deb`; `scripts/release/manifest.py` y `sbom.py`.
  - `wizard.ts` enseña solo `atenea-one-cli-*.deb`: es lo que publica esta versión. `packaging/desktop` y `atenea-one-desktop-*` van con el binario del escritorio (fase 8). `manifest.py` y `sbom.py` no cambian: clasifican por sufijo. La parte interna del `.pkg` de macOS sigue llamándose `atenea-cli-*.pkg` (no se publica suelta).
- [x] `tests/network-lab/*.sh`, `tests/packaging`, `tests/macos`, `tests/windows` con los nombres nuevos; documentación de instalación.
  - También `tests/load` (los nombres de proceso, `comm`, se truncan a 15 caracteres: `atenea-one-agen`), `tests/backup`, `tests/infra` y `tests/stack`; los ensayos que compilan una revisión anterior (`rehearsal-images.sh`, `upgrade.sh`, `rollback-0045.sh`, `e2e-mixed.sh`) usan el nombre de cada época.
- [x] Verificar con `scripts/check.sh`, `tests/packaging/run.sh` y el job `desktop`/`windows`/`macos` de CI en la PR. Anotar lo que solo cubre CI.
  - `scripts/check.sh` en verde (835 pruebas Rust, panel, sitio, escritorio), `go test` del escritorio, `apps/cli/tests/alias.rs` (mutación de control: sin detección del alias falla) y `tests/packaging/run.sh` con el `.deb` real en systemd, que comprueba además el alias, su aviso y que la unidad lanza `atenea-one-agent`. Para correrlo aquí hubo que usar la toolchain instalada en `atenea-one-lab` (1.100.1, no la 1.99.1 fijada) y limitar ShellCheck a errores: la imagen nueva de `tests/packaging/Dockerfile` trae un ShellCheck que avisa en `network-agent`, `multi-network.sh` y `migrate-legacy.sh` sin relación con este cambio. Solo en CI: macOS (`.pkg` con el enlace), Windows (instalador con `atenea.exe` y `atenea-agent.exe`) y la release.
### Phase 5: Linux con rutas, unidades e interfaces nuevas

Un Linux con 0.1.45 se actualiza a N y queda con `/etc/atenea-one`, `/var/lib/atenea-one`, `/run/atenea-one`, grupo `atenea-one`, `atenea-one-agent.service` y `atenea-one-network@<id>`, las mismas redes en marcha y las rutas antiguas como enlaces.

**Contracts**

```sh
# packaging/deb/migrate-names (instalado en /usr/lib/atenea-one/, llamado desde postinst; ROOT para pruebas)
migrate-names [--root DIR]   # 0: migrado o ya migrado; 1: estado real en las dos rutas, nada cambiado
# mueve /etc/atenea y /var/lib/atenea, deja enlaces, reescribe prefijos de ruta en agent.toml,
# groupmod -n atenea-one atenea, traduce atenea-network@X → atenea-one-network@X (habilitada si lo estaba)
```

```text
# tmpfiles.d: L /run/atenea - - - - /run/atenea-one
# apps/cli/src/network.rs: interfaz libre atenea-one<N>, N mínimo con atenea-one<N> libre (las atenea<N> migradas no cuentan)
```

**Tests**

- `tests/packaging/migrate-names.sh` (nuevo, sin systemd, en un `ROOT` temporal): estado 0.1.45 sintético → migrado con enlaces y rutas reescritas; segunda ejecución sin cambios; corte tras el `rename` → completa; estado real en las dos rutas → código 1 sin cambios.
- `tests/packaging/upgrade-rename.sh` (nuevo, con systemd y dpkg reales; patrón de `tests/packaging/migrate-legacy.sh`): instalar el `.deb` 0.1.45 publicado, unirse a dos redes y parar una, instalar N → una activa y otra parada con los nombres nuevos y el mismo id de dispositivo; `atenea-one status --socket /run/atenea/<id8>/status.sock` responde; reinstalar 0.1.45 → sigue en marcha.
- `apps/cli` (pruebas de asignación de interfaz, predicado inyectado como en las actuales): con `atenea0` ocupada elige `atenea-one0`; con `atenea-one0` y `atenea1` ocupadas elige `atenea-one1`.

- [x] `packaging/deb/migrate-names` y su llamada en `postinst` antes de `daemon-reload`; `postinst` lee los ficheros de traspaso con los nombres antiguos (los escribe el `prerm` de 0.1.45) y los nuevos. Nota: los ficheros de traspaso conservan su nombre (`/run/atenea-network.restart-after-upgrade`, `/run/atenea-agent.restart-after-upgrade`) y el `prerm` de N escribe en ellos los nombres de unidad de 0.1.45, que `postinst` traduce: así el retroceso a 0.1.45 arranca las mismas redes y no quedan listas viejas con otro nombre. Las rutas `/run/atenea/…` de los `agent.toml` no se reescriben (0.1.45 no puede escribir en `/run/atenea-one` con `ProtectSystem=strict`); `/run/atenea` es un enlace (`L+` en tmpfiles.d) que el `prerm` de N quita, porque el lanzador de 0.1.45 rechaza un padre enlazado. Los dropins antiguos se conservan para el retroceso. Fase 11: leer esos traspasos, reescribir `/run/atenea/` y borrar dropins antiguos.
- [x] Unidades `atenea-one-agent.service` y `atenea-one-network@.service` (rutas, `Group=atenea-one`, `RuntimeDirectory=atenea-one`), `tmpfiles.d`, `prerm`/`postrm` con nombres nuevos; `packaging/deb/build.sh` (rutas de instalación, doc, ejemplo `agent.toml` con `interface = "atenea-one0"`). Nota: la documentación sigue en `/usr/share/doc/atenea` porque el paquete se llama `atenea` hasta N+1.
- [x] CLI y agente con las rutas por defecto nuevas (`apps/cli/src/network.rs`, `network_service.rs`, `crates/core`), validación de interfaz en `crates/core/src/config.rs` que admite `atenea<N>` y `atenea-one<N>`, y asignación de interfaz nueva. Nota: la validación admite `-` salvo al principio; `crates/core` no tenía rutas por defecto; el escritorio (Go) sigue leyendo `/run/atenea`, que resuelve, hasta la fase 8.
- [x] `docs/operations/instalacion-linux.md`: rutas nuevas, enlaces temporales y retroceso (también `redes-multiples-cli.md`, `router-de-subred.md`, `soporte-limites-y-recuperacion.md`, auditoría y `apps/agent/README.md`). El sitio público se actualiza con la guía del piloto (fase 10): las rutas antiguas siguen valiendo en N.
- [x] Verificar con `scripts/check.sh`, `tests/packaging/run.sh` (incluye los dos ensayos nuevos) y anotar qué no se probó en un equipo real. Nota: el laboratorio corrió en Docker con systemd como PID 1 (imagen local de Rust 1.100.1 y ShellCheck limitado a errores por avisos previos en `network-agent`, `multi-network.sh` y `migrate-legacy.sh`). La vuelta a 0.1.45 sacó a la luz que su `StateDirectory=atenea` rechaza un enlace; el `prerm` de N devuelve el estado a `/var/lib/atenea` y las habilitaciones a sus nombres al volver atrás. Sin probar en un equipo real ni con un reinicio del sistema (el enlace de `/run/atenea` lo repone tmpfiles.d al arrancar).

### Phase 6: macOS con rutas nuevas

Un Mac con 0.1.45 se actualiza con la suite N: binarios en `/Library/Atenea One/bin`, estado en `/Library/Application Support/Atenea One`, mismas etiquetas launchd y recibo, redes en marcha.

**Contracts**

```sh
# packaging/macos/postinstall: misma lógica que migrate-names (mover, enlazar, reescribir rutas), con launchctl bootout/bootstrap
# /etc/paths.d/atenea-one; /var/run/atenea-one; /var/log/atenea-one-agent.log
```

**Tests**

- `tests/macos/test_migrate_names.py` (nuevo, `ROOT` temporal, patrón de `tests/macos/test_run_dir.py`): migración, repetición, corte y conflicto.
- Job `macos` de CI: `tests/macos/run.sh` con la suite N instalada sobre un estado 0.1.45 sintético.

- [x] `packaging/macos/build-pkg.sh`, `build-suite-pkg.sh`, `postinstall`, `atenea-launchd.sh`, `atenea-network.sh`, `atenea-uninstall.sh` (desinstala ambas rutas), `one.atenea.agent.plist`; `apps/cli/src/network.rs` y `network_service.rs` (rutas macOS); `crates/core/src/versions.rs` (ruta fija macOS). Nota: la migración vive en `packaging/macos/migrate-names` (va en los scripts del `.pkg` junto a `postinstall`, que la llama primero con `--check` para no parar nada si hay estado en las dos rutas); también deja `/Library/Atenea` como enlace y borra `/etc/paths.d/atenea`; los lanzadores crean el enlace `/var/run/atenea` (se vacía al reiniciar). A diferencia de Linux, los `agent.toml` sí pasan a `/var/run/atenea-one`: macOS no tiene vuelta automática a 0.1.45 (su lanzador rechaza rutas con enlaces). `build-suite-pkg.sh` no necesitó cambios (reutiliza el componente); `check-suite-pkg.sh` compara también `migrate-names`. La ruta de la CLI y el directorio de runtime del escritorio (`apps/desktop/internal/backend/networks.go`, también el de Linux) se adelantan aquí porque los binarios cambian de sitio en esta fase; como la ruta lleva un espacio, las órdenes elevadas del escritorio ponen el CLI entre comillas simples (`shellCLI`).
- [x] `docs/operations/instalacion-macos.md` (y las rutas macOS de `redes-multiples-cli.md`, `instalacion-escritorio.md`, auditoría y `apps/agent/README.md`).
- [x] Verificar con `scripts/check.sh`, `tests/macos` en local con Python y el job `macos` de CI. La prueba en el Mac del piloto es instalación: entrega aparte. Nota: en Linux solo corren `test_migrate_names.py` y `test_smoke.py` (el resto usa el `stat` de BSD); la aceptación privilegiada de CI (`smoke.py`) convierte el estado en marcha a uno 0.1.45 sintético con un lanzador antiguo en marcha y comprueba que el `postinstall` lo migra y relanza. No hay `.pkg` 0.1.45 real instalado en la prueba.

### Phase 7: Windows con rutas y servicios nuevos

El instalador N sobre 0.1.45 mueve `%ProgramData%\Atenea` y `%ProgramFiles%\Atenea` a `Atenea One` (uniones en las antiguas), sustituye cada `AteneaNetwork-<id8>` por `AteneaOneNetwork-<id8>` en el mismo estado, y las tuberías pasan a `atenea-one-*`.

**Contracts**

```powershell
# packaging/windows/installer-ops.ps1
function Move-AteneaState { }       # 0 migrado o ya migrado; error con las dos rutas si ambas tienen estado real
function Rename-NetworkServices { } # recuerda Running/Stopped e inicio, recrea con la CLI nueva, borra el antiguo
```

```text
# tuberías: \\.\pipe\atenea-one-control, \\.\pipe\atenea-one-status, \\.\pipe\atenea-one-<ShortID>-status
```

**Tests**

- `tests/windows/installer-checks.ps1`: estado 0.1.45 sintético registrado con el patrón de `tests/windows/register-legacy.ps1` → tras instalar N, servicios nuevos en el mismo estado, antiguos borrados, uniones presentes; segunda instalación sin cambios; desinstalar limpia ambos nombres.

- [x] `installer.nsi` (`InstallDir`, `APP_NAME` técnico, clave `AteneaOne` sin cambio), `installer-ops.ps1` (regex de servicios con ambos prefijos, migración), `apps/cli/src/network_windows.rs` (rutas y prefijo de servicio), `crates/enroll/src/lib.rs`, `crates/windows/src/security.rs` y `apps/desktop/internal/backend/networks.go` (tuberías), `apps/desktop/internal/backend/result.go`. Nota: la migración es la acción `Migrate` (la lanza el instalador siempre, también sin entrada de desinstalación, tras `Stop` y antes de `Prepare`); los servicios nuevos se crean con `New-Service` y la línea de órdenes exacta de la CLI (que `up` verifica), el mismo inicio y el disparador de primera IP, y `Start` traduce los nombres anteriores; `AteneaAgent` conserva su nombre pero pasa a las rutas nuevas (una unión no pasa `check_trusted_binary`); `atenea-agent.exe` deja de instalarse. `security.rs` solo tenía nombres de tubería de sus pruebas, sin cambio. Las rutas del CLI y del resultado de la aplicación (`paths_windows.go`, `trust_windows.go`) y `versions.rs` también pasan a «Atenea One».
- [x] `docs/operations` de Windows y `apps/agent/README.md` (también `instalacion-escritorio.md` y `release.md`).
- [x] Verificar con `scripts/check.sh` (target msvc si está instalado) y el job `windows` de CI. Nota: el job `windows` de #562 instaló el `.exe` 0.1.45 publicado y migró la heredada y dos redes (`MIGRACION DESDE 0.1.45: OK`); sin probar en un Windows real.

### Phase 8: escritorio

El escritorio actualizado conserva historial, nombres locales, última sección y arranque al iniciar sesión apuntando al binario nuevo.

**Contracts**

```typescript
// apps/desktop/app/lib/history-store.ts, names.ts, section.ts
// claves atenea-one.history.v1, atenea-one-names, atenea-one.section; si falta la nueva, se copia la antigua y se borra
```

```go
// apps/desktop/internal/autostart: al arrancar con autoarranque activo, reescribe la entrada (misma ruta one.atenea.desktop) al ejecutable actual
```

**Tests**

- `apps/desktop/app/lib/*.test.ts`: clave antigua presente → valor en la nueva y antigua borrada; ambas → gana la nueva.
- `apps/desktop/internal/autostart/autostart_test.go`: entrada que apunta a `atenea-desktop` → reescrita a `atenea-one-desktop`, una sola entrada.

- [x] Migración de claves de `localStorage` y `sessionStorage` (`apps/web/app/sharing.tsx`, `panel.tsx`: clave nueva, la antigua es efímera y no se migra). Nota: `apps/desktop/app/lib/storage-key.ts` adopta y borra la clave anterior al cargar cada módulo; también pasan la red elegida (`atenea-one.network`), el filtro de dispositivos y el evento interno `atenea-one:buscar`.
- [x] Binario `atenea-one-desktop` (venía de la fase 4): `apps/desktop` (`buildinfo.Name`, `go build -o`), `crates/core/src/versions.rs` (`Component::Desktop` y sus rutas fijas), `packaging/desktop` (`nfpm.yaml`, `check-version.sh`, `.desktop`, icono), `installer.nsi` (acceso directo) y `release.yml`/`ci.yml`; el instalador de Windows y el paquete de macOS quitan `atenea-desktop.exe` y el ejecutable antiguo del `.app`. Nota: no se quitan en N; quedan como alias (enlace en el `.deb`/`.rpm` y en el `.app`, copia en Windows) porque la entrada de inicio de sesión de la versión anterior los cita y la aplicación solo la reescribe al arrancar; se retiran en la fase 11. Los nombres de los artefactos (`atenea-desktop-<v>-*`) y del paquete Linux no cambian hasta N+1.
- [x] Reescritura de la entrada de autoarranque; `.desktop` e icono `atenea-one-desktop` en `packaging/desktop/linux`. Nota: `autostart.Refresh` reescribe la entrada solo si existe; `app.CanonicalExe` resuelve enlaces y uniones y cambia el alias por el ejecutable nuevo.
- [x] Verificar con `scripts/check.sh` y el job `desktop` de CI; abrir el escritorio en Linux con un perfil que tenga las claves antiguas. Nota: CI de #563 en verde en todos los jobs; la lectura de las claves antiguas la cubren los tests de `storage-key.ts`. No se abrió el escritorio con un perfil antiguo real, ni en macOS o Windows reales, ni se probó el `.dmg` de release.

### Phase 9: servidor

Desplegar N sobre la pila existente conserva base de datos, certificados, estado de dex y copias. Proyecto Compose, directorio, unidad, variables Ansible, cliente OIDC y cookie pasan a `atenea-one`.

**Contracts**

```yaml
# deploy/compose/prod/compose.yaml
name: atenea-one
volumes:
  pgdata: { name: atenea_pgdata }        # nombres fijos de los volúmenes existentes
  caddy-data: { name: atenea_caddy-data }
  atenea-one-state: { name: atenea_atenea-state }
```

```yaml
# infra/ansible: atenea_one_* con valor por defecto tomado de atenea_* (p. ej. atenea_one_stack_dir: "{{ atenea_stack_dir | default('/opt/atenea-one') }}")
# rol atenea_one_stack; unidad atenea-one-stack.service (retira atenea-stack.service); nftables inet atenea_one_host con destroy de atenea_host
```

```rust
// apps/control-plane/src/auth.rs: emite atenea_one_session; acepta atenea_session y la sustituye en la siguiente respuesta
```

**Tests**

- `apps/control-plane/tests` (integración con PostgreSQL, junto a las de sesión existentes): petición con `atenea_session` válida → 200 y `Set-Cookie: atenea_one_session`; cierre de sesión borra las dos.
- `tests/infra`: `docker compose config` de N resuelve los mismos nombres de volumen que 0.1.45; `ansible-playbook --check` del inventario de ejemplo con variables antiguas y nuevas.
- `tests/backup` y `tests/stack`: copia y restauración sobre la pila N con la stanza `atenea`.

- [x] Compose prod y relay con `name: atenea-one` y volúmenes con nombre fijo; `ATENEA_RUNTIME_DIR`/`atenea_one_stack_dir` por defecto `/opt/atenea-one` y tarea de `upgrade.yml` que mueve `/opt/atenea` si existe (conservando permisos de `secrets/`).
- [x] Rol y variables Ansible, unidad del host, `sudoers.d`, drop-in de sshd y tabla nftables con retirada de los antiguos.
- [x] Cliente OIDC `atenea-one-control-plane` en `deploy/compose/dev/dex.yaml`, `deploy/compose/prod/bootstrap.py` y compose; cookie de sesión.
- [x] `docs/operations/infraestructura.md`, `copias-y-recuperacion.md` y READMEs del servidor.
- [x] Verificar con `scripts/check.sh --completo` y `tests/infra/run.sh`, `tests/stack`, `tests/backup` sobre una pila 0.1.45 de laboratorio actualizada a N. Nota (#564): `scripts/check.sh`, integración del control plane, `tests/infra/run.sh` (despliega la infraestructura de `v0.1.45` y la migra con variables antiguas, mismo clúster PostgreSQL) y `tests/stack/run.sh` en verde, y CI verde. No se ejecutaron `--completo` ni `tests/backup` (sin cambios), ni el retroceso de `upgrade.yml` en el primer salto 0.1.45 → N.

### Phase 10: ensayo completo y guía del piloto

Guía de actualización del piloto y ensayo de punta a punta en laboratorio: servidor 0.1.45 → N, relay, Linux con dos redes, retroceso y vuelta a N.

**Tests**

- `tests/network-lab/upgrade-rename.sh` (nuevo, patrón de `tests/network-lab/lab.sh`): pila y dos pares 0.1.45 con tráfico; actualizar servidor, relay y pares a N; el tráfico vuelve sin reinscribir; un par retrocede a 0.1.45 y sigue conectado.

- [x] Escribir `docs/operations/migracion-atenea-one.md`: orden (servidor con copia verificada, relay, Linux, Mac, Windows; el iPhone no cambia), comprobaciones de cada paso, retroceso y requisito de N antes de N+1. Sin nombres ni direcciones reales.
- [x] Ensayo en laboratorio y resultados en la guía.
- [ ] Verificar con `scripts/check.sh` y el ensayo. Publicar N, desplegarla e instalarla son entregas aparte.

### Phase 11: retirada (N+1)

Solo cuando el piloto entero esté en N. Quita alias, lecturas de variables antiguas, enlaces, uniones, cookie antigua y ficheros de traspaso antiguos, y renombra los paquetes Linux.

**Contracts**

```text
# Debian: paquetes atenea-one (Conflicts/Replaces/Provides: atenea) y atenea-one-desktop (Depends: atenea-one (= v); Conflicts/Replaces: atenea-desktop)
# preinst de N+1 (Linux), instalador macOS y Windows: estado real en la ruta antigua → se detiene y pide instalar antes N
```

**Tests**

- `tests/packaging/upgrade-rename.sh`: N → N+1 borra `/etc/atenea`, `/var/lib/atenea`, `/run/atenea` y `/usr/bin/atenea`, redes en marcha; 0.1.45 → N+1 se detiene con el mensaje y el estado intacto.
- Las suites de variables de la fase 3 pasan a comprobar que la variable antigua se ignora con aviso.
- `tests/macos` y `tests/windows`: N → N+1 sin uniones ni enlaces; salto directo rechazado.

- [ ] Borrar las funciones de respaldo de variables, la segunda capa figment (cambiar el aviso a «ignorada»), las variables de contenedor antiguas de Compose y Ansible (los `ENV` de las imágenes pasan al nombre nuevo), el alias, los enlaces y uniones (los borra el instalador), la cookie antigua y los ficheros de traspaso antiguos.
- [ ] Renombrar los paquetes Debian; quitar el artefacto `atenea.deb` y la aceptación de `atenea-cli-*.deb` en `wizard.ts`.
- [ ] Vaciar la lista base de la guardia; dejar solo `scripts/nombre-permitidos.txt`. Actualizar ADR-042 (estado) y la documentación de operación.
- [ ] Verificar con `scripts/check.sh`, `tests/packaging/run.sh` y los jobs `macos`, `windows` y `desktop` de CI.

## Next step

Ejecuta `/openspec-apply-change` para implementar la primera fase.
