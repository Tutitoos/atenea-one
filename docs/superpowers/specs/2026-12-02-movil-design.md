# Cliente móvil de Atenea One (Android e iPhone)

- **Fecha:** 2026-12-02. **Estado:** borrador para aprobación del responsable. Nada de esto está implementado.
- **Decidido por el responsable (en la conversación del 2026-12-02):** uso interno y de usuarios cercanos, distribuido solo por TestFlight y Play interno, sin publicar en las tiendas; apps **nativas** (Swift en iOS, Kotlin en Android) sobre un núcleo Rust compartido; solo cliente; compilación de iOS desde este PC por un **puente SSH** al Mac. Las cuentas de Apple Developer y Google Play Console **ya existen** (las usa Taxiprime).
- **Las decisiones marcadas «[mía]»** son del redactor y el responsable puede cambiarlas.
- **Pendiente de confirmar por el responsable:** Team ID de Apple, nombre de editor que verán los testers, prefijo de identificadores (§9).

## Intención

Que el responsable y un grupo reducido de usuarios cercanos puedan unir un iPhone o un Android a una red de Atenea One (el piloto), con el mismo modelo que Windows y macOS: instalar, pegar el código de unión, esperar la aprobación y que funcione. Hoy el sitio dice que Atenea One no tiene clientes móviles; esa es la brecha.

## Objetivos

1. Una app por plataforma que se une con el código de unión (ADR-018), recibe la configuración firmada, abre el túnel y llega a los dispositivos permitidos por política, incluidos DNS dividido y rutas aprobadas.
2. Una única implementación del motor (cifrado, caminos, relays, verificación de configuración) compartida con el escritorio, no una reescritura.
3. Reconexión fiable al cambiar de red, suspender o volver de segundo plano (ADR-030 es el punto de partida).
4. Compilar, firmar e instalar en dispositivo desde este PC, con el Mac como único paso de iOS.
5. Evidencia por fases: cada una termina con algo que se ejecuta y se observa, no con «compila».
6. **Paridad con la app de escritorio (añadido por el responsable el 2026-12-03):** la app móvil tiene todo lo que tiene la de escritorio. El inventario exacto se saca del código de `apps/desktop` al empezar la fase 4b, no de memoria. Lo visible hoy: estado de conexión y lease; Resumen; Dispositivos (lista con búsqueda por nombre, IP o clave, filtros Todos, Conectados, Por relay y Sin conexión, velocidad y número de pares, dispositivo local aparte, y detalle con pestañas General, Servicios, Tráfico y Permisos, «Probar conexión», «Abrir en el panel», direcciones del túnel IPv4 e IPv6 con copiar y los atajos ssh y ping, versiones, camino en uso, estado de los caminos directo y por relay UDP y TLS, y latencia); Servidores; Redes; Diagnóstico. Lo que no tenga sentido en móvil (por ejemplo, los atajos que copian un comando de terminal) se adapta y se anota, no se omite sin más.

## No objetivos

- Publicar en App Store o Google Play. Solo TestFlight y Play interno.
- Servir subredes desde el móvil (`advertise_routes`): como macOS y Windows (ADR-008 §2), el móvil solo consume.
- Administrar la red desde la app más allá de lo que ya hace la app de escritorio (aprobar dispositivos, políticas y DNS siguen en el panel; el escritorio solo enlaza con «Abrir en el panel»).
- Cambiar el protocolo, el formato de la configuración firmada o el servidor.
- L2 (ADR-010), salida a Internet por el túnel y apps para tabletas o relojes.
- Notificaciones push, widgets o accesos directos. No se descartan para más tarde, pero no son de esta entrega.

## Antiobjetivos (fracaso aunque compile)

- Un túnel que se cae en segundo plano o al cambiar de Wi-Fi a datos y no se recupera solo.
- Una extensión de iOS que el sistema mata por memoria.
- Claves del dispositivo fuera del Keychain o del Keystore, o en copias de seguridad.
- Cambiar el comportamiento del agente de escritorio al extraer el motor.
- Secretos, alias de servidores o IPs reales en el repo público.

## Restricciones

