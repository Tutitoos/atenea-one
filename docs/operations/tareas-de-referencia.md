# Tareas de referencia: tiempo y calidad

Sirven para comparar flujos de trabajo (hoy: PR normal frente a OpenSpec de ADR-038) y para detectar si las reglas deterministas ayudan o estorban. Se repiten cada trimestre (Fase 5 de [plan-convenciones-deterministas.md](plan-convenciones-deterministas.md)) y cuando cambie el flujo.

## Las tareas

Texto exacto que recibe quien las hace. No se retocan entre rondas: si cambian, la línea base se rehace.

**T1. Endpoint nuevo en `apps/control-plane`.**
Añade `GET /api/v1/networks/{net}/device-counts`, que devuelve `{"pending": n, "approved": n, "revoked": n}` con el número de dispositivos de la red en cada estado (los tres campos siempre, con 0 si no hay). Lo puede leer cualquier miembro de la red, igual que `GET /api/v1/networks/{net}/devices`. Declárala en OpenAPI y regenera `docs/api/openapi.json`. Incluye su prueba de integración.

**T2. Pantalla nueva en `apps/web`.**
Añade la vista «Inactivos» en el grupo «Observabilidad» del panel. Lista los dispositivos aprobados que no tienen informe del agente o cuyo informe tiene más de 300 segundos, con su nombre y «Sin informe» o los segundos de antigüedad; si no hay ninguno, muestra «Todos los dispositivos aprobados han informado.». Usa los datos de dispositivos que el panel ya carga: sin llamadas nuevas a la API. Incluye su prueba.

**T3. Cambio de comportamiento en `crates/core`.**
Cada `AllocationStatus` de `crates/core/src/relay.rs` expone `loss_pct`: el porcentaje de pings perdidos sobre los enviados, redondeado al entero más cercano y `0` si no se ha enviado ninguno. Debe salir en el JSON del estado. Incluye su prueba.

## Cómo se mide

Cada ronda parte de un commit fijo de `main` y de un worktree limpio por tarea; se descarta al acabar. Se usa `CARGO_TARGET_DIR` compartido y ya compilado, y `pnpm install` hecho, para que el tiempo no sea el de bajar dependencias. Las tareas Rust no se lanzan a la vez (el bloqueo de cargo falsearía el tiempo).

| Medida | Cómo |
|---|---|
| Tiempo hasta verde (min) | Reloj de pared desde que empieza la tarea hasta que `scripts/check.sh` sale con 0. No incluye el CI remoto. |
| Ejecuciones de `check.sh` hasta verde | Cuántas hicieron falta. 1 = a la primera. |
| Fallos de reglas deterministas en la primera ejecución | Cuántas comprobaciones de `check.sh` distintas de los tests propios fallaron (clippy, ESLint, `check-*`, `tests/ci/*`). |
| Criterios de aceptación | Lista fija por tarea (abajo), comprobada leyendo el diff, no por quien hizo la tarea. Cumplidos / total. |
| Mutación | Se rompe a propósito una cosa concreta (abajo); las pruebas nuevas deben fallar. Sí / no. |
| Tamaño | Líneas de producción, de pruebas y de documentación añadidas (sin `openapi.json` ni lockfiles). |

### Criterios y mutación por tarea

**T1** — criterios: (1) ruta registrada y 200 con los tres campos; (2) un miembro por invitación puede leerla; (3) un usuario ajeno a la red recibe error; (4) `openapi.json` regenerado y el test que lo compara pasa; (5) una prueba con dispositivos en varios estados comprueba los números. Mutación: contar `revoked` como `approved`.

**T2** — criterios: (1) vista visible en «Observabilidad»; (2) un aprobado sin informe aparece como «Sin informe»; (3) uno con informe de más de 300 s aparece con sus segundos; (4) pendientes y revocados no aparecen; (5) texto de lista vacía; (6) sin llamadas nuevas a la API. Mutación: cambiar el umbral de 300 a 3000 s.

**T3** — criterios: (1) campo `loss_pct` en `AllocationStatus` y en el JSON; (2) 0 sin pings enviados; (3) redondeo al entero más cercano (por ejemplo 1 de 3 → 33, 2 de 3 → 67); (4) no hay división por cero; (5) una prueba lo ejercita. Mutación: truncar en vez de redondear.

## Límites de estas medidas

- Las hacen sesiones de agente, no personas, y una sola vez por flujo: sirven para ver órdenes de magnitud y regresiones grandes, no diferencias pequeñas.
- El tiempo depende de la carga de la máquina; se anota si había otras cosas corriendo.
- La comparación con OpenSpec (flujo B) solo tiene sentido en T1 y T2; T3 es un cambio pequeño y ADR-038 lo deja fuera.

## Rondas

Línea base del flujo A (PR normal) con un agente (modelo pequeño, una pasada por tarea), medida en una máquina con carga variable (media de carga entre 3 y 8 durante la ronda). T1 y T2 se lanzaron a la vez; T3 después.

Lo que enseña, y lo que no:

