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

Pendiente (tarea 7).

## 4. Resultados del spike de iOS

Pendiente (tarea 9).

## 5. Qué no se ha probado

- Ninguna compilación completa (`cargo build`, enlazado, `.so`, XCFramework).
- Ninguna ejecución en un emulador, un Android real o un iPhone real.
- La memoria de la extensión de iOS, la vida del túnel en segundo plano y el cambio de Wi-Fi a datos.
- La firma de una build de iOS por SSH sin sesión gráfica.
- Los requisitos de TestFlight y Play interno para testers.