- Repo público (AGENTS.md): sin secretos, inventarios, IPs ni alias reales. Todo lo del Mac y de las tiendas va por variables de entorno o el llavero del Mac.
- Decisiones de protocolo o seguridad: ADR antes del código. Publicar código, publicar artefactos, desplegar e instalar son entregas separadas, con autorización explícita.
- Sin WireGuard como protocolo ni coordinación externa.
- La extensión de túnel de iOS no corre en el simulador: hace falta iPhone real, Developer Program y perfil con *Network Extension*. [Esto es lo conocido; se confirma en el spike.]
- El acceso al Mac para iOS pasa por el alias SSH `mac` y la sesión gráfica abierta del usuario; Xcode 27.2 está instalado y falta Rust.

## Lo que hay hoy (leído en el repo)

- `atenea-agent` es un crate **solo binario** (`src/main.rs`, sin `lib.rs`). El motor (`engine.rs`, unas 5.000 líneas), `run.rs`, `coord.rs`, `sync.rs`, `state.rs`, `netwatch.rs`, `packet.rs`, `relay.rs` viven dentro de ese binario.
- Ya son crates reutilizables: `crypto` (Noise IK), `identity` (configuración firmada), `nat-traversal`, `policies`, `protocol`, `relay-core`. `tunnel` es el TUN de Linux, macOS y Windows.
- ADR-008 definió **cinco interfaces de plataforma** en `apps/agent/src/platform`: túnel L3 (`TunDevice`), red del host (`HostNetwork`: rutas, DNS, SNAT, forwarding, direcciones locales), IPC local, ficheros privados y ciclo de vida. Una plataforma nueva es un backend de esas interfaces.
- `HostNetwork` ejecuta órdenes del sistema. En móvil no existe `ip route` ni root: las rutas y el DNS se declaran al sistema al crear el túnel.
- El agente de escritorio se controla por IPC local con identidad del par. En móvil el motor corre en el mismo proceso que la app (Android) o en la extensión (iOS).
- ADR-030 ya añade detección de cambio de red y despertar al agente.

## Enfoques considerados

**Cómo se construye la app**

| | Enfoque | Trade-offs |
|---|---|---|
| **A (elegido)** | Núcleo Rust compartido, app nativa Swift (SwiftUI + extensión de túnel) y Kotlin (Compose + `VpnService`) | Encaje directo con las APIs de túnel, menos piezas móviles, bindings generados. Dos UIs; con la paridad del objetivo 6 ya no son «unas cinco pantallas», sino las del escritorio, duplicadas. |
| B | Núcleo Rust y una UI multiplataforma (Flutter, React Native, Tauri) con módulos nativos | El túnel sigue siendo nativo dos veces; se suma un runtime y canales app↔extensión. Solo ahorra la parte fácil. |
| C | Reutilizar el agente como proceso aparte | No existe en iOS; en Android sin root no se puede. Descartado. |

El responsable eligió A frente a Flutter. Si en el futuro la UI crece mucho (muchas pantallas de administración), se reabre B. **El objetivo 6 (paridad con el escritorio) cumple esa condición en parte y reabre la pregunta:** hay que decidirla con el responsable antes de empezar la fase 4b, porque duplicar en Swift y Kotlin toda la UI del escritorio cuesta el doble que una sola UI multiplataforma. No se decide aquí. Taxiprime usa Flutter y su flujo no se reutiliza: su compilación es local en el Mac con `scripts/build-app.sh` y la consola DevTools, no desde otra máquina.

**Cómo se llama al núcleo desde Swift y Kotlin:** UniFFI genera los bindings de los dos lenguajes a partir de una única definición. [Mía: la alternativa, escribir `extern "C"` y puentes a mano en dos lenguajes, duplica el trabajo y los errores de memoria.]

**Cómo se compila iOS desde este PC**

| | Enfoque | Trade-offs |
|---|---|---|
| **A (elegido)** | Puente SSH: copiar el árbol a una carpeta temporal del Mac y ejecutar `xcodebuild` allí | Todo se lanza desde aquí; firma y claves se quedan en el Mac. Depende de que el Mac esté encendido y con sesión gráfica. |
| B | Trabajar siempre en el Mac, como Taxiprime | Más simple, pero obliga a ir al Mac para iOS. |
| C | Mac en CI | Coste y gestión de runners y firma que no justifica una beta interna. |

