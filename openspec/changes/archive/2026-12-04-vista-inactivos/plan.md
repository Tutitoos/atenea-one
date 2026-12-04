---
name: "vista-inactivos"
description: "Vista «Inactivos» en Observabilidad: dispositivos aprobados sin informe o con informe de más de 300 s"
created_at: "2026-12-04T17:10:00Z"

created_by:
  tool: "omp"
  model:
    name: "Claude Sonnet"
    version: "5.5"
    reasoning_effort: "medium"
---

# Vista «Inactivos» del panel

## Goal

El inventario mezcla todos los dispositivos y el filtro «Conexión» solo distingue estados de conexión, no cuánto hace que un agente no informa. Una vista aparte lista a los aprobados que han dejado de informar, para que un administrador los vea sin buscarlos.

## Decisions

- ADR: ninguno. Es presentación de datos que el panel ya carga (`report.age_secs`, ADR-025 sobre informes declarados); no toca API, protocolo ni criptografía.
- Sin API nueva ni consulta nueva: `inactive()` en `domain.ts` filtra la lista de dispositivos de la sección, igual que `relays()` para «Relays». La antigüedad suma `elapsed` (el reloj del panel), así que crece sin recargar.
- El umbral de 300 s es la constante `INACTIVE_AFTER_SECS` en `domain.ts`. Distinto de los 90 s de «Desconocida» del filtro «Conexión»: aquello es «conexión incierta»; esto es «lleva rato sin informar».
- Orden: sin informe primero, luego mayor antigüedad primero; así lo más probable de estar caído sale arriba.
- Excluidos pendientes y revocados: su falta de informe es esperable.
- Alternativa descartada: añadir un valor «Inactivo» al filtro «Conexión» (menos código, pero mezcla dos umbrales en un desplegable y no da un sitio donde mirar sin filtrar).
- Fuera de alcance: avisos o notificaciones, mostrar la vista en «Resumen», y cambiar el umbral desde el panel.

## Phases

### Phase 1: la vista «Inactivos»

Un administrador abre «Inactivos» en Observabilidad y ve los aprobados sin informe o con informe de más de 300 s, ordenados, o el mensaje de lista vacía.

**Contracts**

```typescript
// apps/web/app/domain.ts
export const INACTIVE_AFTER_SECS = 300;
/** Aprobados sin informe (`age: null`, primero) o con informe de más de INACTIVE_AFTER_SECS; el resto de mayor a menor antigüedad. */
export function inactive(devices: Model<'Device'>[], elapsed?: number): { device: Model<'Device'>; age: number | null }[];
// apps/web/app/observability.tsx: <Inactive devices elapsed/>; apps/web/app/sections.tsx: id 'Inactivos', grupo 'Observabilidad'.
```

**Tests**

- `apps/web/app/domain.test.ts`: `inactive` con sin informe, 299/300/301 s, `elapsed` sumado, pendiente y revocado excluidos, y el orden.
- `apps/web/app/screens.test.tsx`: `Inactive` pinta «Sin informe» y «hace N s», y el mensaje de lista vacía.
- `apps/web/app/sections.test.tsx` (o el fichero de secciones existente): la sección «Inactivos» está registrada en «Observabilidad» y no lanza peticiones propias.

- [x] Añadir `INACTIVE_AFTER_SECS` e `inactive()` en `apps/web/app/domain.ts`, junto a `relays()`.
- [x] Añadir el componente `Inactive` en `apps/web/app/observability.tsx`, con el patrón de `Relays` (`Empty` para la lista vacía).
- [x] Registrar la sección «Inactivos» en `apps/web/app/sections.tsx`, detrás de «Relays».
- [x] Pruebas de dominio, de componente y de registro de la sección.
- [x] Verificar con `scripts/check.sh` y comprobar la vista en el panel en ejecución (control plane + PostgreSQL con dispositivos sin informe, con informe antiguo y reciente, pendientes y revocados), incluido que la lista cambia al pasar el tiempo. Anotar qué no se comprobó.
  - Comprobado en el panel en ejecución (WebKit sin ventana, control plane real con PostgreSQL y informes sembrados en la base): orden, exclusión de pendientes y revocados, el aprobado de 285 s que pasa a inactivo sin recargar, y 0 peticiones a /api/ al abrir la vista. No comprobado: Chromium y Firefox, ni informes reales de un agente.

## Next step

Ejecuta `/openspec-apply-change` para implementar la primera fase.
