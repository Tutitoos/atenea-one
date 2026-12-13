<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Renovación del certificado de emisor

Cada red tiene un **certificado de emisor**: la raíz offline certifica la clave con la que el control plane firma las configuraciones. Dura como máximo 90 días y, al caducar, el control plane deja de poder emitir configuraciones válidas: los leases de los agentes (300 s más 30 s de tolerancia) expiran y la red se corta. El panel y la aplicación de escritorio avisan desde 14 días antes. Este procedimiento **renueva el certificado conservando la misma clave de emisor**. Rotar la clave de emisor (ADR-005) o la raíz (dos anclas, `--next-anchor`) son otros procedimientos y no están cubiertos aquí.

Los valores `<…>` se sustituyen con el inventario privado del operador. No copiar al repositorio claves, inventarios, direcciones ni resultados reales.

## Reglas que no se pueden saltar

1. **El serial debe ser estrictamente mayor que el vigente.** Los agentes rechazan cualquier serial menor que el mayor que han visto (`issuer_rollback`). **El control plane 0.1.6 y los anteriores no lo comprueban**: aceptan un certificado válido de serial menor y entonces la red se corta (ver «Qué pasa si te equivocas»). **Desde la 0.1.7 el servidor lo rechaza con `409 serial_rollback`** (el piloto corre una versión posterior, que lo incluye). Aun así, comprueba la versión del servidor antes de fiarte de esa protección y calcula siempre el serial desde la auditoría.
2. **Validez de 90 días como máximo.** Según el contrato, el agente rechaza ventanas mayores (no ensayado aquí).
3. **La raíz solo se usa en la estación de administración**, nunca en el VPS ni en un host expuesto (ADR-005).
4. **La clave de emisor descifrada es temporal:** fichero con permisos 0600, sin imprimirla ni pegarla en ningún sitio, y borrada al terminar. Una shell persistente no ejecuta un `trap … EXIT`: la limpieza se hace explícitamente y se comprueba.
5. **Cada red tiene su propio certificado y serial.** Si hay varias redes, se renueva cada una.

## Antes de empezar

- [ ] Fecha: hacerlo **al menos 14 días antes de la caducidad** (cuando el panel empieza a avisar), no el último día.
- [ ] Serial vigente: en el panel, **Auditoría**, último evento `network.issuer_cert`; su detalle trae `serial`. El nuevo será ese número más uno.
- [ ] Caducidad actual: panel, **Red → Certificado de emisor** (o `issuer_cert_not_after` de `GET /api/v1/networks/<uuid-red>`).
- [ ] El control plane está sano y los agentes tienen lease (la renovación no se mezcla con otras incidencias).
- [ ] Reloj de la estación de administración correcto: el certificado empieza a valer en el instante de emisión.
- [ ] Acceso a la raíz offline y a la custodia de secretos (identidad `age`/SOPS) desde la estación de administración.

## Procedimiento

1. **Descifrar la clave de emisor** de la custodia a un fichero temporal privado, sin mostrarla:

   ```sh
   umask 077
   T=$(mktemp -d)
   sops decrypt --extract '["files"]["issuer.key"]' <secretos.sops.yaml> > "$T/issuer.key"
   ```

2. **Emitir el certificado nuevo** con la raíz offline. El identificador de red va sin guiones y el serial es el vigente más uno:

   ```sh
   atenea-one issuer-cert --root <ruta-raiz.key> --issuer-key "$T/issuer.key" \
     --network-id <uuid-red-sin-guiones> --serial <N+1> --valid-days 90 --out "$T/issuer.cert"
   ```

3. **Subir solo el certificado público.** En el panel: **Red → Certificado de emisor → Reemplazar certificado**, y elegir `issuer.cert`. Por API: `PUT /api/v1/networks/<uuid-red>/issuer-cert` con `Content-Type: application/octet-stream`, sesión y CSRF. Nunca se sube una clave privada.

4. **Borrar la clave temporal y comprobarlo:**

   ```sh
   rm -rf "$T"; ls "$T"   # debe decir que no existe
   ```

## Comprobaciones posteriores

Todas deben cumplirse antes de dar la renovación por buena:

