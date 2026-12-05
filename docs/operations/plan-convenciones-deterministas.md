<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Plan: convenciones deterministas y cierre de ADR-038

Estado: fases 0 a 2 hechas el 2026-12-04; el resto, pendiente. Una fase por rama y PR; nada se publica ni se despliega sin orden expresa.

**Meta.** Que las convenciones que hoy solo viven en la cabeza de quien las conoce las compruebe una máquina (`scripts/check.sh`, el mismo que CI), y cerrar lo que ADR-038 dejó como "no comprobado".

**Origen.** Tres vídeos de CodelyTV: OpenSpec, esquema propio de OpenSpec y la skill `deterministify` en modo convenciones. Buena parte ya estaba aplicada antes de este plan:

| Idea | Estado |
|---|---|
| Spec viva + plan por fases | Hecho: `openspec/` con el esquema `atenea-spec-plan` (ADR-038) |
| Lints de Rust (`unwrap`, `print`, `dbg`, `todo`) | Hecho: `[workspace.lints.clippy]` y `clippy.toml` |
| Crates puros sin tokio | Hecho: `scripts/check-pure-crates.py` |
| Panel: sin `fetch` directo, `domain.ts` sin React | Hecho: `apps/web/eslint.config.js` |
| Crates de WireGuard vetados | Hecho: `[bans]` de `deny.toml` |
| `no-explicit-any`, `ban-ts-comment` | Ya incluidos en `typescript-eslint` recommended |

## Fase 0: línea base (hecha)

Medida sobre `origin/main` (`0accb99`) en un worktree limpio, el 2026-12-04. Los conteos de Rust excluyen `tests/`, `examples/`, `tests.rs`, `*_tests.rs`, `crates/testpeer` y todo lo que sigue al primer `#[cfg(test)]` de cada fichero; son aproximados.

| Medida | Valor |
|---|---|
| `unwrap()` en producción | 125 (51 en `crates/core/src/relay.rs`, 33 en `crates/core/src/platform/private_files.rs`, 17 en `crates/core/src/state.rs`; algunos son `testutil` y no producción) |
| `expect(` en producción | 89 (21 en `apps/coordinator`, 18 en `crates/core`, 15 en `crates/relay-core`) |
| `panic!` en producción | 0 |
| `println!`/`eprintln!` en producción | 40 (20 en `apps/cli/src/network_windows.rs`, 7 en `apps/cli/src/issue.rs`; el resto en los `main.rs`) |
| `#[allow(...)]` | 34, de ellos 20 `clippy::` |
| `eslint-disable` en `apps/web/app` | 0 |
| `px` frente a `rem` en `apps/web/app` | 236 frente a 23 (sin separar tokens de uso directo) |

Los 125 `unwrap` y 40 `println!` conviven con `unwrap_used` y `print_*` en deny: pasan porque están en binarios o módulos exentos (`#![allow]`) o dentro de bloques de prueba que el conteo no separa. Hay que revisar cuáles son silenciamientos reales antes de la Fase 2.

**Resultado de `scripts/check.sh` sobre `main`:** verde, 63 s, exit 0, con `/usr/sbin/bash scripts/check.sh` (Rust ya compilado, 226 tests del panel en 4 s).

Dos fallos vistos al principio no eran del repositorio:

- `tests/mobile/ios-build-check.sh` fallaba 6 casos al lanzarlo desde la shell integrada del agente: allí `command -v awk` devuelve `awk` (un builtin) y `make_path` crea enlaces `awk -> awk` rotos, así que el falso `ssh` no encuentra `awk` y la comprobación de disco da 0. Con bash real pasa entero. El test supone que `command -v` devuelve una ruta.
- `app/screens.test.tsx > valida el prefijo de origen…` agotó los 5 s una vez, en una ejecución de 15 s (carga alta de la máquina). Solo, tarda 0,4 s; en 3 ejecuciones aisladas y 2 de la suite entera pasó. No se tocó.

**Tareas de referencia** para comparar tiempo y calidad: definidas, con su protocolo y la línea base del flujo actual, en [tareas-de-referencia.md](tareas-de-referencia.md).

## Fase 1: correcciones baratas (hecha)

- `AGENTS.md`: la regla de repositorio público decía que `check-docs.py` no estaba en `check.sh`; sí lo está.
- `AGENTS.md`: nueva regla para que las skills de superpowers escriban en `openspec/` en las features de ADR-038 y no en `docs/superpowers/`.

## Fase 2: cobertura de lints Rust (hecha)

