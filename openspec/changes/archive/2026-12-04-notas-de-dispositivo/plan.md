---
name: "notas-de-dispositivo"
description: "Nota de texto por dispositivo, solo para administradores: API, panel y búsqueda en el inventario"
created_at: "2026-12-04T15:00:00Z"

created_by:
  tool: "omp"
  model:
    name: "Claude Sonnet"
    version: "5.5"
    reasoning_effort: "medium"
---

# Notas de dispositivo para administradores

## Goal

Los administradores no tienen dónde anotar para qué sirve un dispositivo o qué le pasó; hoy solo hay nombre y endpoints. Se añade una nota de texto por dispositivo, privada de los administradores, editable desde el detalle y visible y buscable en el inventario.

## Decisions

- ADR: ninguno. Sigue el patrón de ADR-012 (metadatos de presentación sin firmar) y ADR-026 (concesiones por dispositivo); no entra en la configuración firmada ni toca protocolo o criptografía.
- La nota vive en una tabla aparte `device_notes` con endpoints propios, en lugar de una columna de `devices`: así no aparece en `GET .../devices`, que leen miembros por invitación y tokens de servicio, y no se filtra por accidente.
- Solo administradores (u owners) leen y escriben. La lectura exige rol de administrador y rechaza tokens de servicio de forma explícita.
- Se guarda y se borra con `PUT` y `DELETE`, como las concesiones de `grants.rs`; `GET` devuelve la nota o `null`, en lugar de un 404, para que el panel no pinte errores por dispositivos sin nota.
- La auditoría `device.note` registra el autor y la longitud, no el texto: la auditoría se lista con más facilidad que las notas.
- Límite de 500 caracteres tras recortar espacios; sin Markdown, se muestra como texto plano.
- Alternativa descartada: columna `note` en `devices` y campo en `PATCH` (menos código, pero expone la nota en la lista general).
- Fuera de alcance: notas para miembros, historial de versiones de la nota, notas en redes u organizaciones, y exponerlas al plugin `ai-atenea-one`.

## Phases

### Phase 1: guardar, leer y borrar la nota de un dispositivo desde su detalle

Un administrador abre el detalle de un dispositivo, escribe una nota, la guarda y la borra; nadie más puede leerla.

**Contracts**

```sql
-- apps/control-plane/migrations/0021_device_notes.sql
CREATE TABLE device_notes (
  device_id uuid PRIMARY KEY REFERENCES devices ON DELETE CASCADE,
  network_id uuid NOT NULL REFERENCES networks ON DELETE CASCADE,
  note text NOT NULL CHECK (char_length(note) BETWEEN 1 AND 500),
  updated_by uuid NOT NULL REFERENCES users,
  updated_at timestamptz NOT NULL DEFAULT now()
);
```

```yaml
# API (OpenAPI): requieren administrador u owner; un token de servicio recibe 403
GET    /api/v1/networks/{net}/devices/{dev}/note   -> 200 DeviceNote   (getDeviceNote)
PUT    /api/v1/networks/{net}/devices/{dev}/note   DeviceNoteInput -> 200 DeviceNote (setDeviceNote)
DELETE /api/v1/networks/{net}/devices/{dev}/note   -> 204            (removeDeviceNote)
DeviceNoteInput: { note: string }            # 1..500 caracteres tras recortar
DeviceNote:      { device_id: uuid, note: string | null, updated_at: timestamp | null }
```

```typescript
// apps/web/app/device-detail.tsx: sección «Nota» solo si canEdit; botones «Guardar nota» y «Borrar nota».
```

**Tests**

- `apps/control-plane/tests/device_notes.rs`: guardar, leer, sustituir y borrar; vacía y de 501 caracteres rechazadas sin cambiar la anterior; dispositivo de otra red 404; miembro por invitación y token de servicio 403; auditoría sin el texto.
- `apps/web/app/device-note.test.tsx` : la sección aparece solo con `canEdit`, guarda y borra con las llamadas de API esperadas.

- [x] Crear `apps/control-plane/migrations/0021_device_notes.sql` copiando el estilo de `0013_device_grants.sql`.
- [x] Crear `apps/control-plane/src/device_notes.rs` con `get`, `set` y `remove`, copiando el patrón de `grants.rs` (`networks::access`, transacción, `audit::record`; el middleware de `panel.rs` ya avisa de `devices` y `audit`); `get` exige `access_as(..., "admin")` y rechaza `auth::bearer_service`. Registrar el módulo en `lib.rs` y las rutas en `api.rs`.
- [x] Declarar los esquemas `DeviceNote` y `DeviceNoteInput` y las tres operaciones en `apps/control-plane/src/openapi.rs`, y regenerar `docs/api/openapi.json` (lo comprueba `openapi_publicado_coincide_con_codigo`).
- [x] Crear `apps/control-plane/tests/device_notes.rs` siguiendo `tests/device_grants.rs` y `tests/common/mod.rs`.
- [x] En `apps/web/app/device-detail.tsx`, añadir la sección «Nota» (`DeviceNote`, activada por la prop `deviceNotes` que pasa `sections.tsx`, como `autoConnections`) con `useQuery` y `ActionForm`; pruebas Vitest.
- [x] Verificar con `apps/control-plane/tests/run.sh device_notes` (PostgreSQL 17 en Docker), `cargo clippy --workspace --all-targets -- -D warnings`, `pnpm --filter @atenea/web run lint`, `typecheck` y `test`, y `scripts/check.sh`. Corregir lo que falle.

### Phase 2: ver y buscar las notas en el inventario

El inventario marca los dispositivos con nota y la búsqueda incluye su texto, solo para administradores.

**Contracts**

```yaml
GET /api/v1/networks/{net}/device-notes -> 200 DeviceNote[]   (listDeviceNotes)
# Solo administrador u owner; token de servicio 403; solo las notas existentes, ordenadas por device_id.
```

```typescript
// apps/web/app/devices.tsx: nueva prop opcional `notes?: Model<'DeviceNote'>[]` en <Devices/>.
// Marca «Con nota» junto al nombre; la búsqueda incluye el texto de la nota.
```

**Tests**

- `apps/control-plane/tests/device_notes.rs`: la lista devuelve solo notas existentes; miembro y token de servicio 403.
- `apps/web/app/devices.test.tsx`: busca por el texto de una nota y marca «Con nota»; sin `notes` no hay marca ni búsqueda por nota.

- [x] Añadir `list` a `device_notes.rs`, la ruta y la operación `listDeviceNotes` en OpenAPI (regenerar `docs/api/openapi.json`); ampliar `tests/device_notes.rs`.
- [x] En `apps/web/app/sections.tsx` (`DeviceSection`), pedir `device-notes` solo si el usuario es administrador (patrón de la consulta de `grants`) y pasarlo a `<Devices notes=...>`.
- [x] En `apps/web/app/devices.tsx`, aceptar `notes`, marcar «Con nota» junto al nombre (patrón de `StatusBadge`) e incluir la nota en el filtro de búsqueda (líneas 59-64); ampliar `devices.test.tsx`.
- [x] Verificar igual que la fase 1 y, si es posible, ejecutar el E2E del panel. Anotar qué no se comprobó.

## Next step

Ejecuta `/openspec-apply-change` para implementar la primera fase.
