<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-040: Rotación de la clave de envoltura de las raíces gestionadas

- **Estado:** **Aceptado** por el responsable el 2026-12-08 (diseño A: resellado offline, todo o nada; el procedimiento solo se documenta, sin playbook). Decisión de seguridad: no inventa ninguna primitiva ni cambia ningún formato firmado ni el guardado.
- **Relacionados:** [ADR-029](ADR-029-redes-gestionadas-por-el-servidor.md) (D3: la raíz gestionada vive cifrada con una clave de envoltura), [ADR-005](ADR-005-custodia-clave-raiz.md), [cuentas y redes compartidas](../operations/cuentas-y-redes-compartidas.md#operador-la-clave-de-envoltura).

## Contexto

Las raíces de las redes gestionadas se guardan en `networks.root_wrapped` como `nonce (24) ‖ XChaCha20-Poly1305(semilla)`, con el id de la red como dato asociado y una única clave (`ATENEA_CP_ROOT_WRAP_KEY_FILE`). ADR-029 dejó dicho que cambiar esa clave deja ilegibles las raíces guardadas y que no había rotación. Sin ella, un operador que sospecha que la clave se filtró (o que la quiere cambiar por política) solo puede esperar a que alguien reincorpore cada red a mano: **perder la clave equivale a perder todas las raíces**, y no poder cambiarla equivale a no poder reaccionar a su compromiso.

## Decisión

**Resellado offline, todo o nada.** Subcomando del control plane:

```
atenea-control-plane rotate-wrap-key --old FICHERO --new FICHERO [--dry-run]
```

- Lee las dos claves con las mismas reglas que la de producción (fichero regular 0400 o 0600, 64 dígitos hexadecimales) y rechaza que sean la misma.
- En **una sola transacción** (con el mismo bloqueo consultivo que la creación de redes, para que no nazca ninguna red con la clave vieja a mitad de la rotación) recorre las redes con `root_mode = 'managed'`. Por cada una: descifra con `--old`; comprueba que la semilla descifrada da el `root_anchor` guardado; la vuelve a cifrar con `--new` (nonce nuevo, mismo dato asociado); comprueba que lo recién cifrado abre con `--new` y da la misma semilla; actualiza la fila y deja un evento de auditoría `network.root_rewrap` (`actor_kind = system`).
- Si **cualquiera** de esos pasos falla, la transacción se deshace y no cambia ninguna fila; el mensaje nombra la red, nunca la clave ni la semilla.
- `--dry-run` hace todo lo anterior y deshace al final: sirve de simulacro y de comprobación previa («¿abren todas con la clave vieja?»).
- La semilla en claro vive solo en memoria (`Zeroizing`), igual que al renovar un certificado.
- No cambia el formato guardado ni requiere migración: el resellado produce el mismo `nonce ‖ texto cifrado`.

**Procedimiento** (en la guía de operación): copia de la base y de las claves; `--dry-run`; **parar el control plane**; rotar; sustituir `wrap.key` por la clave nueva (y su copia en el lugar seguro); arrancar. Parar el servidor es parte del procedimiento, no una opción: el subcomando no puede saber si hay uno vivo, y un servidor vivo con la clave vieja crearía raíces que la nueva no abre o fallaría al renovar los certificados de todas las redes hasta el reinicio.

## Alternativas descartadas

- **Dos claves a la vez (actual y anterior) con identificador de clave en el blob y resellado en segundo plano.** Permite rotar sin parada, pero cambia el formato guardado (prefijo de versión y de clave, lectura de blobs heredados), añade un segundo secreto a Compose, Ansible y `bootstrap.py`, y más superficie en un sitio cuyo error pierde raíces. Si la parada deja de ser aceptable, se puede añadir encima de esto sin deshacerlo (el resellado sería el mismo paso).
- **Resellar al arrancar si hay una clave anterior configurada.** Mezcla el arranque con una escritura masiva y haría que un fichero equivocado dejara el servidor a medias.
- **Un playbook o script de operador que pare, copie, rote y arranque.** Descartado por ahora por el responsable: se documenta el procedimiento.

## Consecuencias

- La clave de envoltura se puede cambiar sin reincorporar equipos; los certificados de emisor vigentes siguen siendo válidos (no se toca ni la raíz ni el ancla), solo cambia cómo se guarda la semilla.
- **Hay una ventana de parada** del control plane durante la rotación (segundos o pocos minutos: es una actualización de filas), y el operador debe sustituir `wrap.key` antes de arrancar. Arrancar con la clave vieja después de rotar no pierde datos (las raíces ya sellan con la nueva y simplemente no abren: no firma, no renueva, y las redes nuevas se crean con la clave vieja, que es lo que **no** hay que hacer); la guía lo dice.
- La copia previa a la rotación conserva las raíces selladas con la clave vieja: **hay que guardarla junto a la clave vieja** hasta decidir que ya no se vuelve atrás, y destruir ambas cuando proceda.
- **No cubre** un compromiso ya ocurrido: quien tuvo la clave vieja y una copia anterior de la base sigue pudiendo abrir las raíces de esa copia. Rotar la clave de envoltura no cambia las raíces; si hay que invalidarlas, hay que crear otra red (otra raíz).
- **Sin comprobar:** una rotación contra una base real de producción con muchas redes (el coste es lineal en el número de redes gestionadas) y el procedimiento completo con Compose.
