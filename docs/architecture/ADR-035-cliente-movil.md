<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# ADR-035: Cliente móvil (Android e iPhone)

- **Estado:** **Aceptado** el 2026-12-02 por el responsable, sin implementar. Se acepta la dirección (apps nativas sobre `atenea-core`); las secciones marcadas «pendiente del spike» se rellenan con mediciones reales en la fase 2 y la puerta de decisión de iOS sigue abierta hasta entonces.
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

Swift en iOS (SwiftUI y una extensión de túnel `NEPacketTunnelProvider`) y Kotlin en Android (Compose y un `VpnService`). El núcleo es un crate de librería `atenea-core`, resultado de mover los módulos del agente sin refactorizar el motor. `atenea-agent` pasa a ser un binario fino. Los bindings de Swift y Kotlin los genera UniFFI desde un crate `atenea-mobile`.

Se descartan Flutter y otras interfaces multiplataforma: el túnel sigue siendo nativo dos veces y la UI es de unas cinco pantallas, así que ahorrarían poco y añadirían un runtime y canales entre la app y la extensión.

### 2. Solo cliente

Como macOS y Windows (ADR-008 §2), el móvil consume rutas y DNS y **no sirve subredes**. `advertise_routes` se rechaza al arrancar con un error que nombra el móvil. No se instala SNAT ni se cambia el reenvío. La administración de la red sigue en el panel.

### 3. El TUN entra por descriptor o por canales

`TunDevice` gana dos orígenes, ambos con `recv` y `send` iguales a los de hoy:

- **Descriptor de fichero** (Android): el que entrega `VpnService`. La conversión a un fichero Tokio es el único `unsafe` y vive en `crates/tunnel`.
- **Canales acotados** (iOS): la extensión empuja y recoge los paquetes de `packetFlow`. Los canales descartan paquetes cuando se llenan en vez de crecer sin límite. Disponible en todas las plataformas, así se prueba en Linux.

Cómo leer y escribir paquetes en iOS (callbacks de `packetFlow` o el descriptor interno del socket) está **pendiente del spike**.

### 4. Backend de red móvil que no ejecuta órdenes

`platform/mobile.rs` implementa `HostNetwork` acumulando direcciones, rutas, DNS y MTU. La capa nativa lee esa instantánea y la declara al sistema. `supports_subnet_routing()` es `false` y `set_snat` devuelve un error.

### 5. Custodia de claves

Las claves privadas del dispositivo viven en el **Keychain** de iOS y en el **Android Keystore**, con el fichero de estado cifrado, y no entran en copias de seguridad del sistema. En iOS la **extensión** es dueña de las claves y de la firma, porque es la que corre el motor. La app pide el alta y el estado a través de un App Group y no maneja la clave privada. El núcleo recibe un almacén de secretos por interfaz, igual que `PrivateFiles` en el escritorio.

### 6. El usuario activa el túnel

En esta entrega el usuario enciende y apaga el túnel con un interruptor en la app. La conexión automática por aprobación de ADR-031 decide qué dispositivos se ven entre sí, no cuándo está encendido el túnel. «Conectar bajo demanda» o siempre activo queda fuera.

### 7. Sockets del propio motor

El motor crea sockets UDP y TCP por sí mismo (relay, vigilancia de red, cliente HTTPS del coordinador). En Android hay dos caminos, **a decidir en el spike**: `VpnService.protect()` por socket, con un punto de enganche en el núcleo, o excluir la propia app del túnel con `addDisallowedApplication`. En iOS hay que comprobar si los sockets de la extensión ya salen fuera del túnel.

### 8. Lints: excepción de `crates/mobile`

UniFFI genera código `unsafe`. `crates/mobile` no hereda `[workspace.lints]`, como hace hoy `crates/tunnel`, con un comentario que enlaza este ADR. El resto del workspace sigue con `unsafe_code = "forbid"`.

### 9. Compilación y distribución

- Android se compila en local con el SDK y el NDK. iOS se compila en el Mac por SSH: el árbol limpio se copia a una carpeta temporal y se ejecuta `xcodebuild` allí. El alias del Mac va en una variable de entorno, nunca en el repositorio.
- La firma usa la cuenta ya iniciada en Xcode. Si `codesign` por SSH no funciona sin interfaz gráfica, se firma con una clave de API de App Store Connect; si tampoco, el puente deja de ser automático y se avisa antes de seguir.
- Solo compilaciones de desarrollo. **Subir a TestFlight y a Play son entregas separadas** que piden autorización expresa.
- Los testers de iOS entran como miembros del equipo de App Store Connect (interno) o como testers externos (la primera build pasa Beta App Review). Se decide en la fase 6.

## Pendiente del spike (fase 2)

Se rellena con mediciones reales, con fecha, dispositivo y versión del sistema. No se aceptan valores antes de medirlos.

| Cuestión | Resultado |
|---|---|
| Memoria de la extensión de iOS con el motor completo: pico en arranque, con tráfico y tras una hora | pendiente |
| Lectura de paquetes en iOS y si es aceptable para TestFlight | pendiente |
| `protect()` o `addDisallowedApplication` en Android | pendiente |
| Vida del túnel con pantalla bloqueada y ahorro de batería (Android, iOS) | pendiente |
| Reconexión al pasar de Wi-Fi a datos (Android, iOS) | pendiente |
| Versiones mínimas de iOS y Android | pendiente |

**Puerta de decisión.** Si el motor completo no cabe en la extensión de iOS, el orden de salidas es: (1) recortar o reestructurar el motor; (2) un modo reducido en iOS acordado con el responsable, por ejemplo sin el relay TCP; (3) sacar iOS de la beta y seguir con Android. Como todos los testers tienen iPhone, la salida 3 vacía casi toda la beta y se decide con el responsable, no por defecto.

## Consecuencias

- Una plataforma nueva sigue siendo un backend de las fronteras de ADR-008, no una bifurcación del agente.
- Extraer `atenea-core` toca el agente de escritorio. El criterio de salida es que sus tests pasen sin cambiar ninguna aserción, en Linux, macOS y Windows.
- Habrá dos bases de código de interfaz, en Swift y en Kotlin, de unas cinco pantallas cada una.
- Sin cambios de protocolo, de formato firmado ni de servidor. Los pares 0.1.43 y los clientes móviles hablan igual.
- El alta con el código de unión vive hoy en `apps/cli` y habrá que llevarla a una librería compartida. Es trabajo de la fase 4.
- Hasta que el spike mida, no se promete que iOS funcione: la beta depende de esa medición.
