<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-035: Cliente móvil (Android e iPhone)

- **Estado:** **Aceptado** el 2026-12-02 por el responsable. Fases 0 a 2 implementadas (núcleo `atenea-one-core`, `atenea-mobile` con UniFFI y dos apps de spike); la UI (fase 4) pasó a [ADR-036](ADR-036-ui-movil-multiplataforma.md) y las claves a [ADR-037](ADR-037-clave-de-almacenamiento-movil.md), ambos implementados en parte. Se acepta la dirección (apps nativas sobre `atenea-one-core`). El spike de la fase 2 se midió con huecos (ver «Resultado del spike»); la puerta de decisión se cerró con datos parciales y condiciones para la fase 3, y la de iOS sigue abierta.
- **Relacionados:** [ADR-008](ADR-008-clientes-windows-macos.md) (cinco fronteras de plataforma, solo cliente), [ADR-018](ADR-018-union-solo-con-el-codigo.md) (alta con el código), [ADR-030](ADR-030-cambio-de-red-y-despertar.md) (cambio de red y despertar), [ADR-031](ADR-031-conexiones-automaticas-por-aprobacion.md) (quién se conecta con quién). Diseño y plan: `docs/superpowers/specs/2026-12-02-movil-design.md` y `docs/superpowers/plans/2026-12-02-movil-fases-0-a-2.md`.

## Contexto

Hoy hay clientes de Linux, macOS y Windows. El sitio dice que Atenea One no tiene clientes móviles. El responsable quiere uno para uso interno y de unos cinco usuarios cercanos, todos con iPhone y algunos también con Android, distribuido solo por TestFlight y Play interno, sin publicar en las tiendas.

Hechos leídos en el repositorio:

- `atenea-agent` es un crate solo binario. El motor (`engine.rs`, unas 5.000 líneas), `run.rs`, `coord.rs`, `sync.rs`, `state.rs` y `netwatch.rs` viven dentro de él.
- Ya son crates reutilizables `crypto`, `identity`, `nat-traversal`, `policies`, `protocol` y `relay-core`.
- ADR-008 definió las fronteras de plataforma (`TunDevice`, `HostNetwork`, IPC local, ficheros privados, ciclo de vida). Una plataforma nueva es un backend de ellas. `TunDevice` es hoy un `struct` que envuelve el TUN nativo, no un trait.
- `HostNetwork` ejecuta órdenes del sistema (`route`, resolver, NRPT). En móvil no hay root ni esas órdenes: las rutas y el DNS se declaran al sistema al crear el túnel.
- El workspace fija `unsafe_code = "forbid"`. `crates/tunnel` no hereda ese lint, porque necesita `unsafe`.

## Decisiones

### 1. Aplicaciones nativas sobre un núcleo Rust compartido

Swift en iOS (SwiftUI y una extensión de túnel `NEPacketTunnelProvider`) y Kotlin en Android (Compose y un `VpnService`). El núcleo es un crate de librería `atenea-one-core`, resultado de mover los módulos del agente sin refactorizar el motor. `atenea-agent` pasa a ser un binario fino. Los bindings de Swift y Kotlin los genera UniFFI desde un crate `atenea-mobile`.

Se descartaron Flutter y otras interfaces multiplataforma bajo la premisa de que la UI era de unas cinco pantallas. **Esa premisa cambió el 2026-12-03:** el responsable pidió que la app móvil tenga todo lo que tiene la de escritorio (spec, objetivo 6) y una UI multiplataforma. El túnel y el núcleo siguen siendo nativos, como aquí se decide; la interfaz pasa a ser la SPA de escritorio en un WebView, según [ADR-036](ADR-036-ui-movil-multiplataforma.md), que sustituye la parte de este apartado sobre SwiftUI y Compose.

### 2. Solo cliente

Como macOS y Windows (ADR-008 §2), el móvil consume rutas y DNS y **no sirve subredes**. `advertise_routes` se rechaza al arrancar con un error que nombra el móvil. No se instala SNAT ni se cambia el reenvío. La administración de la red sigue en el panel.

### 3. El TUN entra por canales