## Arquitectura

```
┌─────────────── Android ─────────────────┐   ┌──────────────── iOS ─────────────────┐
│ App Kotlin (Compose)                    │   │ App Swift (SwiftUI)                  │
│   · alta con código, estado, pares      │   │   · alta con código, estado, pares   │
│ AteneaVpnService (extiende VpnService)  │   │ PacketTunnelProvider (extensión)     │
│   · fd del TUN → núcleo                 │   │   · packetFlow ↔ núcleo              │
│   · protect() de sockets UDP/TCP        │   │   · ajustes de red del túnel         │
└──────────────┬──────────────────────────┘   └───────────────┬──────────────────────┘
               │ bindings UniFFI (Kotlin)                     │ bindings UniFFI (Swift)
               └───────────────────┬─────────────────────────┘
                         atenea-core  (crate de librería, nuevo)
        motor · caminos · relays · verificación · coordinación · estado
        usa: crypto, identity, nat-traversal, policies, protocol, relay-core
```

### Extracción del núcleo (`atenea-core`)

- Un crate de librería nuevo contiene lo que hoy está en el binario del agente y no depende del sistema operativo: motor, coordinación, sincronización, estado, vigilancia de cambios de red y paquetes. `atenea-agent` pasa a ser un binario fino que lo usa.
- **Criterio de salida de la extracción:** el agente de escritorio se comporta igual. Los tests existentes del agente (Linux, macOS y Windows en CI) pasan sin cambios de aserciones.
- [Mía] Se extrae con el menor movimiento de código posible: mover ficheros y ajustar visibilidad, no refactorizar el motor.
- **Quién custodia las claves en iOS.** [Mía] La extensión es dueña de las claves y de la firma, porque es la que corre el motor; la app pide el alta y el estado a través del App Group y no maneja la clave privada. Si el responsable no está de acuerdo, se cambia en el ADR antes de escribir código.
- `HostNetwork` y `TunDevice` se mantienen como interfaces del núcleo. Para móvil se añade un backend que **no ejecuta órdenes**: acumula direcciones, rutas aprobadas y DNS dividido y los entrega a la capa nativa para que los declare al crear o actualizar el túnel.
- **Punto abierto técnico (spike):** cómo leer y escribir paquetes en iOS. `NEPacketTunnelFlow` ofrece lectura y escritura por callbacks; algunos proyectos obtienen un descriptor de fichero del socket interno. Cuál se usa, y si el segundo es aceptable para una app en TestFlight, se decide con el spike y queda en el ADR.

### Identidad y almacenamiento

- [Mía] Las claves privadas del dispositivo se guardan en el **Keychain** de iOS y en el **Android Keystore** (con cifrado del fichero de estado) y no entran en copias de seguridad del sistema. El núcleo recibe un almacén de secretos por interfaz, igual que `PrivateFiles` en el escritorio.
- **Compartir entre app y extensión en iOS:** App Group y grupo de acceso del Keychain compartido. Qué proceso es dueño de las claves (la extensión, que es la que firma) se fija en el ADR.

### Alta del dispositivo

- La app acepta el código de unión (ADR-018) pegado o por QR. [Mía] El QR se resuelve en un campo de texto con el mismo código; no hay formato nuevo de código.
- El resto del flujo es el del escritorio: solicitud, aprobación en el panel, recepción de la configuración firmada.
- La app muestra el estado (pendiente, conectado, caminos directo o relay) y la lista de pares. No administra la red.

### Segundo plano y cambio de red

