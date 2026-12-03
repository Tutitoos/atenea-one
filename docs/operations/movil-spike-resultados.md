<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Cliente móvil: resultados de los spikes y línea base

Registro de lo medido para [ADR-035](../architecture/ADR-035-cliente-movil.md). Cada dato lleva fecha, máquina y versión. Lo que no se probó está en su propia sección y no se da por hecho.

> **Nota (fase 4):** `scripts/mobile/android-lab.sh`, `lab-lib.sh` e `ios-lab.sh`, citados en las mediciones de abajo, se retiraron cuando el alta pasó a la SPA; siguen en el historial de Git. Su papel de laboratorio lo cubre [`e2e-movil.md`](e2e-movil.md).

## 1. Línea base de compilación (2026-12-02, commit de `main` `d43c59b`)

`cargo check -p atenea-agent` para los targets móviles, sin cambios en el código.

| Target | Dónde | Resultado |
|---|---|---|
| `aarch64-linux-android` (`cargo ndk -t arm64-v8a`) | Linux x86_64, Rust 1.99.1, NDK 28.2.13676358, cargo-ndk 4.1.2 | `Finished`, sin errores |
| `x86_64-linux-android` (`cargo ndk -t x86_64`) | idem | `Finished`, sin errores |
| `aarch64-apple-ios` | Mac con macOS 27.2 y Xcode 27.2, Rust 1.99.1 | `Finished`, sin errores |

Qué significa y qué no:

- **El agente ya compila para móvil** porque `platform/mod.rs` cae en el backend `unsupported` para cualquier sistema que no sea Linux, macOS o Windows, y `TunDevice` es en esos sistemas un `enum` sin variantes.
- **No es una prueba de que funcione.** Con ese backend, `TunDevice::open` devuelve `Unsupported` y el agente no puede abrir un túnel. Falta la entrada del TUN (tareas 4 y 6 del plan).
- `cargo check` no enlaza. No se ha construido ninguna librería ni binario para móvil, ni se ha ejecutado nada en un dispositivo.
- Sigue siendo un binario: `atenea-agent` no tiene `lib.rs`, así que ninguna app móvil puede llamarlo todavía (tarea 3).

## 2. Hallazgos de entorno

- El repositorio fija el compilador en `rust-toolchain.toml` (`channel = "1.99.1"`, con `rustfmt` y `clippy`). En el Mac, `rustup` descarga esa versión al primer uso dentro del repositorio, y **los targets hay que instalarlos para ella**: `rustup target add aarch64-apple-ios --toolchain 1.99.1`. Instalarlos solo en `stable` no sirve y da `can't find crate for core`. El puente de iOS (tarea 8) debe comprobarlo en el preflight.
- El Mac tiene además un `stable` 1.100.1 que el repositorio no usa.
- Este PC ya tenía el SDK de Android y el NDK 28.2; faltaban los targets de Rust (`aarch64-linux-android`, `x86_64-linux-android`) y `cargo-ndk`, instalados el 2026-12-02.

## 2b. Puente SSH para compilar iOS (2026-12-02)

`scripts/mobile/ios-build.sh` (variable `ATENEA_MAC_SSH`, sin valor por defecto) copia el árbol versionado al Mac, compila `atenea-mobile` para `aarch64-apple-ios`, genera los enlaces de Swift y empaqueta un XCFramework. Su lógica está probada sin Mac con `tests/mobile/ios-build-check.sh` (ssh y rsync de mentira): falta de variable, Mac caído, sin Xcode, sin Rust, poco disco, `--check` sin efectos y dos compilaciones a la vez.

Medido en el Mac real (macOS 27.2, Xcode 27.2, Rust 1.99.1 fijado por el repositorio), con el árbol de `feat/mobile-crate`:

| Comprobación | Resultado |
|---|---|
| `ios-build.sh --check` | sale con 0 |
| Compilación completa | sale con 0 en unos 70 s, incluida la descarga de dependencias; produce `AteneaMobile.xcframework` (`ios-arm64`, cabeceras y `module.modulemap`) y un zip de 18,9 MB |
| `uniffi-bindgen --library` sobre la librería estática | funciona |
| Bloqueo | se libera al terminar |

Hallazgos:

- El `.bashrc` del Mac escribe `brew: command not found` por stderr en cada sesión SSH. Es ruido: no afecta al resultado.
- El script compila el núcleo y, con `--scheme`, el proyecto de `apps/ios` (sección 4: `BUILD SUCCEEDED` sin firmar y con `-allowProvisioningUpdates`). La firma por SSH falla (`codesign`, ver «Entorno de la prueba» en la sección 4); la compilación firmada se lanzó en la sesión gráfica del Mac.
- No hay evidencia de que el XCFramework funcione en un iPhone: solo se comprobó que se genera.

## 3. Resultados del spike de Android

Medido el 2026-12-02 en el emulador `atenea34` (Android 14, API 34, `google_apis` x86_64, con KVM), build de depuración del spike (`targetSdk` 34, actividad propia sin WebView; hoy la app es Capacitor con `targetSdk` 37 y estas cifras **no** se han repetido con ella) con `atenea-mobile` (`scripts/mobile/android-build.sh`) y laboratorio de `scripts/mobile/android-lab.sh` (raíz, emisor, teléfono y `atenea-testpeer` locales; el emulador llega al par por `10.0.2.2`).

| Prueba | Resultado |
|---|---|
| El motor arranca y `VpnService` establece el TUN (`10.77.0.2/24`, MTU 1280) | Sí; estado `Running` en unos 0,1 s desde `start()` |
| `ping` dentro del túnel a `10.77.0.1` (par de prueba) | 5/5 y 20/20 con paquetes de 1200 bytes, 0 % de pérdida, RTT medio 1,6–2,2 ms |
| Control negativo: tras `force-stop` de la app | `ping` 2/2 perdidos, es decir, el tráfico pasaba de verdad por la app |
| Memoria con el túnel activo (`dumpsys meminfo`) | PSS 39 MB, RSS 123 MB (Native Heap 13,5 MB, Java Heap 8 MB) |
| `libatenea_mobile.so` arm64 release | 7,9 MB |

**Decisión de `protect()`:** opción A, `addDisallowedApplication(packageName)`. Los sockets UDP del motor no entran en su propio túnel y el coordinador y el par respondieron, así que no hace falta `SocketHook` ni `protect()` por socket. Coste: la app no puede usar su propio túnel (aceptable: el túnel no lleva tráfico de la app). En la prueba el túnel tiene `routes=[]`, así que solo se mide el tráfico a `10.77.0.0/24`, no el desvío de todo el tráfico.

**Fallos hallados y corregidos:**

1. `start()` fallaba con «directorio con propietario o permisos inseguros»: el directorio de datos de Android no es `0700`. `start()` ahora fija `0o700` tras crearlo.
2. El estado pasaba a `Failed(lectura TUN: broken pipe)` un segundo después de `Running`. Causa: el descriptor del `VpnService` es no bloqueante y `FileInputStream.read` devolvió `0` al instante, que el puente tomó por fin de fichero. Se sustituye por `Os.read`/`Os.write` con `poll` ante `EAGAIN`.
3. El laboratorio no podía usar el puerto 51821 si había agentes reales en el equipo: ahora usa 51931 (`ATENEA_LAB_PORT`) y borra el estado anterior de la app, porque las claves cambian en cada ejecución.

### Más pruebas en el emulador (2026-12-02)

Mismo emulador (Android 14, API 34, `userdebug`, x86_64), con `main` a `d4d5a5a`. Es un emulador: la red de «datos móviles» la emula él y no dice nada del comportamiento de un operador real, de la batería ni de un limitador de procesos de fabricante.

| Prueba | Resultado |
|---|---|
| Ping 20 × 56 B y 20 × 1200 B | 20/20 y 20/20; rtt medio 1,6 ms y 2,9 ms (máximo 13,8 ms) |
| Ráfaga de 2000 × 1200 B con `ping -i 0.002` | 2000/2000, 4,0 s (≈ 9,6 Mbit/s contando petición y respuesta, limitado por el ritmo de envío, no por el túnel); rtt medio 1,3 ms |
| Doze profundo forzado (`deviceidle force-idle`) con la pantalla apagada, 3 tandas de 5 pings en 60 s | 15/15; el túnel pasa tráfico. No es un Doze real de horas con ventanas de mantenimiento |
| 20 minutos con un ping cada 2 s | 600/600, 0 % de pérdida, rtt medio 1,8 ms, mismo proceso, `PSS` estable en 41 MB (40,5 MB al inicio, 41,0 MB desde el minuto 3 hasta el final) |
| **Wi-Fi apagado 12 s y 40 s**, quedando solo «datos móviles» (primera medición, par de prueba antiguo) | Cortes de 16 s y 43 s: 64 de 160 y 172 de 240 pings perdidos, hasta reencender el Wi-Fi. **Resultado inválido**: lo causaba el par de prueba, ver abajo |
| **Wi-Fi apagado 30 s**, quedando solo «datos móviles» (par corregido), 160 pings cada 0,25 s | 154/160: 6 perdidos, rachas de 3 (≈ 0,75 s) en cada cambio de red; el túnel sigue por la red de datos sin intervención |