- [ ] El panel (o `issuer_cert_not_after`) muestra la caducidad nueva, unos 90 días desde hoy.
- [ ] **Auditoría** registra un `network.issuer_cert` con `serial` igual al nuevo.
- [ ] En cada equipo, en los 2 minutos siguientes: `lease_active` sigue en `true`, `config.version` avanza (configuración nueva firmada con el serial nuevo) y `sync.last_error` es `none`.
- [ ] La aplicación de escritorio deja de avisar de la caducidad.
- [ ] Apuntar el serial y la fecha de caducidad nuevos para la próxima renovación, y la fecha en que hacerla (caducidad menos 14 días).

## Qué pasa si te equivocas

| Situación | Efecto | Qué hacer |
| --- | --- | --- |
| Serial **menor** que el vigente | **Servidor 0.1.6 o anterior:** lo acepta; los agentes responden `issuer_rollback` en `sync.last_error`, dejan de recibir configuración y **pierden el lease** cuando caduca la última válida. **Servidor posterior:** `409 serial_rollback` y no cambia nada. | Si se aceptó: **volver a subir de inmediato el certificado de serial mayor**; los agentes se recuperan solos, sin tocarlos. |
| Serial **igual** al vigente | Idempotente: no pasa nada. | Nada. |
| Certificado de **otra red** o firmado por **otra raíz** | El servidor responde `invalid_certificate` y no cambia nada. | Emitirlo de nuevo con la raíz y el identificador correctos. |
| Certificado de **otra clave de emisor** | El servidor responde `wrong_issuer` y no cambia nada. | Usar la clave de emisor que el control plane tiene instalada. |
| Validez superior a 90 días | Los agentes lo rechazan (`CertExpired`, según el contrato de configuración firmada; **no ensayado**). | Emitirlo con `--valid-days` de 90 o menos. |

No borrar el estado de los agentes ni reemplazar sus anclas para saltarse un rechazo: el rechazo `issuer_rollback` se arregla subiendo el serial correcto.

## Qué se ensayó y con qué límites

Ensayado el 2026-11-02 (`tests/network-lab/issuer-renewal.sh`, que se ejecuta con `bash tests/network-lab/run-e2e.sh issuer-renewal.sh`): control plane real, PostgreSQL, Dex y un agente real en el laboratorio, con **raíz y emisor desechables**. Con el control plane 0.1.6 pasaron 28 comprobaciones y con el de `main` (que rechaza el serial menor) 31, todas correctas:

- Renovación del serial 1 al 2 y de 30 a 90 días: el servidor informa la caducidad nueva, la auditoría registra `serial: 2`, el **lease no cayó ni una vez** durante 30 s muestreados cada segundo, el agente recibió una configuración firmada con el serial 2 y no hubo errores.
- Subir otra vez el mismo serial es idempotente.
- Rechazos del servidor: certificado de otra red, de otra raíz y de otro emisor (`wrong_issuer`), sin cambiar el certificado vigente.
- **Serial menor, servidor 0.1.6 (medido):** aceptó el serial 1 después del 2; el agente lo informó como `issuer_rollback`, aumentaron sus errores de sincronización y se quedó sin lease; al volver a subir el serial 2 recuperó el lease y el error desapareció solo.
- **Serial menor, servidor de `main` (medido):** `409 serial_rollback`, el certificado vigente no cambia, no se registra auditoría y el agente no nota nada (lease sin caídas durante 25 s muestreados). Si el certificado menor llega al servidor por otra vía (se simuló escribiéndolo en la base de datos, como tras restaurar una copia), el agente lo rechaza igualmente y falla cerrado; subir el mayor lo recupera.

Ensayado también el mismo día **con las claves reales** (raíz offline y clave de emisor de la custodia) sobre una red de prueba desechable en el servidor real, ya borrada: serial 1 de 7 días y renovación a serial 2 de 90 días, aceptados por el servidor, con la caducidad y los eventos de auditoría esperados. Sin agentes en esa red.

Ensayado el 2026-11-03 el **procedimiento completo con un script privado del operador** (calcula el serial siguiente desde la auditoría, exige confirmar escribiendo el nombre de la red, descifra raíz y clave de emisor a un directorio 0700 que borra siempre y comprueba, sube solo el certificado público y verifica caducidad y auditoría), sobre una red desechable con **un dispositivo real** unido y aprobado, con las claves reales de emisor y una raíz desechable:

