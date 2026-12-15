<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-043: Firma externa de la clave raíz

- **Estado:** **Aceptado** el 2026-12-15 por el responsable del proyecto, con la propuesta OpenSpec `firma-externa-de-la-raiz`. **Implementado:** `root-public` (#589) y `--root-signer` con `--root-public` y `--root-signer-timeout` en `issuer-init` e `issuer-cert`; uso en [firma-externa-de-la-raiz](../operations/firma-externa-de-la-raiz.md).
- **Relacionados:** [ADR-005](ADR-005-custodia-clave-raiz.md) (custodia de la raíz; este ADR cumple su «token hardware antes del piloto» sin elegir token), [ADR-002](ADR-002-revocacion-lease.md), `docs/protocol/signed-config-v1.md`.

## Contexto

ADR-005 exige que la raíz viva en un token hardware antes del piloto, y la elección del token es del responsable. Hoy `root-init` genera una semilla y `issuer-init` / `issuer-cert` la leen de un fichero, así que la raíz solo puede ser software. Esperar a tener el token para escribir el código bloquea P1 sin motivo: el código no necesita saber qué token es.

## Decisión

1. **La CLI deja de necesitar la semilla para emitir un certificado de emisor.** Basta la clave pública raíz y un **firmante externo**: un ejecutable que el operador indica con `--root-signer`.
2. **Contrato del firmante.** La CLI construye los bytes exactos que Ed25519 debe firmar (prefijo de dominio `atenea-one/issuer-cert/v1\0` seguido de los 114 primeros bytes del certificado, sin cambios respecto a hoy), los escribe por la entrada estándar y lee de la salida estándar **exactamente 64 bytes**: la firma Ed25519 en bruto. Código de salida distinto de 0, otra longitud o un límite de 120 s sin respuesta es un fallo y no se escribe nada.
3. **La CLI verifica antes de escribir.** La firma recibida se comprueba contra la clave pública raíz indicada con `--root-public`; si no verifica (token equivocado, clave rotada, bytes alterados) el certificado no se escribe. Con esto un firmante defectuoso o malicioso no puede producir un certificado que los agentes rechazarían.
4. **El formato del certificado, los dominios y la verificación en agentes y control plane no cambian.** Los agentes no distinguen una raíz software de una en token.
5. **No se implementa ningún protocolo de token** (PKCS#11, PIV, OpenPGP, FIDO2). El operador escribe un envoltorio de unas líneas con la herramienta de su token; el repositorio puede aportar ejemplos sintéticos en `docs/operations/` cuando el token esté elegido. Un token que no firme Ed25519 en bruto no sirve: se comprueba al elegirlo.
6. **La semilla en fichero sigue existiendo** (`--root`) para laboratorio y como camino de recuperación; `--root` y `--root-signer` son excluyentes. `root-init` no cambia. Se añade `root-public` para extraer la clave pública a un fichero desde la semilla o importarla desde hex.

## Alternativas descartadas

- Enlazar una biblioteca PKCS#11/PIV en la CLI: superficie grande, `unsafe` (prohibido por el repositorio) y atada a un token que aún no existe.
- Dejar el modo de fichero y documentar el token a mano: no deja la verificación previa a la escritura ni un camino ensayable.

## Consecuencias

- La raíz puede estar en un token, en otro equipo o en un `age` descifrado en un proceso aparte sin cambiar la CLI.
- La confianza en el firmante se limita a «devuelve una firma válida»: no puede cambiar el contenido, porque la CLI lo construye y verifica.
- El firmante ve los bytes que firma; si el token no muestra qué firma, el operador confía en la CLI. Aceptado: es la misma confianza que hoy.

## Sin comprobar

- Ningún token real hasta que el responsable lo elija; se probará con un firmante software y un envoltorio de ejemplo.
