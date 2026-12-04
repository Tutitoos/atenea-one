<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-034: Conectar de una vez los dispositivos ya aprobados de una red

**Estado:** aceptado el 2026-12-02; publicado en la 0.1.43. Sin formato firmado nuevo ni migración. Verificado: pruebas de integración contra PostgreSQL (ejemplo con manuales, anteriores a ADR-031 y excepciones; idempotencia; auditoría; `stale_preview`; permisos; rechazo atómico sin `config_v3`) y de panel; ensayo de laboratorio (`tests/network-lab/e2e-adr034.sh`) y de retroceso a la 0.1.42 (`tests/stack/rollback-0043.sh`), ver [v0.1.43](../operations/v0.1.43.md). Concurrencia con una aprobación (`la_accion_y_una_aprobacion_concurrentes_no_dejan_estados_intermedios`): sin órdenes repetidos, y o bien la acción gana y la aprobación posterior sigue el ajuste, o bien la confirmación queda en `409 stale_preview` sin cambios. Complementa [ADR-031](ADR-031-conexiones-automaticas-por-aprobacion.md).

## Problema

[ADR-031](ADR-031-conexiones-automaticas-por-aprobacion.md) conecta automáticamente a un dispositivo con los ya aprobados **si el ajuste de la red estaba activo cuando se aprobó**. Los dispositivos aprobados antes de la migración `0019` tienen orden de aprobación 0 y ningún ajuste: no originan conexiones automáticas entre ellos, y activar el ajuste después no cambia eso.

Una red existente con varios dispositivos ya aprobados solo puede conectarlos entre sí creando una política manual por pareja. Eso no escala (hay un máximo de 256 políticas manuales por red, y n dispositivos son n·(n−1)/2 parejas) y es justo lo que ADR-031 quiso evitar. En el piloto, las cinco redes existentes están en ese caso.

## Decisión

Una **acción puntual por red**, pedida por un owner o admin: «Conectar todos los aprobados actuales». Tras ella, todo par de dispositivos aprobados en ese momento tiene conexión automática, salvo las excepciones que ya existan.

La acción no crea tablas, ni políticas, ni formato firmado nuevo, y el emisor de configuraciones no cambia. Reutiliza la regla de ADR-031 (`issue::Network::linked`: decide el dispositivo aprobado más tarde, con el ajuste activo en su aprobación, salvo excepción). Para conseguir que esa regla dé «conectado» en todos los pares, en una sola transacción y bajo el mismo bloqueo de red que usa `record_approval`:

1. A cada dispositivo **aprobado** de la red se le pone `auto_connect_on_approval = true`.
2. A los que tienen `approval_order = 0` se les asigna un orden único a continuación del máximo actual, ordenados por `COALESCE(approved_at, enrolled_at)` y, a igualdad, por `id`. Dos órdenes iguales no se conectan (`Ordering::Equal`), así que el orden único es imprescindible. Los que ya tienen orden lo conservan.
3. Se valida la red entera (`validate_network`), como en cualquier aprobación. Si algún agente afectado no puede representar el resultado, la acción se rechaza completa con `409 config_v3_required` o `409 policy_overflow` y el dispositivo causante; no queda ningún cambio parcial ni se trunca ningún par.

Reglas que se mantienen:

- **No cambia `networks.auto_connect`.** La acción y el ajuste son independientes: la acción concede lo que existe hoy; el ajuste decide qué pasa con las aprobaciones futuras.
- **Las excepciones se conservan.** Lo que un administrador quitó con `DELETE .../auto-peers/{peer}` sigue quitado. La respuesta dice cuántas parejas siguen excluidas.
- **Las políticas manuales no se tocan**, ni se crean nuevas.
- **Solo participan los aprobados.** Pendientes y revocados quedan fuera; un dispositivo aprobado después sigue el ajuste de la red.
- **Alcance del permiso:** el de ADR-031. Cubre los dispositivos; no concede por sí solo subredes anunciadas, funciones de administración ni acceso a otras redes.
- **Idempotente.** Repetirla no cambia nada y informa de cero parejas nuevas.

## API y panel

