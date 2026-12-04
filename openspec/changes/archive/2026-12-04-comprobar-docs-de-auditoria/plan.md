---
name: "comprobar-docs-de-auditoria"
description: "Dejar `docs/audit/` sin enlaces rotos y hacer que `scripts/check.sh` lo vigile"
created_at: "2026-12-04T12:00:00Z"

created_by:
  tool: "omp"
  model:
    name: "Claude Sonnet"
    version: "5.5"
    reasoning_effort: "medium"

implemented_by:
  tool: "omp"
  model:
    name: "Claude Sonnet"
    version: "5.5"
    reasoning_effort: "medium"
last_implementation_at: "2026-12-04T13:10:00Z"
---

# Comprobar la documentación de auditoría en cada `check.sh`

## Goal

`scripts/audit/check-docs.py` ya valida enlaces e higiene de `docs/audit/`, pero hoy falla (`mapa-del-codigo.md` enlaza `crates/core/src/main.rs`, que no existe) y nadie lo ejecuta, así que el fallo pasó inadvertido. Se corrige el enlace y se engancha la comprobación a `scripts/check.sh`, que es lo que corre CI.

## Decisions

- ADR: ninguno; no toca protocolo ni seguridad.
- Se corrige el enlace a `apps/agent/src/main.rs` y los números de línea de `run.rs` que cita la misma fila, en lugar de borrar la fila: el mapa debe seguir cubriendo `atenea-agent`.
- Se engancha el script existente a `scripts/check.sh` en lugar de crear un job de CI nuevo: `check.sh` es lo que ejecuta CI.
- El script admite `CHECK_DOCS_ROOT` para poder probarlo con un árbol temporal en lugar de tocar `docs/audit/` real.
- Fuera de alcance: ampliar la comprobación a otras carpetas de `docs/`, revisar el resto del contenido de `mapa-del-codigo.md` y cualquier cambio de los documentos de auditoría más allá de ese enlace.

## Phases

### Phase 1: la documentación de auditoría vuelve a ser coherente

`python3 scripts/audit/check-docs.py` termina con éxito.

**Contracts**

```text
# Ninguno: solo se corrige una fila de docs/audit/mapa-del-codigo.md.
```

**Tests**

- `scripts/audit/check-docs.py`: el propio script es la prueba (enlaces y fragmentos de `docs/audit/`).

- [x] En `docs/audit/mapa-del-codigo.md` (fila de `atenea-agent`), cambiar el enlace a `apps/agent/src/main.rs` y actualizar las líneas de `main` y `run` en `crates/core/src/run.rs` leyendo su posición real.
- [x] Verificar con `python3 scripts/audit/check-docs.py`. Corregir lo que falle.

### Phase 2: `check.sh` vigila la documentación

Un enlace roto o una credencial literal en `docs/audit/` hace fallar `scripts/check.sh`.

**Contracts**

```text
# Variable de entorno de scripts/audit/check-docs.py
CHECK_DOCS_ROOT   raíz del árbol a comprobar; por defecto, la raíz del repositorio
```

**Tests**

- `tests/ci/check-docs.sh`: un árbol temporal con un enlace roto falla; con un token literal falla; con un enlace válido pasa.

- [x] En `scripts/audit/check-docs.py`, leer `CHECK_DOCS_ROOT` para la raíz (patrón de `ROOT` actual).
- [x] Crear `tests/ci/check-docs.sh` siguiendo `tests/ci/pure-crates.sh`: tres casos sobre un directorio temporal.
- [x] Llamar a `python3 scripts/audit/check-docs.py` y a `sh tests/ci/check-docs.sh` desde `scripts/check.sh`, junto a las demás comprobaciones de documentación y cabeceras.
- [x] Verificar con `scripts/check.sh` completo y comprobar que un enlace roto introducido a propósito lo hace fallar. Corregir lo que falle.

## Next step

Todas las fases implementadas. Ejecuta `/openspec-archive-change` para archivar el cambio.