- Renovación del serial 1 al 2 (10 días) y, después, al 3: caducidad esperada, evento de auditoría con el serial nuevo y ningún directorio temporal restante. El dispositivo mantuvo `lease_active`, su `config.version` avanzó y el emisor que informa pasó a la caducidad nueva en unos 100 s, sin `sync.last_error`.
- Abortos sin cambiar nada en el servidor: confirmación incorrecta o ausente, serial igual o menor que el vigente, validez de más de 90 días, red desconocida, y con la raíz tomada de una **copia cifrada** (de pruebas): passphrase incorrecta, suma de la copia que no coincide y miembro inexistente.
- **Límites:** no se ejecutó sobre las redes reales ni con la copia cifrada y la passphrase reales (se usó una copia de pruebas con la misma cifra y formato), y el script no comprueba por sí mismo los equipos (lease y `config.version`): esa comprobación sigue siendo manual.

Límites, sin comprobar:

- El laboratorio usa validez de configuración de 40 s y un solo agente; los plazos de producción son 300 s más 30 s de tolerancia.
- Con un agente **apagado** durante la renovación sí se ensayó en laboratorio (35 comprobaciones el 2026-11-02): se subió el serial 3 con el agente parado más tiempo que la validez de la configuración, y al volver recuperó el lease sin intervención. No se probó renovar **después** de que el certificado haya caducado, ni en el piloto con un equipo real apagado.
- La pantalla «Reemplazar certificado» del panel **sí se ejercitó en el piloto** el 2026-11-02 con un navegador headless, subiendo el **mismo serial** ya instalado (idempotente): el diálogo muestra el ejemplo `<serial vigente + 1>` y la regla del serial, el servidor acepta la subida, y la caducidad, el lease de los agentes y el tráfico no cambian. **Efecto a tener en cuenta:** una subida con el mismo serial no cambia el certificado pero **registra un evento de auditoría `network.issuer_cert` más**.
- El **rechazo del serial menor sí se probó en el piloto** el 2026-11-02, por API y con autorización expresa, con el serial 2 preparado para restaurarlo de inmediato: un certificado serial 1 con el serial 2 instalado devolvió `409 serial_rollback` y no cambió nada (ni la caducidad ni la auditoría: el rechazo no deja evento). **Límite:** no se probó desde la pantalla ni con la aplicación de escritorio.
- El ensayo no incluyó el piloto; la renovación real se hizo después (ver «Renovaciones realizadas»).

## Renovaciones realizadas

| Fecha | Red | Cambio | Resultado |
| --- | --- | --- | --- |
| 2026-11-02 | piloto | serial 1 a 2, 90 días (caduca el 2027-01-31) | Subido por la API, el mismo endpoint que usa el botón del panel (el botón no se manejó). El servidor informó la caducidad nueva y la auditoría registró `serial: 2`. Los tres equipos recibieron configuraciones emitidas tras la subida: el lease no cayó en ningún momento observado (el Mac se muestreó cada unos 25 s durante 3 minutos y recibió tres configuraciones seguidas; el CT y el VPS se comprobaron al cabo de unos 4 minutos), sin `sync.last_error` ni errores de configuración, con 0 errores en el control plane, 9 de 9 servicios sanos y 11 de 11 comprobaciones de tráfico. No se leyó el estado persistido de los agentes (es de root): que aceptan el serial 2 se deduce de que siguen recibiendo y aplicando configuraciones firmadas con el certificado nuevo. |

Próximas renovaciones, por red (vuelve a leer el serial vigente antes de renovar, no lo supongas). Leídas de la auditoría el 2026-11-03: la red del piloto, **antes del 2027-01-17**, con serial **3** (vigente: 2); la segunda red, **antes del 2027-01-17**, con serial **2** (vigente: 1, su primer certificado). Releídas el 2026-11-05: la tercera red caduca un día después, **antes del 2027-01-18**, con serial **2** (vigente: 1, su primer certificado), y la cuarta red, **antes del 2027-01-19**, con serial **2** (vigente: 1, su primer certificado; creada el 2026-11-05). Renovar antes de enero casi no gana nada, porque la validez máxima es de 90 días desde la emisión.

## Rechazo del serial menor: desde la 0.1.7

El control plane rechaza con `409 serial_rollback` un certificado de serial menor que el instalado (el mismo serial se sigue aceptando). Un certificado almacenado ilegible no lo impide, para poder repararlo. Está publicado desde la 0.1.7, con una prueba de integración contra PostgreSQL, el ensayo de laboratorio anterior y la comprobación en el piloto del 2026-11-02 (ver «Límites, sin comprobar»); el piloto corre hoy una versión posterior que lo incluye. Con un servidor 0.1.6 o anterior siguen valiendo las reglas de arriba sobre el serial menor.