- **Android:** servicio en primer plano con notificación persistente, `ConnectivityManager` para cambios de red, y `VpnService.protect()` en los sockets del propio túnel. Restricciones de ahorro de batería, a medir en el spike.
- **iOS:** la extensión lleva el ciclo de vida del túnel; `NWPathMonitor` para cambios de ruta. Tiene un límite de memoria estricto que el spike debe medir con el motor real, con tokio y rustls.
- El comportamiento de ADR-030 (reinicio de caminos y esperas al detectar un cambio) se reutiliza tal cual desde el núcleo.
- **Cuándo está activo el túnel.** [Mía] En esta entrega el usuario lo activa y lo desactiva con un interruptor en la app, y la app refleja el estado. La conexión automática por aprobación de ADR-031 se refiere a qué dispositivos se ven entre sí, no a cuándo está encendido el túnel. «Conectar bajo demanda» o siempre activo queda para después.
- **Sockets del propio motor.** El motor crea sockets UDP y TCP por su cuenta (relay en `relay.rs`, vigilancia de red en `netwatch.rs` y el cliente HTTPS del coordinador), y las cinco interfaces de ADR-008 no incluyen su creación. [Mía] La fase 1 añade al núcleo un punto para que la capa nativa proteja o excluya esos sockets. En Android hay dos caminos, a decidir en el spike: `VpnService.protect()` por socket, o excluir la propia app del túnel con `addDisallowedApplication`, que evita tocar cada socket. En iOS hay que comprobar si los sockets de la extensión ya salen fuera del túnel.

### Puente de compilación iOS

- Un script (`scripts/mobile/ios-build.sh`) que: comprueba que el Mac responde y que `xcodebuild` y las firmas están disponibles; adquiere un bloqueo para no lanzar dos builds a la vez; copia el árbol limpio con `rsync` a una carpeta temporal del Mac; compila el núcleo para los targets de iOS y ejecuta `xcodebuild` con la firma automática de la cuenta ya iniciada en Xcode; deja el artefacto en el Mac y devuelve la ruta y el hash.
- El alias y la dirección del Mac se leen de variables de entorno. Nada de eso va en el repo.
- El script solo hace **compilaciones de desarrollo**. La subida a TestFlight es un paso aparte, con autorización expresa, que usa una clave de API de App Store Connect guardada en el llavero del Mac.
- Android se compila en local con el SDK y el NDK de este PC.
- **Firma por SSH, sin interfaz gráfica.** `codesign` por SSH suele necesitar el llavero de inicio de sesión desbloqueado. El Mac tiene al usuario con la sesión abierta, pero eso se comprueba en la fase 3, no se supone. Si no funciona, el camino previsto es firmar con una clave de API de App Store Connect (`xcodebuild -allowProvisioningUpdates` con clave de autenticación) en lugar de la cuenta de Xcode; si tampoco, el puente deja de ser automático y se le dice al responsable antes de seguir.

## Roadmap por fases

| Fase | Entrega | Criterio de salida (observable) |
|---|---|---|
| **0. Diseño y ADR** | Este documento aprobado; ADR-035 (móvil: plataforma, extensión de túnel, custodia de claves y almacén de secretos) | ADR aceptado por el responsable |
| **1. Núcleo como librería** | `atenea-core`; el agente de escritorio lo usa; el crate compila para los targets de Android y de iOS | CI del escritorio en verde sin cambiar aserciones; `cargo check` de los cuatro targets móviles |
| **2. Spikes de túnel** | Android: `VpnService` + núcleo, con un par de prueba. iOS: extensión + núcleo en iPhone real | Un ping dentro del túnel contra `atenea-testpeer` en cada plataforma. Mediciones registradas: memoria de la extensión, vida en segundo plano, cambio de Wi-Fi a datos, `protect()` |
| **3. Puente y firma** | Puente SSH de iOS; build de Android en local; instalación en dispositivo real | Un iPhone y un Android con la app de prueba instalada desde aquí |
| **4. Alta y estado** | Código de unión, solicitud, aprobación, estado y lista de pares en ambas apps | Un móvil entra en una red del piloto y aparece en el panel |
| **4b. Paridad con el escritorio** | Todas las pantallas y acciones de la app de escritorio en ambas apps (inventario sacado del código de `apps/desktop`); decisión previa sobre dos UIs nativas o una multiplataforma | Lista de paridad pantalla por pantalla, cada fila comprobada en un dispositivo real o marcada como no aplicable con motivo |
| **5. DNS, rutas y reconexión** | DNS dividido, rutas aprobadas, reconexión al cambiar de red y al despertar | Matriz de pruebas en dispositivos reales con resultados anotados |
| **6. Beta cerrada** | Build firmada en TestFlight y Play interno, notas de operación y de soporte, y la parte móvil de `docs/operations` | Al menos dos usuarios ajenos al desarrollo la instalan y entran en la red |

