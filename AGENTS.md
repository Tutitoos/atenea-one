# AGENTS.md

Monorepo de Atenea One (VPN P2P self-hosted). Un historial Git, Cargo Workspace + pnpm Workspace.

## Reglas duras

Lo que una máquina no puede comprobar vive aquí; lo que sí, está enlazado a su comprobación.

- Repositorio público: nunca commitear secretos, claves, `.env`, inventarios, IPs o alias de servidores reales, volcados, logs ni capturas reales. Tampoco topología, tamaños, orígenes de administración ni diarios de operación del piloto real: eso vive en el inventario privado. Solo ejemplos sintéticos. *(Parcial: `scripts/audit/check-docs.py` revisa enlaces y patrones de secretos en `docs/audit/` y rechaza cualquier IP pública en `docs/`; corre en `check.sh`. El resto del repositorio y el texto sobre topología no se comprueban.)*
- Sin WireGuard como protocolo ni servicios externos de coordinación como dependencia operativa. *(Los crates de WireGuard están vetados en `[bans]` de `deny.toml`; no detecta una reimplementación propia.)*
- No inventar primitivas criptográficas. Decisiones de protocolo/seguridad: ADR en `docs/architecture/` antes del código.
- Publicar código, publicar artefactos, desplegar e instalar son entregas separadas; nada se despliega sin autorización explícita.
- Crea un directorio o crate solo cuando tenga una responsabilidad implementada. Sin proyectos vacíos, sin `common/` ni `packages/config/` sin consumidores concretos. Añade miembros a `Cargo.toml` y `pnpm-workspace.yaml` al crearlos.
- Features con comportamiento observable no trivial (ADR-038): spec y `plan.md` en `openspec/changes/`, aunque `brainstorming` o `writing-plans` propongan `docs/superpowers/` (histórico, no se amplía). Cambios pequeños no llevan spec.

## Convenciones comprobadas

No se repiten aquí: el linter y CI las aplican. Si una regla molesta, se discute y se cambia en su fichero, no se rodea.

| Dónde | Qué se impone | Fichero |
|---|---|---|
| Rust | `unsafe_code` prohibido; clippy `all` en deny; sin `unwrap`, `panic!`, `println!`/`eprintln!`, `dbg!`, `todo!` ni `unimplemented!` en código de producción (también en `crates/mobile` y `crates/windows`, que repiten las reglas de clippy porque UniFFI genera `unsafe` y el segundo usa `unsafe_code = deny`). Los ayudantes de prueba que abortan con `panic!` llevan `#[allow(clippy::panic)] // motivo` | `[workspace.lints]` de `Cargo.toml`, `clippy.toml`, `tests/ci/clippy-lints.sh` |
| Rust | El número de `expect(` en producción no crece (no es `warn` en `Cargo.toml` porque `-D warnings` lo haría error) | `scripts/check-expect.sh`, límite en `scripts/expect-used.limit` |
| Rust | Los silenciamientos van en el ámbito mínimo y con el motivo en una línea (`#![allow(...)] // motivo`). 9 ficheros anteriores a la regla están en la lista base, que solo se encoge | `scripts/check-allows.py`, `scripts/allows-baseline.txt` |
| Rust | Sin `std::fs::rename` suelto: el reemplazo de ficheros es duradero (`create_new`, `sync_all`, `rename`, limpiar el temporal; ADR-008). Los sitios previos llevan `#[expect(clippy::disallowed_methods, reason)]`, que falla cuando sobra | `clippy.toml` (`disallowed-methods`), `tests/ci/clippy-lints.sh` |
| Rust | `protocol`, `crypto`, `identity`, `policies` y `relay-core` no dependen de tokio ni de E/S | `scripts/check-pure-crates.py` |
| Rust | Un `pub enum`/`pub struct` `*Error` de `crates/` implementa `Display` y `std::error::Error` (ejemplo `crates/crypto/src/vault.rs`). 8 tipos previos en la lista base, que solo se encoge | `scripts/check-error-types.py`, `scripts/error-types-baseline.txt` |
| Servidor | El control plane crea ids de entidad con `Uuid::now_v7()` (`docs/protocol/signed-config-v1.md`), no `Uuid::new_v4()`, en `apps/control-plane/src`. Un valor aleatorio que no sea un id de entidad va a la lista base con su motivo | `scripts/check-uuid-v7.py`, `scripts/uuid-v7-baseline.txt` |
| Dependencias | Licencias, avisos, fuentes y versiones duplicadas | `deny.toml` |
| Dependencias | Si ya está en `[workspace.dependencies]`, se usa con `dep.workspace = true` (se permite añadir `features`). 20 entradas previas en la lista base, que solo se encoge | `scripts/check-workspace-deps.py`, `scripts/workspace-deps-baseline.txt` |
| Panel (`apps/web`) | Sin `fetch` directo (salvo `accounts.tsx`); `domain.ts` sin React; sin `any`, `@ts-ignore`, `console` ni imports de tipos sin `import type`; validar con `safeParse`, título de página con `<PageHeader>`, formularios con `<ActionForm>` y estado de carga de una consulta con `<Status>` (no un ternario con `isPending`). Las infracciones previas están en `eslint-suppressions.json`, que solo se encoge (`pnpm exec eslint . --prune-suppressions`). Se mantiene `px` en el CSS | `apps/web/eslint.config.js`, `apps/web/app/eslint-convenciones.test.ts` |
| Paneles (`apps/web`, `apps/desktop`) | Tamaños de letra en `rem`, no en `px`, en sus `.css` y en las clases `text-[…]` de Tailwind de los `.tsx` (respeta el tamaño de letra del navegador); espaciado y bordes pueden ir en `px` | `scripts/check-css-units.py` |
| Todo | El nombre técnico es `atenea-one` (ADR-042): ningún nombre antiguo nuevo. Lo que se queda está en la lista de permitidos con su motivo; los recuentos previos, en la lista base, que solo se encoge (`--shrink`), salvo la compatibilidad temporal de la versión de transición, que se sube a mano en su PR | `scripts/check-nombre.py`, `scripts/nombre-permitidos.txt`, `scripts/nombre-baseline.txt` |
| Todo | Cabeceras de licencia | `scripts/check-headers.py` |