`TunDevice` gana un origen por **canales acotados**, con `recv` y `send` iguales a los de hoy: el cliente nativo empuja y recoge los paquetes y los canales descartan paquetes cuando se llenan en vez de crecer sin límite. Disponible en todas las plataformas, así se prueba en Linux.

- **iOS:** la extensión lee y escribe `packetFlow` (callbacks, ver «Resultado del spike»); no se ha medido su rendimiento máximo.
- **Android:** `VpnService` entrega un descriptor, pero el puente lo lee y escribe en Kotlin (`Os.read`/`Os.write` con `poll`, porque el descriptor es no bloqueante) y lo conecta a los mismos canales. Se escribió y probó un origen por descriptor de fichero en Rust con `unsafe`, pero ningún cliente lo usa; se retiró y no queda `unsafe` nuevo en el núcleo.

### 4. Backend de red móvil que no ejecuta órdenes

`platform/mobile.rs` implementa `HostNetwork` acumulando direcciones, rutas, DNS y MTU. La capa nativa lee esa instantánea y la declara al sistema. `supports_subnet_routing()` es `false` y `set_snat` devuelve un error.

### 5. Custodia de claves

Las claves privadas del dispositivo viven en el **Keychain** de iOS y en el **Android Keystore**, con el fichero de estado cifrado, y no entran en copias de seguridad del sistema. En iOS la **extensión** es dueña de las claves y de la firma, porque es la que corre el motor. La app pide el alta y el estado a través de un App Group y no maneja la clave privada. El núcleo recibe un almacén de secretos por interfaz, igual que `PrivateFiles` en el escritorio.

**Enmienda (2026-12-11): la app sí maneja las claves de la red.** El párrafo anterior no describe el código actual. `networkJoin` corre en el proceso de la app (`apps/ios/App/App/AteneaPlugin.swift`): `device_create` crea `noise.key` e `identity.key` en la carpeta de cada red (`crates/mobile/src/ops.rs`), y `networkLeave` borra esa carpeta. La app también instala la clave de almacenamiento del Keychain en su proceso (`StorageKey.ensure`), como la extensión. Sigue en pie que el motor corre en la extensión. La custodia vigente, con su alcance y sus límites, está en [ADR-037](ADR-037-clave-de-almacenamiento-movil.md).

### 6. El usuario activa el túnel

En esta entrega el usuario enciende y apaga el túnel con un interruptor en la app. La conexión automática por aprobación de ADR-031 decide qué dispositivos se ven entre sí, no cuándo está encendido el túnel. «Conectar bajo demanda» o siempre activo queda fuera.

### 7. Sockets del propio motor

El motor crea sockets UDP y TCP por sí mismo (relay, vigilancia de red, cliente HTTPS del coordinador). En Android se eligió excluir la propia app del túnel con `addDisallowedApplication`; no hace falta `protect()` por socket. En iOS los sockets de la extensión salieron fuera del túnel en las pruebas (el túnel funcionó sin ningún ajuste).

### 8. Lints: excepción de `crates/mobile`

UniFFI genera código `unsafe`. `crates/mobile` no hereda `[workspace.lints]`, como hace hoy `crates/tunnel`, con un comentario que enlaza este ADR. El resto del workspace sigue con `unsafe_code = "forbid"`.

### 9. Compilación y distribución

- Android se compila en local con el SDK y el NDK. iOS se compila en el Mac por SSH: el árbol limpio se copia a una carpeta temporal y se ejecuta `xcodebuild` allí. El alias del Mac va en una variable de entorno, nunca en el repositorio.
- La firma usa la cuenta ya iniciada en Xcode. Si `codesign` por SSH no funciona sin interfaz gráfica, se firma con una clave de API de App Store Connect; si tampoco, el puente deja de ser automático y se avisa antes de seguir.
- Solo compilaciones de desarrollo. **Subir a TestFlight y a Play son entregas separadas** que piden autorización expresa.
- Los testers de iOS entran como miembros del equipo de App Store Connect (interno) o como testers externos (la primera build pasa Beta App Review). Se decide en la fase 6.

## Resultado del spike (fase 2)

