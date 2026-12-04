---
name: "filtro-de-conexion-en-inventario"
description: "Filtro «Conexión» en el inventario de dispositivos del panel"
created_at: "2026-12-04T14:00:00Z"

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
last_implementation_at: "2026-12-04T14:30:00Z"
---

# Filtro de conexión en el inventario del panel

## Goal

El inventario del panel filtra por estado y tipo, pero no por conexión, que es lo que un administrador busca cuando algo falla. Se añade un filtro «Conexión» que usa el mismo estado que ya muestra cada fila.

## Decisions

- ADR: ninguno; es solo presentación del panel, sin API ni seguridad.
- El filtro usa `connection(device.report, elapsed)` de `domain.ts`, el mismo cálculo que la insignia de la fila, en lugar del campo `device.connection` del servidor: así el filtro y la insignia nunca discrepan cuando pasa el tiempo.
- Solo estado local de React, como los filtros actuales; no se persiste en la URL (alternativa descartada: aumenta el alcance y hoy ningún filtro lo hace).
- Fuera de alcance: contadores por estado, cambios de API, persistencia del filtro y el resto de pantallas.

## Phases

### Phase 1: filtro «Conexión» en el inventario

Un administrador puede acotar el inventario por estado de conexión, combinarlo con los demás filtros y restablecerlo con «Limpiar filtros».

**Contracts**

```typescript
// apps/web/app/devices.tsx: sin firmas públicas nuevas. Estado y UI internos del componente Devices.
// Etiquetas de interfaz: «Conexión» (combobox); opciones «Todas», «En línea», «Informe antiguo», «Sin conexión», «Desconocida».
```

**Tests**

- `apps/web/app/devices.test.tsx`: filtra por «Sin conexión»; el estado «En línea» pasa a «Informe antiguo» con `elapsed`; combinado con la búsqueda sin resultados; «Limpiar filtros» lo restablece.

- [x] En `apps/web/app/devices.tsx`, añadir el estado `connectionFilter` y el `Field`/`Select` «Conexión», copiando el patrón del filtro «Tipo» (líneas 109-111); filtrar `rows` con `connection(device.report, elapsed)` y restablecerlo en «Limpiar filtros» (línea 116). Reutilizar `connectionLabels` para las etiquetas.
- [x] En `apps/web/app/devices.test.tsx`, añadir las pruebas de la fase siguiendo el patrón de `choose` y `render(<Devices .../>)` de la prueba de búsqueda (líneas 49-71).
- [x] Verificar con `pnpm --filter @atenea/web run lint`, `typecheck` y `test`. La comprobación en el panel en ejecución no se hizo: exige el E2E completo (`tests/e2e-panel/run.sh`: Docker, control plane, PostgreSQL, Dex y agentes), desproporcionado para un filtro de presentación.

## Next step

Todas las fases implementadas. Ejecuta `/openspec-archive-change` para archivar el cambio.
