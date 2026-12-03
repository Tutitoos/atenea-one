<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-037: Clave de almacenamiento del móvil en Keystore y Keychain

- **Estado:** **Implementado** el 2026-12-03 en Android (probado en emulador) y en iOS (compilado y firmado; **no ejecutado**). Cierra el punto «claves en ficheros y no en Keystore/Keychain» de ADR-035 §5 y ADR-036.
- **Relacionados:** [ADR-035](ADR-035-cliente-movil.md) §5, [ADR-036](ADR-036-ui-movil-multiplataforma.md).

## Contexto

Las claves privadas del dispositivo (`noise.key`, `identity.key`) y el estado del motor (`state.bin`, `config.bin`) eran ficheros 0600 dentro del directorio privado de la app. Es lo que hace el escritorio y lo que el sandbox del móvil ya protege de otras apps, pero ADR-035 §5 pedía más: que no se puedan leer sin una clave que custodie el sistema.

## Decisión

1. **Una clave de 32 bytes, custodiada por el sistema.** Android la genera aleatoria y la guarda envuelta con una clave AES-GCM del Android Keystore (no exportable) en `noBackupFilesDir`. iOS la guarda en el Keychain (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, sin sincronizar), en un grupo de acceso compartido por la app y la extensión de túnel.
2. **El núcleo solo cifra.** `atenea_crypto::vault` recibe la clave una vez por proceso (`install_storage_key`) y cifra con XChaCha20-Poly1305 los cuatro ficheros privados de cada red. El nombre del fichero va como dato asociado: un fichero copiado sobre otro no se abre. Formato: `ATV1` ‖ nonce (24) ‖ texto cifrado ‖ etiqueta (16).
3. **Sin clave instalada nada cambia.** El escritorio no la instala y sigue con ficheros 0600 (y DPAPI en Windows). En Android e iOS, `network_join`, `network_leave`, `network_start_config` y `start` se niegan si falta («el almacén de claves del sistema no está inicializado»): no hay ruta que escriba claves en claro por olvido.
4. **Migración en el primer arranque.** `install_storage_key` cifra in situ, de forma atómica y 0600, los ficheros que ya existían en claro. Es idempotente. Un fichero sin la marca `ATV1` se sigue leyendo si aún no se ha migrado.
5. **Si la clave no se puede abrir, se falla.** Un envoltorio ilegible (Android) o un elemento del Keychain que no se puede leer (iOS) da un error con instrucciones; nunca se genera una clave nueva en silencio, porque dejaría huérfanas las claves ya cifradas. Hay que borrar los datos de la app y unirse de nuevo.

## Consecuencias

- Un volcado del directorio de la app, o una copia de seguridad que lo incluya, no da las claves privadas: sin la clave del Keystore o del Keychain, de este dispositivo, no se abren. En iOS además se marca la raíz del App Group como excluida de las copias (mejor esfuerzo).
- **No protege** contra código que corra dentro de la propia app o de la extensión (puede pedir la clave al sistema), ni contra un dispositivo con root/jailbreak. Es defensa en profundidad, no aislamiento nuevo.
- El token de unión nunca se escribe en disco; `config.toml`, `agent.toml` y `network.json` no son secretos y quedan en claro.
- Cada proceso tiene una sola clave: la app y la extensión de iOS leen la misma del Keychain. Una instalación con redes ya unidas en claro las cifra al abrir la app o al arrancar el túnel, lo que ocurra antes.
- Cambiar de móvil o reinstalar obliga a unirse de nuevo: es la consecuencia buscada de `ThisDeviceOnly`.

## Comprobado y pendiente

- **Probado:** el formato (altera un bit, otra clave, otro nombre, truncado: se rechaza), la lectura y escritura por el motor y por el alta, y la migración con redes unidas en claro (tests de `atenea-crypto`, `atenea-core`, `atenea-enroll` y `atenea-mobile`). En un emulador de Android 14 la app arranca, crea el envoltorio (60 bytes: IV de 12, clave de 32, etiqueta de 16) y responde con la clave instalada.
- **No probado:** iOS en un dispositivo (la firma con la entitlement `keychain-access-groups` y la compilación de ambos objetivos sí pasaron); que la app y la extensión de iOS compartan de hecho el elemento del Keychain; la migración de una red unida en un dispositivo; Android con el teléfono reiniciado o sin bloqueo de pantalla; hardware seguro (StrongBox) en Android, que no se pide.
- El estado cifrado impide que un fichero modificado se acepte, pero **no hay anti-rollback del fichero entero**: restaurar un `state.bin` cifrado antiguo sigue siendo posible para quien ya pueda escribir en el directorio de la app. El motor ya guarda el estado anti-rollback para eso (contrato §3); este ADR no lo cambia.