**Corrección del hallazgo anterior.** El corte largo no era del motor ni de Android: el par de prueba (`atenea-testpeer`) descartaba todo datagrama que no viniera de la dirección fijada en el primer handshake, incluido un handshake nuevo desde otra dirección. Al cambiar de red el emulador sale con otra dirección y puerto de origen, así que el par ignoraba al teléfono hasta que volvía la red original. El motor del teléfono sí detectaba el cambio (con un registro de depuración temporal, ya retirado: `cambio de red o despertar … event=Network` en cada transición, ADR-030) y renegociaba. Se corrigió el par: un handshake nuevo y autenticado puede mover el endpoint y los datos de otra dirección se siguen descartando (test `fresh_authenticated_init_moves_the_endpoint_but_a_stranger_does_not`). No hace falta `ConnectivityManager.NetworkCallback` para esto. Sigue siendo un emulador con una red de datos emulada.

**Sin medir** (necesita un Android real): cambio de Wi-Fi a datos con un operador real (NAT de operador, CGNAT, IPv6), ahorro de batería, consumo de datos y de batería, el limitador de procesos de cada fabricante, una prueba de varias horas, y el desvío de todo el tráfico con `routes` y DNS.

## 4. Resultados del spike de iOS

Estado a 2026-12-02: **el túnel funciona en un iPhone real**, con las mediciones y las salvedades de abajo. El simulador no sirve (ver más abajo).

Hecho y verificado en el Mac (Xcode 27.2, SDK de iOS 27.2, mínimo 17.0):

- `apps/ios` (`project.yml` de XcodeGen 2.49.0, fijado por hash en el puente): una app SwiftUI con un interruptor y la extensión `PacketTunnelProvider`, que crea `TunChannels`, llama a `start`, aplica `networkState()` con `setTunnelNetworkSettings`, empuja los paquetes de `packetFlow.readPackets` con `pushPacket` y escribe los de `nextOutbound`. La extensión anota cada 10 s su memoria (Step 3 del plan). La app acepta `--connect` y `--ping IP` para encender el túnel y medirlo sin tocar la pantalla.
- `ATENEA_MAC_SSH=… scripts/mobile/ios-build.sh --scheme AteneaSpike` genera el proyecto, compila app y extensión y enlaza `libatenea_mobile.a`: **sin firmar** si no hay `ATENEA_TEAM_ID`, y con `-allowProvisioningUpdates` si lo hay (probado: Xcode creó los identificadores y los perfiles, pero la firma por SSH falló, ver «Entorno de la prueba»). `BUILD SUCCEEDED` en ambos casos.
- La extensión enlaza con `-lresolv`; no hizo falta nada más del sistema.

**El simulador no sirve para este spike (probado el 2026-12-02, simulador iPhone 17, iOS 27.0, build firmada ad hoc, arm64).** La app arrancó con la configuración del laboratorio dentro, pero `NETunnelProviderManager.saveToPreferences` falló con `NEVPNErrorDomain Code=5 "IPC failed"` (`Failed to send a 6 message to nehelper: Connection invalid`): el simulador no tiene el servicio de Network Extension, así que la extensión no arranca allí. Además, sin verificarlo, el simulador comparte la memoria del Mac y no impondría el límite de las extensiones de iOS, que es el dato que decide el spike. La opción `--simulator` del puente se descartó por inútil. Hace falta un iPhone real.

### Medido en un iPhone real (2026-12-02)

iPhone 15 Pro Max (`iPhone16,2`), iOS 27.2.1, por Wi-Fi; build de depuración firmada con un equipo de desarrollador individual de pago; el par de prueba (`atenea-testpeer`) corría en un PC de la misma red.

