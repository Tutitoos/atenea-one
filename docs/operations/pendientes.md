# Pendientes aceptados con responsable

Los ADR se aceptaron con pendientes. Este registro les da un responsable, una condición de cierre y lo que cubre mientras tanto. **Responsable** es el responsable del proyecto (quien acepta los ADR): ninguno de estos puntos lo puede cerrar el código solo, y sin fecha prometida; si alguien más los toma, se anota aquí. Un pendiente nuevo en un ADR entra en esta tabla en la misma PR.

| ID | Pendiente | Origen | Responsable | Se cierra cuando | Mientras tanto |
|---|---|---|---|---|---|
| P1 | Elegir el token hardware (Ed25519) para la clave raíz | [ADR-005](../architecture/ADR-005-custodia-clave-raiz.md), T6 de la [matriz](matriz-de-aceptacion.md), [release](release.md) | Responsable del proyecto | Se elige el token, se ensaya la rotación de la raíz con él y el ADR lo registra. **Vencido:** el ADR lo pedía antes del piloto y el piloto ya está en marcha; hay que elegirlo o aceptar por escrito la custodia de laboratorio | Raíz fuera de todos los nodos, `age`/`scrypt` y dos copias cifradas offline (ADR-005); pérdida o compromiso exige reincorporar los dispositivos |
| P2 | Ejercer `write:grants` en el piloto | [ADR-027](../architecture/ADR-027-concesion-delegada-de-permisos.md) | Responsable del proyecto | Un dispositivo del piloto con `write:grants` concede y retira un permiso a otro de su alcance, queda en la auditoría y se anota en la nota de versión | Pruebas contra PostgreSQL 17, ensayo de retroceso `rollback-0014` (68/68) y [guía](administracion-delegada.md) |
| P3 | Acceso con GitHub como conector de Dex | [ADR-028](../architecture/ADR-028-cuentas-propias-y-redes-por-cuenta.md) | Responsable del proyecto | Registro y entrada con GitHub probados contra un Dex real y anotados en el ADR | Registro local con contraseña (probado con navegador real); no se anuncia el acceso con GitHub |
| P4 | Medir en el piloto el cambio de red y la suspensión reales | [ADR-030](../architecture/ADR-030-cambio-de-red-y-despertar.md) | Responsable del proyecto | Una suspensión real del equipo y un cambio de wifi real, con la reconexión medida de extremo a extremo y anotada en el ADR | Lógica probada con relojes y rutas inyectados; los plazos largos de antes siguen como respaldo |

## Cerrados

- **Comprobar que `member` oculta correos y secretos a un token de servicio** ([ADR-020](../architecture/ADR-020-token-de-servicio-de-solo-lectura.md)): lo cubren `apps/control-plane/tests/service_tokens.rs` (`token_reads_inventory_of_own_org`: los correos de los miembros salen nulos; `token_cannot_read_join_code`: 403).
