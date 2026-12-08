<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-038: OpenSpec para features con comportamiento observable, no para todo cambio

- **Estado:** **Aceptado** el 2026-12-04 por el responsable, tras dos cambios de prueba (PR #331 y #337); después se archivaron otros dos (`vista-inactivos` y `notas-de-dispositivo`, este con API, migración y panel). Es una decisión de proceso: no toca protocolo ni seguridad.
- **Relacionados:** [AGENTS.md](../../AGENTS.md) (reglas duras y mapa), `openspec/config.yaml` y `openspec/schemas/atenea-spec-plan/`.

## Contexto

El repositorio documentaba el diseño de cada trabajo en `docs/superpowers/specs` y `docs/superpowers/plans` (6 ficheros, de 73 a 273 líneas cada uno), y el porqué de las decisiones de protocolo y seguridad en los ADR. Faltaba una spec **viva** por capacidad que se mantuviera al día con el código, y los planes mezclaban a veces plan con estado (`PLAN.md`).

OpenSpec (CLI MIT, versión 2.3.0) guarda las specs vivas en `openspec/specs/` y cada cambio en `openspec/changes/`, y lo archiva con fecha al terminar. Se probó primero con dos cambios (después se archivaron `vista-inactivos` y `notas-de-dispositivo`):

| Cambio | Tipo | Artefactos | Resultado |
|---|---|---|---|
| `comprobar-docs-de-auditoria` | infraestructura de documentación, 2 fases | spec 22 líneas, plan 77 | encontró un fallo real (`check-docs.py` roto en `main`) y lo engancha a `scripts/check.sh` |
| `filtro-de-conexion-en-inventario` | feature del panel, 1 fase | spec 25 líneas, plan 58 | funcionó sin tocar el esquema; unas 83 líneas de documentación para unas 45 de código y pruebas |

## Decisión

1. **Se adopta para features con comportamiento observable no trivial** (pantallas, API, flujos de usuario, varias fases): una spec en `openspec/changes/<cambio>/specs/` y un `plan.md` por fases. Al terminar se archiva y la spec queda viva en `openspec/specs/`.
2. **No se usa para cambios pequeños** (un lint, un arreglo de prueba, una corrección de documentación, un retoque de presentación sin comportamiento nuevo): una PR con buen mensaje basta. El piloto mostró que ahí la documentación pesa más que el cambio.
3. **No sustituye a los ADR.** Una decisión de protocolo, criptografía o seguridad sigue necesitando ADR antes del código (`AGENTS.md`). La spec describe lo observable; el porqué vive en el ADR. El plan lleva una línea `ADR:` que lo indica.
4. **`docs/superpowers/` queda como histórico**, sin moverlo ni borrarlo: lo citan ADR y documentos de auditoría con enlaces y anclas. No se crean documentos nuevos allí.
5. **Esquema propio `atenea-spec-plan`**, en español. No se copia `codely-spec-plan`: su repositorio no declara licencia. El validador de OpenSpec exige `**GIVEN**/**WHEN**/**THEN**` en negrita y en inglés.
6. **El CLI no es una dependencia.** Se ejecuta con `OPENSPEC_TELEMETRY=0 npx @fission-ai/openspec@2.3.0`: OpenSpec envía telemetría anónima por defecto (se desactiva sola en CI). Las skills generadas en `.agents/skills` son de terceros (MIT).
7. **Cada fase termina con una verificación proporcionada.** La tarea final de la plantilla pide `scripts/check.sh` (o comandos acotados que cubran lo tocado) y la comprobación en la aplicación en ejecución **solo si hay un entorno barato**; si no, el plan deja escrito qué no se comprobó y por qué.
8. **Publicar, versionar, desplegar e instalar no son tareas de ninguna fase.** Siguen siendo entregas separadas con autorización expresa.

## Consecuencias

- Hay dos sitios que mantener, `openspec/` y los ADR, con una regla simple para no duplicar: comportamiento en la spec, decisión en el ADR.
- Más ficheros fijos: 10 de skills, 3 del esquema y la configuración.
- Las skills de superpowers (`writing-plans`, `brainstorming`) siguen escribiendo en `docs/superpowers/` por defecto. Para features de la regla 1 hay que indicar explícitamente que se use OpenSpec; no se ha automatizado.
- La skill `verify` está instalada (2026-12-05, a petición del responsable): el perfil de OpenSpec es `custom` con los flujos de `core` más `verify`, y las skills `.agents/skills/openspec-verify-change` y su enlace de `.claude/skills` están commiteadas. El perfil es configuración **global de cada máquina**, no del repositorio: quien regenere las skills con `openspec update` necesita el mismo perfil (`openspec config set profile custom` y `openspec config set workflows '["propose","explore","apply","update","sync","archive","verify"]'`).

## Comprobado y pendiente

Revisión del 2026-12-04, tras la primera feature con API y panel (`notas-de-dispositivo`, PR #341: 2 fases, 18 ficheros).

- **Comprobado:**
  - El ciclo propose, apply por fases y archive con tres cambios; `openspec validate` y `schema validate`; `scripts/check.sh` completo con todos.
  - Una feature con API y panel en dos fases funcionó con el esquema tal cual. Los artefactos pesan 207 líneas (plan 103; spec 50 en el cambio y 52 ya sincronizada, duplicadas) frente a 263 de código de producción y 330 de pruebas (sin `openapi.json`, que se genera): unas 0,8 líneas de documentación por línea de código de producción, o 0,6 sin contar la spec duplicada. El filtro de conexión (una fase) salió a unas 1,8.
  - El método de la skill `verify` se aplicó a mano sobre ese cambio (entonces no se había activado el perfil; se activó el 2026-12-05, ver «Consecuencias»). Encontró cuatro cosas que `check.sh` no veía: ver abajo.
- **Hallazgos de `verify` sobre `notas-de-dispositivo`** (el código cumple sus cinco requisitos y las 10 tareas están hechas; las cinco pruebas de la API pasan con PostgreSQL real):
  - La prueba de miembro por invitación acepta 403 o 404, así que no fija el «error de permiso» de la spec.
  - Quitar la comprobación explícita `auth::bearer_service` de `device_notes.rs` deja las cinco pruebas en verde: la regla de token de servicio la cubre también `networks::access_as`, y el escenario no distingue cuál. Mutar la auditoría para guardar el texto sí hace fallar `la_auditoria_registra_el_cambio_sin_el_texto`.
  - `DELETE` de una nota inexistente devuelve 404; el plan escribe `-> 204` sin ese caso. No se corrigió.
  - Las pruebas de integración se saltan sin PostgreSQL y el comando del plan, `apps/control-plane/tests/run.sh device_notes`, filtra por nombre de test y ejecutó 0 pruebas de la suite. Se corrige en la plantilla del plan; los planes archivados no se tocan.
- **No comprobado:**
  - El tiempo, en parte: la ronda B de [tareas-de-referencia.md](../operations/tareas-de-referencia.md) (2026-12-04, una pasada por tarea) no muestra diferencia de tiempo medible con el flujo normal en T1 y T2 (7,2 frente a 6,7 min y 3,5 frente a 3,7 min) y sí dos huecos de prueba cerrados, a cambio de 78-104 líneas de documentación. No basta para decir que B acelera.
  - Más de una persona trabajando con el flujo (en este repositorio solo han participado sesiones de agente).
  - La skill `verify` usada por un agente como skill: está instalada desde el 2026-12-05, pero hasta ahora solo se probó su método a mano (y con el perfil temporal, en una copia de `notas-de-dispositivo`: 10/10 tareas, 5 requisitos y 9 escenarios cubiertos, sin hallazgos críticos).
- **Defecto conocido:** con `core.ignorecase=true` (macOS y Windows por defecto), una regla de ignorado de `PLAN.md` también oculta `plan.md`. Hoy el repositorio no la tiene; solo afecta a quien la añada en su `.git/info/exclude`.
- **Decisión de la revisión:** se mantiene la adopción parcial, con un ajuste (la línea de verificación de la plantilla). El esquema no necesitó otros cambios. Si el flujo estorba o el plan se acaba escribiendo a mano, se descarta: basta borrar `.agents/skills`, `.claude/skills/openspec*` y `openspec/`, conservando los ADR.
