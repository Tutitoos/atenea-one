<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-038: OpenSpec para features con comportamiento observable, no para todo cambio

- **Estado:** **Aceptado** el 2026-12-04 por el responsable, tras dos cambios de prueba (PR #331 y #337). Es una decisión de proceso: no toca protocolo ni seguridad.
- **Relacionados:** [AGENTS.md](../../AGENTS.md) (reglas duras y mapa), `openspec/config.yaml` y `openspec/schemas/atenea-spec-plan/`.

## Contexto

El repositorio documentaba el diseño de cada trabajo en `docs/superpowers/specs` y `docs/superpowers/plans` (6 ficheros, de 73 a 273 líneas cada uno), y el porqué de las decisiones de protocolo y seguridad en los ADR. Faltaba una spec **viva** por capacidad que se mantuviera al día con el código, y los planes mezclaban a veces plan con estado (`PLAN.md`).

OpenSpec (CLI MIT, versión 2.3.0) guarda las specs vivas en `openspec/specs/` y cada cambio en `openspec/changes/`, y lo archiva con fecha al terminar. Se probó con dos cambios:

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

## Comprobado y pendiente

- **Comprobado:** el ciclo propose, apply por fases y archive con dos cambios; `openspec validate` y `schema validate`; `scripts/check.sh` completo con ambos.
- **No comprobado:**
  - Una feature con API y panel, con varias fases; el esquema podría necesitar cambios.
  - La skill `verify` (hay que activar el perfil).
  - El tiempo: no se midió de forma controlada, así que no hay dato de si acelera o frena.
  - Más de una persona trabajando con el flujo.
- **Defecto conocido:** con `core.ignorecase=true` (macOS y Windows por defecto), una regla de ignorado de `PLAN.md` también oculta `plan.md`. Hoy el repositorio no la tiene; solo afecta a quien la añada en su `.git/info/exclude`.
- **Revisión:** tras la primera feature con API y panel. Si el flujo estorba o el plan se acaba escribiendo a mano, se descarta: basta borrar `.agents/skills`, `.claude/skills/openspec*` y `openspec/`, conservando los ADR.