Huecos conocidos: `crates/windows` (`cfg(windows)`) se comprueba en `scripts/check.sh` con el target `x86_64-pc-windows-msvc` si está instalado; si no, solo lo cubre el job `windows` de CI. `expect` está limitado por el trinquete, no prohibido (invariantes con mensaje). Las macros `assert!` y `unreachable!` no se vigilan. El panel aún tiene 11 `!` (aserción no nula) sin regla.

## Mapa

| Ruta | Responsabilidad |
|---|---|
| `crates/protocol` | Formato de datagrama (ADR-003) |
| `crates/crypto` | Noise IK, sesiones, antirreplay y rekey (ADR-001, ADR-003) |
| `crates/identity` | Configuración firmada: tipos, codificación y verificación |
| `crates/policies` | Evaluación de ACL, denegación por defecto |
| `crates/relay-core` | Protocolo del relay v2: mensajes, tokens y tramado |
| `crates/nat-traversal` | STUN y candidatos de conectividad |
| `crates/tunnel` | Interfaz TUN L3 (Linux, macOS y Windows) |
| `crates/core` | Motor del agente, compartido con los clientes móviles |
| `crates/enroll` | Alta del dispositivo (claves, código de unión, registro) |
| `crates/observability` | Exportador privado de observabilidad |
| `crates/mobile` | Puente UniFFI hacia Android e iOS (ADR-035) |
| `crates/windows` | Primitivas Windows compartidas |
| `crates/testpeer` | Binarios de prueba: par, carga y sonda IPC |
| `apps/agent` | Agente VPN: dueño de la TUN y de las claves |
| `apps/cli` | CLI: claves, configuraciones firmadas, administración del agente |
| `apps/control-plane` | API, autenticación y estado de redes |
| `apps/coordinator` | Presencia, rendezvous y STUN propio |
| `apps/relay` | Reenvío UDP y TLS/TCP de datagramas cifrados |
| `apps/web` | Panel web (React Router, TypeScript estricto) |
| `apps/desktop` | Aplicación de escritorio (Wails, ADR-019) |
| `apps/mobile`, `apps/android`, `apps/ios` | Clientes móviles (ADR-035, ADR-036) |
| `apps/site` | Sitio público; tiene su propio `AGENTS.md` |
| `packages/api-client` | Cliente tipado de la API del control plane |
| `packages/ui-tokens` | Tokens visuales compartidos |
| `packages/ai-atenea-one` | Plugin MCP de solo lectura (ADR-020) |
| `docs/architecture` | ADR: el porqué de cada decisión |
| `docs/superpowers` | Especificaciones y planes anteriores a ADR-038; histórico, no se amplía |
| `openspec` | Esquema `atenea-spec-plan`, specs vivas y cambios archivados; solo para features con comportamiento observable no trivial (ADR-038). Las skills están en `.agents/skills` |

## Comandos

- `scripts/setup.sh`: prepara el entorno.
- `OPENSPEC_TELEMETRY=0 npx @fission-ai/openspec@2.3.0 <comando>`: CLI de OpenSpec, sin instalarlo como dependencia y con la telemetría apagada.
- `scripts/check.sh`: formato, clippy, tests, fuzz, cabeceras y comprobaciones web; es el job `check` de CI sin su integración con PostgreSQL. `scripts/check.sh --completo` añade esa integración, `cargo deny`, `pnpm audit` y `govulncheck` (necesita Docker, red y esas herramientas). macOS, Windows, el resto de escritorio e infra solo corren en CI.
