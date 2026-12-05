<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-039: Un mutex envenenado no tumba el servicio

- **Estado:** **Aceptado** el 2026-12-05: el responsable delegó la decisión. Decisión de robustez; no toca protocolo ni seguridad.
- **Relacionados:** `scripts/check-expect.sh` (trinquete de `clippy::expect_used`), [AGENTS.md](../../AGENTS.md).

## Contexto

Si un hilo entra en pánico con un `std::sync::Mutex` o `RwLock` tomado, el candado queda *envenenado* y todo `lock()` posterior devuelve `Err`. El código hacía `lock().expect("mutex envenenado")` en 67 sitios de producción (`crates/core/src/relay.rs`, `apps/coordinator`, `apps/relay`, `crates/observability`, `apps/control-plane/src/panel.rs`). Con eso, un único pánico en una tarea de tokio, que tokio contiene en esa tarea, hacía que cada petición o paquete posterior que tocara el mismo candado también entrara en pánico: el proceso seguía vivo pero inservible hasta que alguien lo reiniciara.

## Decisión

Se recupera el candado: `lock().unwrap_or_else(PoisonError::into_inner)` (igual con `read`, `write` y `get_mut`). El estado protegido es un conjunto de contadores, tablas por clave y colas, de modo que un pánico a medias puede dejar una actualización incompleta (un contador sin sumar, una entrada sin retirar), pero no una violación de memoria. Se prefiere seguir sirviendo con ese riesgo acotado a un servicio que falla en cadena.

## Consecuencias

- Un pánico en un manejador ya no inutiliza el resto del servicio. El pánico se sigue registrando donde ocurre, porque no se silencia.
- El estado puede quedar ligeramente inconsistente tras un pánico. Los datos que lo sufren son de difusión de presencia, estado de reenvío y métricas; ninguno es identidad ni clave.
- Los sitios nuevos con `std::sync::Mutex` o `RwLock` usan la misma forma. El trinquete `expect_used` impide volver a `expect` sin subir el límite a propósito.
- Un candado cuyo estado exija atomicidad entre varios campos y no se pueda reconstruir debe usar otra estructura (un único valor bajo el candado o un `Result` propagado) y justificarlo en su PR.
- El estado puede quedar ligeramente inconsistente tras un pánico. En el peor caso queda una asignación del relay o una presencia sin retirar hasta que caduca por su propio plazo, o un contador sin sumar; ninguno de esos datos concede acceso por sí solo (la autorización sigue exigiendo token firmado y política).

## Alternativas descartadas

| Opción | Motivo |
|---|---|
| Mantener `expect("mutex envenenado")` | Un solo pánico deja el servicio en pie pero inservible; coincide con el modo de fallo que se quiere evitar. |
| Propagar `Result` desde cada punto | Obliga a cada llamador a decidir sobre un error que no puede resolver; reproduce el pánico en otro sitio. |
| `parking_lot` | No envenena, pero añade una dependencia (con su revisión de licencias y cadena de suministro) para un efecto que ya da `into_inner`. |
