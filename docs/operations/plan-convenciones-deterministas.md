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

**Tareas de referencia** para comparar tiempo y calidad antes y después (se fijan, no se ejecutan aquí):

1. Un endpoint nuevo en `apps/control-plane` con su prueba de integración.
2. Una pantalla nueva en `apps/web` con su prueba.
3. Un cambio de comportamiento en `apps/agent` o `crates/core`.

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

- [x] Skill leída: sin red, sin ejecución remota, sin instalaciones propias. Su `SKILL.md` declara `license: MIT` (autor Codely) pero el repositorio de origen no tiene fichero LICENSE; instalada sin cambios en `.agents/skills/deterministify` (commit de origen en `UPSTREAM.md`), con enlace en `.claude/skills/`.
- [x] Minado en 3 áreas (web, servidor Rust, cliente y dominio Rust) con el método de `references/patterns.md`: ~6 semanas y 974 commits de historial, ninguna señal de intención (`@deprecated`, ADR) que nombre un ganador en ningún trabajo, así que 0 «claros».
- [x] Reglas aceptadas (una por convención, con línea base que solo encoge y prueba rojo/verde):
  - `workspace-deps`: una dependencia que `[workspace.dependencies]` ya declara se hereda con `workspace = true`. `scripts/check-conventions.py`, 20 en la línea base. Prueba: `tests/ci/conventions.py`.
  - `uuid-v7`: ids de entidad del control plane con `Uuid::now_v7()`. Mismo script, 2 en la línea base (`accounts.rs:232`, `auth.rs:322`; no es seguro que ambos sean ids de entidad, no se revisó). Misma prueba.
  - Estado de carga del panel con `<Status>`: `no-restricted-syntax` en `apps/web/eslint.config.js`, 2 sitios de `join-network.tsx` con `eslint-disable-next-line` (el aviso por directiva sin uso hace que la línea base encoja). Prueba: `apps/web/app/lint-rules.test.ts`.
- [x] Sin ganador, no se propone regla: mutex envenenado, tipo de error, ubicación de tests, `.get` frente a `try_get` de sqlx, idioma de los nombres de test, `ActionForm` frente a `<form>`, `refetch` frente a `invalidateQueries`, alias frente a `var(--color-*)` en `styles.css` (necesitaría script propio; 6 líneas).
- [x] px frente a rem: fuera de alcance por decisión; sin regla.

## Fase 4: cerrar lo pendiente de ADR-038

- [ ] Feature real con API y panel y dos fases, con el flujo OpenSpec completo.
- [ ] Probar la skill `verify` (hay que activar el perfil).
- [ ] Medir tiempo y líneas de documentación frente a código, contra las tareas de referencia.
- [ ] Actualizar "Comprobado y pendiente" de ADR-038 y decidir: mantener, ajustar o descartar.

## Fase 5: mantenimiento

Cada PR de deuda quita silenciamientos y no añade. Cada trimestre se repiten las tareas de referencia y se revisan las reglas más silenciadas.

## Decisiones abiertas

1. px o rem en el panel: se deja px por ahora; se retoma en la Fase 3 con los tokens de `packages/ui-tokens`.
2. Cuándo hay una feature real para la Fase 4.