| Prueba | Resultado |
|---|---|
| La extensión arranca, el motor llega a `Running` y el túnel pasa a conectado | Sí, en menos de un segundo desde que la app pide arrancarlo |
| `ping` dentro del túnel, 20 paquetes de 56 bytes (3 ejecuciones) | 20/20 cada vez; rtt medio 4,9–6,0 ms, máximo 22,1 ms |
| `ping` dentro del túnel, 20 paquetes de 1200 bytes (3 ejecuciones) | 20/20 cada vez; rtt medio 5,8–7,5 ms, máximo 26,7 ms |
| Ráfaga de 2000 paquetes de 1200 bytes sin pausas, uno tras otro | 2000/2000, 9,1 s, rtt medio 4,5 ms, máximo 12,0 ms; 4,24 Mbit/s contando petición y respuesta. Es un ping de ida y vuelta (espera cada respuesta), así que mide latencia y **no** el rendimiento máximo |
| Memoria de la extensión antes de `start()` / con el motor en marcha y el túnel conectado, sin tráfico | huella 2,6 MB / 3,2 MB |
| Memoria tras la ráfaga | huella 6,2 MB (disponibles 45,0 MB) |
| Memoria entre la primera y la última muestra, unos 28,5 min (160 muestras `Running`, menos de las ~171 esperables a 10 s: los huecos no se explicaron; la extensión seguía viva al final) | huella 6,6 MB; entre la ráfaga (6,2 MB) y el final creció unos 0,4 MB (cifras redondeadas) con solo tráfico de mantenimiento |
| Límite de memoria de la extensión | huella + `os_proc_available_memory()` suma unos 50 MiB constantes en todas las muestras: es el límite de esta extensión en este dispositivo |

El máximo observado (6,6 MB) es el 13 % del límite. La huella subió de 3,2 a 6,2 MB con la ráfaga y después creció unos 0,4 MB más en 25 minutos: con esta muestra no puedo decir si es una fuga lenta o ruido; hace falta una prueba más larga con tráfico variado. La medición es de una build de depuración de la app (el motor de Rust sí va en `release`).

Decisión de lectura de paquetes: se usan los callbacks de `packetFlow` (`readPackets`/`writePackets`). Funcionan y la memoria sobra; el descriptor interno del socket no es API pública, y no hay motivo medido para arriesgarlo. Queda abierto el rendimiento máximo.

Fallos hallados y corregidos al llevar el motor a iOS:

1. Los ficheros de configuración copiados desde el bundle de la app llegan con permisos 0644 y el motor exige 0600: la app los fija a 0600 tras copiarlos.
2. El socket local del motor no cabía en `sun_path` (103 bytes de ruta en iOS y macOS): el IPC lo crea en un directorio temporal bajo el de estado, y su nombre llevaba el PID y los nanosegundos. Ahora el nombre es corto (`.<nanos en hex>`) y `atenea-mobile` rechaza un directorio de estado de más de 91 bytes, con un test en el límite exacto. La ruta del App Group de iOS mide 83 bytes más el nombre `atenea`, así que cabe sin margen (90 de 91).
3. iOS no añade la ruta de la subred de la dirección del túnel (Android sí) y ningún paquete entraba al motor: la extensión añade esa ruta, más las que lleguen en `routes`.
4. Un primer arranque falló con `noAppGroup`; con el mismo código y entitlements dejó de ocurrir en las pruebas siguientes y no sé por qué falló. Los errores de la extensión llevan ahora su descripción, que antes no cruzaba el XPC.

Entorno de la prueba: `codesign` por SSH falla con `errSecInternalComponent` porque el llavero no se puede usar fuera de la sesión gráfica; la compilación firmada se lanzó en la sesión gráfica del Mac (`open -g -a Terminal`) y el resto, instalación con `devicectl` y lectura de métricas, fue por SSH. La app deja `metrics.log` (huella, memoria disponible y paquetes por 10 s) en `Library/Caches` del App Group, la única ruta que `devicectl` deja leer.

El par de prueba se detiene tras `--count` respuestas de eco: con 100 cortaba la ráfaga, y `lab-lib.sh` lo deja ahora en un valor alto.