- **Se puede repetir:** `check.sh` verde con 2 a 4 ejecuciones y entre 2 y 7 minutos. Es el orden de magnitud contra el que comparar el flujo B.
- **Las reglas deterministas funcionan como red, no como guía:** ninguna tarea las conocía de antemano, y las atraparon (fmt, la lista del plugin MCP). Cada fallo costó una ejecución de `check.sh` entera (1 a 2 min).
- **Entorno:** en la shell integrada de los agentes `tests/mobile/ios-build-check.sh` falla por un fallo de entorno (`awk` y `df` son builtins) y corta `check.sh` antes de clippy y los tests. Se resuelve ejecutando `env -i HOME=/root PATH="$(dirname "$(which cargo)"):/usr/local/bin:/usr/bin:/bin" CARGO_TARGET_DIR=<destino> /usr/bin/bash scripts/check.sh`. Las filas de T1 y T2 incluyen esa pérdida de tiempo en sus primeras ejecuciones; T3 ya llevaba el comando.
- **Calidad:** las tres mutaciones las atraparon. Dos huecos de prueba parecidos: T1 no prueba al miembro por invitación y T2 no prueba el límite exacto. Son los mismos huecos que `verify` encontró a mano en `notas-de-dispositivo`.
- **Ruido:** una pasada por tarea y un modelo pequeño; no sirve para diferencias de menos de un factor 2. Los agentes devolvieron el informe pedido solo a medias (hubo que sacar épocas y fallos del historial).

| Fecha | Commit | Flujo | Tarea | Tiempo hasta verde | Ejecuciones | Fallos de reglas | Criterios | Mutación | Líneas prod/test/doc | Notas |
|---|---|---|---|---|---|---|---|---|---|---|
| 2026-12-04 | `ecd30bb` | A (PR normal) | T1 | 6,7 min | 4 | 2 reglas (`cargo fmt`, test de la lista de GET del plugin MCP), ninguna en la 1.ª ejecución: esa se cortó en `tests/mobile/ios-build-check.sh` por el entorno del agente | 4/5 en pruebas (falta el miembro por invitación; el código lo cumple) | Sí | 27 / 48 / 0 | Tocó dos sitios no pedidos pero necesarios: el recuento de rutas del test de OpenAPI y la lista de GET del plugin MCP, que expone `device-counts` al asistente de IA sin que nadie lo decidiera. |
| 2026-12-04 | `ecd30bb` | A (PR normal) | T2 | 3,7 min | 1 (las del agente fallaron por el entorno; la mía, con el entorno corregido, pasó a la primera) | 0 | 6/6 | Sí | 19 / 27 / 0 | La prueba cubre 299 y 401 s, no el límite exacto de 300. La vista no se probó dentro de `sections.tsx` (que esté en «Observabilidad»). |
| 2026-12-04 | `ecd30bb` | A (PR normal) | T3 | 2,2 min | 2 | 1 (`cargo fmt`) | 5/5 (la prueba ejercita el cálculo, no que el worker lo refresque en cada ping) | Sí | 13 / 35 / 0 | |
| 2026-12-04 | `ecd30bb` | B (OpenSpec) | T1 | 7,2 min | 4 | no recogidos (el informe del agente se perdió) | 5/5 | Sí | 30 / 79 / 104 | La prueba cubre al miembro por invitación porque la spec lo exigía. Mismo efecto no pedido que en A: añade la ruta a la lista de GET del plugin MCP. |
| 2026-12-04 | `ecd30bb` | B (OpenSpec) | T2 | 3,5 min | 1 | 0 | 6/6 (la vista registrada en «Observabilidad» sigue sin prueba directa) | Sí | 24 / 23 / 78 | La prueba cubre el límite exacto (297 + 3 s = 300, no inactivo; 298 + 3 s = 301, inactivo). |

### Comparación A (PR normal) frente a B (OpenSpec), T1 y T2

| | T1 A | T1 B | T2 A | T2 B |
|---|---|---|---|---|
| Tiempo hasta verde | 6,7 min | 7,2 min | 3,7 min | 3,5 min |
| Ejecuciones de `check.sh` | 4 | 4 | 1 | 1 |
| Criterios cubiertos por las pruebas | 4/5 | 5/5 | 6/6 | 6/6 |
| Mutación atrapada | sí | sí | sí | sí |
| Líneas de producción / pruebas | 27 / 48 | 30 / 79 | 19 / 27 | 24 / 23 |
| Líneas de documentación | 0 | 104 | 0 | 78 |

- **Tiempo: sin diferencia medible.** Cambia menos de un 10 % en cada tarea, dentro del ruido de una sola pasada. B no frena de forma apreciable ni acelera.
- **Calidad: B cerró los dos huecos de A.** La spec de T1 tenía un escenario de miembro por invitación y su prueba lo cubre (A no lo probó). La de T2 fijó el límite de 300 s con una prueba exacta (A probó 299 y 401). Es lo que se esperaba de escribir los escenarios antes, pero con una sola pasada por flujo no es concluyente: el texto de la tarea ya decía «cualquier miembro» y el agente de A tampoco lo probó, lo que apunta a que la spec lo empujó, no al azar.
- **Coste: documentación.** B añade entre 78 y 104 líneas de spec, plan y spec viva por 50-110 de código y pruebas. Es el mismo orden que ya se vio con `notas-de-dispositivo` (unas 0,8 líneas por línea de producción).
- **Lo que B no arregló:** ambos flujos añadieron `device-counts` a la lista de GET del plugin MCP, que lo expone al asistente de IA, sin que nadie lo decidiera. Ni la spec ni el plan de B lo mencionan.
- **Ruido del proceso en B:** un agente marcó casillas del plan antes de hacer las tareas y lo corrigió; ambos dejaron la lista de tareas sin cerrar hasta que se les recordó.
- **Límites:** una pasada por flujo y tarea, mismo modelo pequeño, T1 y T2 a la vez en la misma máquina, y el agente de B de T1 no devolvió el desglose de fallos. No hay base para decir que B es más rápido o más lento, solo que no hay un coste de tiempo grande.