Mediciones del 2026-12-02. Detalle, método y límites en `docs/operations/movil-spike-resultados.md`. Android: emulador (Android 14, API 34, x86_64). iOS: un iPhone 15 Pro Max con iOS 27.2.1, Wi-Fi, build de desarrollo firmada.

| Cuestión | Resultado |
|---|---|
| Memoria de la extensión de iOS con el motor completo | Huella 2,6 MB antes de `start()`, 3,2 MB en reposo, 6,2 MB tras una ráfaga de 2000 paquetes y 6,6 MB a los ≈ 28,5 min. Límite observado ≈ 50 MiB. Cabe con holgura. **Sin medir:** una hora; la huella creció unos 0,4 MB en 25 min tras la ráfaga y no se sabe si es fuga o ruido. |
| Lectura de paquetes en iOS | Callbacks de `packetFlow`. Ping 20/20 (rtt medio 4,9–7,5 ms) y ráfaga 2000/2000. **Sin medir:** rendimiento máximo. Aceptable para el spike; no se ha probado en TestFlight. |
| `protect()` o `addDisallowedApplication` en Android | **`addDisallowedApplication(packageName)`.** Ping 20/20 y control negativo correcto. `SocketHook` no hace falta. |
| Vida del túnel con pantalla bloqueada y ahorro de batería | Android (emulador): Doze profundo forzado con pantalla apagada 15/15; 20 min con ping cada 2 s, 600/600 y memoria estable. iOS: **parcial**: 15 min 50 s con el teléfono bloqueado y la extensión viva (huella estable), sin tráfico verificado durante el bloqueo. Batería **sin medir** en ambos. |
| Reconexión al pasar de Wi-Fi a datos | **Android (emulador): funciona.** Con el Wi-Fi apagado 30 s el túnel sigue por la red de datos, con rachas de ≈ 0,75 s perdidas en cada cambio. Una primera medición mostraba cortes de 43 s por un defecto del par de prueba, ya corregido (el motor detectaba el cambio y renegociaba). Sin medir con operador real. **iOS: sin medir.** |
| Versiones mínimas de iOS y Android | iOS 17.0 (`IPHONEOS_DEPLOYMENT_TARGET`) y compilado con éxito; probado solo en iOS 27.2.1. Android probado solo en API 34. No se ha fijado un mínimo verificado. |

**Veredicto de la puerta de decisión (con datos parciales, aceptado por el responsable el 2026-12-02).** El motor completo cabe en la extensión de iOS con mucho margen, así que no se activa ninguna de las salidas de recorte y **iOS sigue en la beta**. Android es viable con `addDisallowedApplication`. Condiciones antes de la fase 3:

1. Comprobar la reconexión de Android con un operador real (el emulador no reproduce NAT de operador, CGNAT ni IPv6).
2. Medir en iOS Wi-Fi a datos, pantalla bloqueada y una hora, con el iPhone en la mano.
3. Repetir lo esencial en un Android físico: operador real, batería y limitadores de fabricante.
4. Fijar versiones mínimas tras probarlas.

Si alguna de ellas falla en iOS, se vuelve a la puerta de decisión original: (1) recortar o reestructurar el motor; (2) modo reducido acordado con el responsable; (3) sacar iOS de la beta, que vaciaría casi toda la beta y se decide con el responsable, no por defecto.

## Consecuencias

- Una plataforma nueva sigue siendo un backend de las fronteras de ADR-008, no una bifurcación del agente.
- Extraer `atenea-one-core` toca el agente de escritorio. El criterio de salida es que sus tests pasen sin cambiar ninguna aserción, en Linux, macOS y Windows.
- Una sola base de interfaz, la SPA de `apps/desktop` en un WebView (ADR-036), y código nativo solo para el túnel y el puente de plugins.
- Sin cambios de protocolo, de formato firmado ni de servidor. Los pares 0.1.43 y los clientes móviles hablan igual.
- El alta con el código de unión vive hoy en `apps/cli` y habrá que llevarla a una librería compartida. Es trabajo de la fase 4.
- La beta de iOS depende de cerrar las condiciones de la puerta de decisión, no solo del spike.
