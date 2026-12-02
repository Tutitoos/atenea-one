<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Cliente móvil: resultados de los spikes y línea base

Registro de lo medido para [ADR-035](../architecture/ADR-035-cliente-movil.md). Cada dato lleva fecha, máquina y versión. Lo que no se probó está en su propia sección y no se da por hecho.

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
- El script solo compila; **no se ha probado** `xcodebuild` con un proyecto de app ni la firma, porque `apps/ios` no existe todavía (tarea 9). La opción `--scheme` falla con un mensaje claro mientras tanto.
- No hay evidencia de que el XCFramework funcione en un iPhone: solo se comprobó que se genera.

## 3. Resultados del spike de Android

Medido el 2026-12-02 en el emulador `atenea34` (Android 14, API 34, `google_apis` x86_64, con KVM), build de depuración de `apps/android` con `atenea-mobile` (`scripts/mobile/android-build.sh`) y laboratorio de `scripts/mobile/android-lab.sh` (raíz, emisor, teléfono y `atenea-testpeer` locales; el emulador llega al par por `10.0.2.2`).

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

**Sin medir** (necesita un Android real): cambio de Wi-Fi a datos y reconexión, 30 minutos con pantalla bloqueada, ahorro de batería, consumo de datos y de batería, comportamiento de Doze y del limitador de procesos del fabricante, rendimiento (solo se midió latencia con paquetes sueltos), y el desvío de todo el tráfico con `routes` y DNS.

## 4. Resultados del spike de iOS

Estado a 2026-12-02: **el proyecto compila, pero no se ha ejecutado nada en un iPhone.** Esta sección se completa cuando el responsable aporte los datos de Apple y un iPhone real.

Hecho y verificado en el Mac (Xcode 27.2, SDK de iOS 27.2, mínimo 17.0):

- `apps/ios` (`project.yml` de XcodeGen 2.49.0, fijado por hash en el puente): una app SwiftUI con un interruptor y la extensión `PacketTunnelProvider`, que crea `TunChannels`, llama a `start`, aplica `networkState()` con `setTunnelNetworkSettings`, empuja los paquetes de `packetFlow.readPackets` con `pushPacket` y escribe los de `nextOutbound`. La extensión registra cada 10 s `os_proc_available_memory()` (Step 3 del plan).
- `ATENEA_MAC_SSH=… scripts/mobile/ios-build.sh --scheme AteneaSpike` genera el proyecto, compila app y extensión y enlaza `libatenea_mobile.a`, **sin firmar** mientras no haya `ATENEA_TEAM_ID`. `BUILD SUCCEEDED` en la última ejecución. Con `ATENEA_TEAM_ID` y `ATENEA_BUNDLE_PREFIX` usa `-allowProvisioningUpdates`, sin probar.
- La extensión enlaza con `-lresolv`; no hizo falta nada más del sistema.

**El simulador no sirve para este spike (probado el 2026-12-02, simulador iPhone 17, iOS 27.0, build firmada ad hoc, arm64).** La app arrancó con la configuración del laboratorio dentro, pero `NETunnelProviderManager.saveToPreferences` falló con `NEVPNErrorDomain Code=5 "IPC failed"` (`Failed to send a 6 message to nehelper: Connection invalid`): el simulador no tiene el servicio de Network Extension, así que la extensión no arranca allí. Además, sin verificarlo, el simulador comparte la memoria del Mac y no impondría el límite de las extensiones de iOS, que es el dato que decide el spike. La opción `--simulator` del puente se descartó por inútil. Hace falta un iPhone real.

Decisión provisional (sin medir): leer los paquetes con los callbacks de `packetFlow`; el descriptor interno del socket no es API pública y se descarta salvo que el rendimiento medido lo obligue.

Falta, y necesita iPhone, perfil con *Network Extension* y *App Groups* y sesión de Xcode: instalar, medir la memoria de la extensión con el motor real (arranque, con tráfico y tras una hora), ping dentro del túnel, cambio de Wi-Fi a datos, 30 minutos con pantalla bloqueada, y el rendimiento. La configuración del laboratorio debe dejarse en `apps/ios/SpikeConfig/` (`noise.key`, `identity.key`, `config.bin`, `mobile.toml`, los mismos ficheros que genera `android-lab.sh`); esa carpeta está en `.gitignore`.

## 5. Qué no se ha probado

- Ninguna ejecución en un Android real ni en un iPhone real; Android solo se probó en emulador (sección 3).
- La memoria de la extensión de iOS, la vida del túnel en segundo plano y el cambio de Wi-Fi a datos.
- La firma de una build de iOS por SSH sin sesión gráfica.
- Los requisitos de TestFlight y Play interno para testers.