**Pantalla bloqueada (2026-12-02, mismo iPhone):** se encendió el túnel, se bloqueó el teléfono a mano (en Wi-Fi) y la extensión siguió en `running`, con huella estable en 6,4 MB (45 MB disponibles), durante 15 min 50 s (21:24:50–21:40:41 UTC), hasta que un `devicectl process launch --terminate-existing` mío, hecho con el teléfono aún bloqueado, cortó el registro. El corte coincide con ese lanzamiento y se atribuye a él, no al bloqueo, pero no se comprobó por separado. Con el túnel inactivo (sin tráfico, solo keepalives) no se verificó que pasara tráfico durante el bloqueo; tras desbloquear y relanzar, el túnel conectó y una prueba de 2040 paquetes dio 2040 entrantes y 2039 salientes en los contadores. Sin medir: tráfico con la pantalla bloqueada, una hora, batería.

Después, la segunda extensión (arrancada a las 21:42:56 UTC) siguió en `running` hasta las 22:22:38 UTC: 39 min seguidos, sin tráfico propio, con la huella entre 6,1 y 6,6 MB. No se sabe cuánto tiempo estuvo el teléfono bloqueado en ese tramo, así que no sustituye a la prueba de una hora.

Falta, y necesita al responsable con el iPhone en la mano: el cambio de Wi-Fi a datos y la reconexión (el par del laboratorio está en la LAN y no es alcanzable por datos móviles, así que haría falta un par público), tráfico con la pantalla bloqueada, la prueba de una hora y el consumo de batería. La configuración del laboratorio se dejó en `apps/ios/SpikeConfig/` con `scripts/mobile/ios-lab.sh` (`noise.key`, `identity.key`, `config.bin`, `mobile.toml`); ambos se retiraron en la fase 4 (siguen en el historial de Git).

## 4b. App de Capacitor (2026-12-03)

La app de iPhone es la SPA de `apps/desktop` en un WKWebView de Capacitor 9 (ADR-036), con el plugin `Atenea` en Swift. `scripts/mobile/ios-build.sh --scheme Atenea` copia la SPA y el paquete de Capacitor al Mac y compila. El laboratorio de la sección 4 (`SpikeConfig` y `ios-lab.sh`) se retiró: el túnel arranca con una red unida (`networkStartConfig`) y el alta llega con la tarea 6.

Informe del subagente que compiló en el Mac (macOS 27.2, Xcode 27.2); lo único que repetí yo fue `scripts/check.sh`, así que ninguna de estas filas es una medición propia:

| Prueba | Resultado |
|---|---|
| Compilación sin firma, dispositivo y simulador (XCFramework con las dos rebanadas) | `BUILD SUCCEEDED` |
| Compilación firmada con equipo, en la sesión gráfica del Mac | `BUILD SUCCEEDED`; app y extensión con grupo de aplicaciones y `packet-tunnel-provider` |
| Simulador: la SPA carga y el plugin responde: `client_status` objeto, `network_list` `[]`, `network_inspect` con código sintético rechaza con texto, `notifications_get` `false`, `autostart_get` `null`, órdenes de la fase 4b y desconocidas con su texto, `up` y `status` de red inexistente con texto | Sí |

No probado:

- El iPhone aparece como «available (paired)» y `devicectl` no lo localiza: no se ha instalado ni lanzado nada en él.
- El socket Unix del App Group entre app y extensión: sigue sin probarse. Es el primer riesgo de la fase y necesita el iPhone.
- El túnel real con `up`: necesita una red unida (tarea 6). En el simulador no hay NetworkExtension, así que allí no se puede probar.

## 5. Qué no se ha probado

- Ninguna ejecución en un Android real; Android solo se probó en emulador (sección 3). En iOS solo hay un iPhone y una versión (sección 4).
- En iOS: el cambio de Wi-Fi a datos, tráfico con la pantalla bloqueada (solo hay 15 min 50 s con la extensión viva y bloqueada, y 39 min más con la extensión viva sin saber cuánto tiempo bloqueada, ambos sin tráfico propio), una hora de túnel con tráfico (la configuración del laboratorio vale como máximo 3600 s), el rendimiento máximo y el consumo de batería.
- Candidatos locales: el backend móvil no anuncia direcciones locales (`local_addrs` vacío, `platform/mobile.rs`), así que dos móviles en la misma Wi-Fi no se emparejan directamente por candidatos locales: solo el reflexivo de STUN y el relay. Es deliberado (el módulo no lee el estado del host) y el laboratorio no lo detecta, porque el par de prueba tiene una IP fija alcanzable.
- La firma de una build de iOS por SSH sin sesión gráfica.
- Los requisitos de TestFlight y Play interno para testers.