- `GET /api/v1/networks/{net}/connect-approved` (owner o admin): **vista previa**, no escribe. Devuelve `approved` (dispositivos), `pairs_total`, `pairs_new`, `exceptions_kept`, `manual_approved` (aprobados con el ajuste desactivado: pasarán a conectarse con todos) y `fits` (si la red cabe; si no, la causa y el dispositivo).
- `POST /api/v1/networks/{net}/connect-approved` (owner o admin, con CSRF) con `{"approved": N}`. `N` debe coincidir con el número de aprobados en ese momento; si no, `409 stale_preview` y no se cambia nada, para que nadie confirme algo distinto de lo que vio. Responde lo mismo que la vista previa más `applied: true`.
- **Panel:** un botón junto al ajuste en la configuración de la red. Abre una confirmación con la vista previa y la advertencia de ADR-031 para redes segmentadas. Las conexiones creadas por la acción se ven como automáticas, igual que las demás.
- **Auditoría:** una entrada `network.connect_approved` con, por cada dispositivo modificado, su `approval_order` y `auto_connect_on_approval` anteriores. Permite deshacerla sin depender de la memoria de nadie.
- La CLI queda fuera de esta decisión.

## Alternativas descartadas

1. **Una política `any↔any`.** ADR-031 la descarta: es un permiso global que no admite excepciones por pareja y gasta la cuota de políticas manuales.
2. **Una política por pareja.** Es el estado actual: no escala y no es lo decidido.
3. **Una marca de época por red** (todo par aprobado antes de la fecha E está conectado), calculada al emitir. Es más limpia a largo plazo, pero exige una migración y cambiar `linked` y la emisión, es decir, tocar el camino que firma las configuraciones, para una acción que se usa una vez por red.
4. **Revocar y volver a enrolar** cada dispositivo. La revocación es una acción de seguridad, no un atajo de configuración, y corta el servicio del equipo.

## Riesgos y límites

- **Pierde información de orden.** Los órdenes y ajustes anteriores solo quedan en el registro de auditoría. Es aceptable porque tras la acción todos los ajustes son `true` y el orden relativo deja de influir.
- **Cambia el acceso de lo que se aprobó «en manual».** Un dispositivo aprobado deliberadamente con el ajuste desactivado (el «D» del ejemplo de ADR-031) pasa a conectarse con todos. Por eso la vista previa informa de `manual_approved` y la acción se llama «todos los aprobados actuales».
- **Redes segmentadas:** no deben usarla. Es la misma advertencia que ADR-031 hace para activar el ajuste.
- **Un control plane anterior a la 0.1.36** no emite las conexiones automáticas. Tras volver a esa versión, estos dispositivos pierden esos pares hasta volver a subir. Igual que en ADR-031; se comprueba antes de desplegar, no se presupone.
- **Capacidad:** mismos límites que ADR-031 (499 vecinos por dispositivo con `config_v3`; 128 automáticos para agentes anteriores). Un rechazo es atómico y accionable.

## Evidencia exigida antes de anunciar soporte

- Pruebas de integración contra PostgreSQL real: el ejemplo de ADR-031 (A y B en manual, C con ajuste, D sin ajuste) tras la acción; idempotencia; excepciones intactas; políticas manuales intactas; revocados y pendientes excluidos; aislamiento entre redes; concurrencia con una aprobación; `stale_preview`; permisos (un `member` no puede y sin CSRF se rechaza); rechazo atómico con un agente sin `config_v3` por encima de 128 vecinos, sin cambios parciales; deshacer desde la auditoría.
- Un ensayo de laboratorio (variante de `tests/network-lab/e2e-auto.sh`): red con dispositivos aprobados en manual, acción, y tráfico permitido entre todos y denegado hacia fuera de la red y con las excepciones.
- Contrato OpenAPI sin deriva y un ensayo de retroceso a la versión anterior, como el de `0019`.

## Uso en el piloto

Orden recomendado por red: decidir si es abierta o segmentada; si es abierta, activar el ajuste y ejecutar la acción tras revisar la vista previa. Una red segmentada, con muchas políticas manuales hechas a medida, se queda como está.