- La fase 2 es la que puede romper el plan y va antes de invertir en pantallas. **Es una puerta de decisión real**, no solo una medición. Si el motor completo no cabe en la extensión de iOS, el orden de salidas es: (1) recortar o reestructurar el motor para consumir menos; (2) un modo reducido en iOS acordado con el responsable (por ejemplo sin el relay TCP); (3) sacar iOS de la beta y seguir con Android. El umbral de memoria para dar el visto bueno se fija con la medición real y se anota en el ADR; no se inventa antes.
- **Publicar, subir a TestFlight y Play y desplegar** son entregas aparte y piden autorización expresa en cada caso.

## Riesgos

| Riesgo | Efecto | Mitigación |
|---|---|---|
| Memoria de la extensión de iOS con el motor completo | El sistema mata el túnel | Medir en la fase 2 con el motor real; recortar dependencias o estructurar el motor para consumir menos |
| Vida del túnel en segundo plano | Se cae al bloquear el teléfono o con ahorro de batería | Servicio en primer plano en Android; en iOS, pruebas largas con pantalla bloqueada |
| Leer paquetes en iOS sin el descriptor interno | Rendimiento o mantenimiento peores | Decidir en el spike; ADR |
| Mac apagado, sin sesión gráfica o sin firma | El puente falla | Preflight con mensajes claros; el build no se intenta si falla |
| Testers sin cuenta de Apple o de Google | TestFlight interno exige que sean miembros del equipo; el externo pasa Beta App Review. Play interno pide la cuenta de Google de cada tester | Decidir quién entra y por qué canal en la fase 6, antes de pedir nada a los usuarios (ver «Pendiente del responsable») |
| Extraer el motor rompe el agente de escritorio | Regresión en producción | Criterio de salida de la fase 1: tests sin cambios |
| Tamaño y arranque del núcleo en móvil | Consumo de batería y de datos | Medir en la fase 5 |
| Requisitos de las tiendas para TestFlight y Play interno | Retrasos de revisión | Confirmar en la fase 6 qué exige cada canal para testers externos |

## Verificación y evidencia

- Cada fase anota qué se ejecutó y qué no, separando «compila», «se instala» y «funciona en un dispositivo real». Nada de esto se da por verificado sin ejecutar.
- Las mediciones del spike (memoria, batería, tiempos de reconexión) se guardan en `docs/operations`.
- Los tests del núcleo son los del escritorio. Las apps tienen pruebas de interfaz y de la capa que envuelve el núcleo, pero la prueba que decide es el ping dentro del túnel en dispositivo real.

## Lo que queda al implementador

- Estructura exacta de módulos del crate `atenea-core` y la forma de los bindings.
- Diseño visual de las pantallas, dentro de las que se listan.
- Versiones mínimas de iOS y Android: se proponen en el ADR según lo que exija el túnel.
- Nombres de targets, esquemas de Xcode y módulos de Gradle.

## Pendiente del responsable

- Team ID de Apple, nombre de editor y prefijo de identificadores (por ejemplo `…atenea` y `…atenea.tunnel`, más un App Group).
- Un iPhone real con modo desarrollador y un Android real.
- Iniciar sesión en Xcode del Mac con la cuenta de desarrollador.
- Crear los App IDs con *Network Extension* y *App Groups*, y las fichas de la app en App Store Connect y Play Console, cuando lleguemos a las fases 3 y 6.
- **Testers (respondido por el responsable el 2026-12-02):** unos 5, todos con iPhone y algunos también con Android. Falta decidir en la fase 6 si entran en TestFlight como miembros del equipo de App Store Connect (interno, sin revisión) o como testers externos (la primera build pasa Beta App Review de Apple). En Play interno cada tester necesita su cuenta de Google añadida por correo. Como todos tienen iPhone, **iOS es la plataforma crítica** de la beta y por eso la puerta de la fase 2 pesa tanto.