- [x] `crates/windows`: copia las reglas de clippy del workspace en su `[lints.clippy]` (no puede usar `workspace = true`: su `unsafe_code` es `deny`, no `forbid`). Sin ocurrencias en su código; solo lo revisa el job `windows` de CI, no se compiló aquí.
- [x] `crates/mobile`: `[lints.clippy]` con las reglas del workspace y sin `unsafe_code` (UniFFI, ADR-035). El código generado no dispara nada; los dos tests de integración llevan `#![allow(clippy::unwrap_used)]` con motivo.
- [x] `expect_used`: como `-D warnings` convierte un `warn` en error, va como trinquete (`scripts/check-expect.sh`, límite en `scripts/expect-used.limit`; prueba en `tests/ci/expect-ratchet.sh`). Cuenta `--all-targets`: incluye `testpeer`, ejemplos y ayudantes de `tests/`. El límite fue 134 al medirlo, 137 tras fusionar `main` y 197 tras #353, que migró `unwrap` a `expect` con mensaje en `core/relay` y `apps/relay`: el trinquete no distingue un `expect` nuevo de un `unwrap` migrado, así que mide mal ese progreso.
- [x] Revisados `core/relay.rs`, `private_files.rs` y `state.rs`: los `unwrap` eran de módulos de prueba o de un `#![allow]` con motivo (el de `relay.rs` y `apps/relay`, que #353 ya quitó migrándolos a `expect` con mensaje). Sin más cambios.
- Verificar: `sh tests/ci/expect-ratchet.sh`, `cargo clippy --workspace --all-targets --locked -- -D warnings` y `scripts/check.sh`.

## Fase 3: `deterministify` en modo convenciones (hecha)

Dos pasadas independientes del método de la skill sobre el mismo código, una en #350 (reglas de `#[allow]`, `fs::rename`, mutex, `safeParse`, `ActionForm`, `PageHeader`, `workspace.dependencies`, tipos `*Error`) y esta, con tres áreas minadas por separado (web, servidor Rust, cliente Rust; ~6 semanas y 974 commits de historial). Coincidieron en `workspace-deps` con la misma lista base de 20; esta pasada aportó dos reglas más y la instalación de la skill.

- [x] Skill leída (sin red ni ejecución remota) e instalada sin cambios en `.agents/skills/deterministify` con enlace en `.claude/skills/`. Su `SKILL.md` declara `license: MIT` (Codely), pero el repositorio de origen no tiene fichero LICENSE; el commit de origen está en `UPSTREAM.md`.
- [x] `uuid-v7`: los ids de entidad del control plane con `Uuid::now_v7()`. `scripts/check-uuid-v7.py`, prueba `tests/ci/uuid-v7.sh`. La lista base tuvo 2 sitios (`users.id` en `accounts.rs` y `auth.rs`): se revisaron, eran ids de entidad y pasaron a v7, así que la lista quedó vacía.
- [x] Estado de carga del panel con `<Status>` y no con un ternario sobre `isPending`: selector en `eslint.config.js`, 2 sitios de `join-network.tsx` en `eslint-suppressions.json`. Prueba: `apps/web/app/eslint-convenciones.test.ts`.
- [x] Sin ganador, no se propone regla: ubicación de tests, `.get` frente a `try_get` de sqlx, idioma de los nombres de test, `refetch` frente a `invalidateQueries`, alias frente a `var(--color-*)` en `styles.css`.
- [x] px frente a rem: fuera de alcance por decisión; sin regla.

## Fase 4: cerrar lo pendiente de ADR-038 (hecha, con límites)

La feature fue `notas-de-dispositivo` (API y panel, 2 fases), que ya estaba hecha con OpenSpec (PR #341): esta fase la revisó a posteriori, no la ejecutó de nuevo.

- [x] Feature con API y panel y dos fases con el flujo OpenSpec completo: la de #341 (spec, plan, apply por fases, archive). El esquema no necesitó cambios.
- [x] `verify`: aplicado a mano con la plantilla de la skill; no se activó el perfil porque `openspec config profile` escribe la configuración global. Cuatro hallazgos y las cinco pruebas de la API pasando con PostgreSQL real, en ADR-038.
- [x] Líneas de documentación frente a código: 207 frente a 263 de producción y 330 de pruebas (ADR-038).
- [ ] Tiempo frente al flujo anterior: sin dato. Sin línea base de la misma feature con el flujo antiguo, medirlo exigiría repetir una feature con cada flujo.
- [x] ADR-038 actualizado: se mantiene, con un ajuste en la línea de verificación de la plantilla del plan.

## Fase 5: mantenimiento (en marcha, sin fecha de fin)

Cada PR de deuda quita silenciamientos y no añade: las listas base y el límite de `expect` solo bajan, y `check.sh` falla si crecen o si una entrada ya no hace falta.

Cada trimestre, con `python3 scripts/report-silences.py`:

1. Anotar abajo las cifras y compararlas con el trimestre anterior.
2. Repetir las tareas de [tareas-de-referencia.md](tareas-de-referencia.md) y comparar con la línea base.
3. Revisar la regla más silenciada: arreglar el código, afinar la regla o quitarla. Una regla que se silencia más de lo que ayuda sobra.
4. Buscar convenciones nuevas con `deterministify` (solo las que tengan un ganador claro).

Esto es una revisión humana: ninguna comprobación la fuerza. La próxima es 2027-03.

| Fecha | `expect` (límite) | base `allows` | base `error-types` | base `uuid-v7` | base `workspace-deps` | ESLint suprimido |
|---|---|---|---|---|---|---|
| 2026-12-04 | 197 | 9 | 8 | 2 | 20 | 22 |

## Decisiones abiertas

1. px o rem en el panel: decidido. Tipografía en `rem` (impuesto por `scripts/check-css-units.py`); espaciado, bordes y anchuras pueden seguir en `px`.
2. Medir el flujo OpenSpec frente al anterior: hecho una vez (ronda B en [tareas-de-referencia.md](tareas-de-referencia.md)): sin coste de tiempo apreciable y con dos huecos de prueba cerrados; se mantiene la adopción parcial de ADR-038. Se repite con más pasadas antes de ampliarla.