## 6. Fase 4, tarea 1: la SPA de escritorio dentro de Capacitor (2026-12-03)

Comprobación de lo que ADR-036 dejaba pendiente. Se construyó la SPA de `apps/desktop` tal cual (`react-router build`, ya en modo SPA: `ssr: false`), sustituyendo en tiempo de build `@wailsio/runtime` por un módulo con datos sintéticos (nombres de ejemplo, `10.77.0.0/24`, `192.0.2.0/24`), y se sirvió con Capacitor 9.0.0 desde un proyecto desechable fuera del repositorio. No se tocó ninguna línea de las pantallas.

| Plataforma | Resultado |
|---|---|
| Android 14 (emulador `atenea34`, 320×640) | El APK de depuración compila (`BUILD SUCCESSFUL`, Gradle 9.8.2) y el WebView carga la SPA con su enrutado: Resumen, Dispositivos, Servidores, Redes y Diagnóstico aparecen y se navega entre ellas |
| iOS 27.0, simulador iPhone 17 | `xcodebuild` sin firmar da `BUILD SUCCEEDED` (Capacitor usa Swift Package Manager) y el WKWebView muestra la SPA; la primera pintura tardó unos 6 s en el simulador |

Hallazgos:

- **Carga:** la SPA funciona sin cambios en los dos WebView. El primer pendiente de ADR-036 queda comprobado para estos dos casos.
- **Maqueta:** la interfaz tiene barra lateral, lista y detalle a la vez; con ancho de teléfono se corta (la lista de dispositivos queda recortada a la derecha) y el texto se parte en columnas estrechas. Hace falta una maqueta móvil de una sola columna: es trabajo de la fase 4b, como ya decía el ADR.
- **iOS:** la cabecera de la app queda bajo la barra de estado, falta aplicar las zonas seguras (`env(safe-area-inset-*)`).
- **Alcance:** el puente era de mentira. No se probó el túnel, ninguna operación real, ni un dispositivo físico (iPhone o Android). El simulador de iOS no sirve para la extensión de túnel (ver sección 4), pero sí para el WebView.
- Los proyectos de Capacitor del spike se borraron; lo que queda en el repositorio es este texto y la entrada de `dependencies.md`.

## 7. Alta de un iPhone físico contra el piloto (2026-12-03)

Prueba con el responsable presente: la app de desarrollo (`Atenea`, con la maqueta móvil de #316) se compiló en el Mac y se instaló en un iPhone 15 Pro Max con `devicectl`. La firma por SSH falla (`errSecInternalComponent`, ver §5); firmó bien un `xcodebuild -allowProvisioningUpdates` lanzado desde Terminal en la sesión gráfica del Mac (llavero desbloqueado), con un `.command` abierto con `open -a Terminal`. El responsable emitió un código de unión con token de un solo uso y 10 minutos de validez, lo pegó en la app (Redes → «Revisar código») y confirmó la unión.

Lo verificado, leyendo el inventario de Atenea One sin modificarlo:

| Comprobación | Resultado |
|---|---|
| Aparece un dispositivo nuevo en la red del piloto que no estaba antes | Sí; los otros cuatro no cambiaron |
| `status` | `approved` (aprobado en el momento del alta) |
| `join_origin` | `token` |
| Nombre | `iPhone` más 4 caracteres (el sufijo de #313) |
| `revoked_at` | vacío |
| `last_config_at`, endpoints, conexión | vacíos / `unknown`: el túnel no se activó |

Límites:

- No se probó el túnel (`up`), ni tráfico, ni ping, ni el socket del motor entre app y extensión.
- El laboratorio de red no sirvió para el iPhone: su control plane está en una red privada de contenedores y el código real exige `https`, así que se usó el piloto con la autorización del responsable.
- Una sola prueba, un solo iPhone y una sola versión de iOS; no se midió la duración del alta.
- El dispositivo queda unido al piloto hasta que el responsable lo retire (Redes → «Salir de la red…» o desde el panel).
