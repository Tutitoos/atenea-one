<!-- Copyright 2026 Tutitoos -->
<!-- SPDX-License-Identifier: Apache-2.0 -->
# Cliente móvil: licencias de Gradle y SwiftPM

Revisión del 2026-12-03 de lo que las apps móviles (fase 4, ADR-036) enlazan o empaquetan además de los crates de Rust (esos pasan por `cargo deny`, job `supply-chain`) y del árbol npm (ver `docs/architecture/dependencies.md`).

## Android (Gradle)

- **Qué se revisó:** el classpath de ejecución del APK de depuración (`./gradlew :app:dependencies --configuration debugRuntimeClasspath`, con el lockfile npm de `apps/mobile` instalado), tras resolver versiones: **68 módulos**. La licencia es la que declara el POM de cada módulo en la caché de Gradle (o la de su POM padre); no se ha leído el texto de cada licencia ni los `NOTICE` dentro de los artefactos.
- **Resultado:** todos Apache-2.0 salvo `net.java.dev.jna:jna`, que declara doble licencia **LGPL-2.1-or-later OR Apache-2.0**; se toma Apache-2.0, así que no hay obligación de copyleft. Ningún módulo sin licencia declarada.
- **El propio `capacitor-android`** (proyecto local, `@capacitor/android` 9.0.0) es MIT según su `package.json`.
- **Fuera de este inventario:** herramientas de compilación que no viajan en el APK (Android Gradle Plugin, Gradle, Kotlin compiler, NDK, `cargo-ndk`) y los componentes del SDK de Android; no se han revisado.

| Módulo | Licencia declarada |
|---|---|
| `androidx.activity:activity:1.13.0` | Apache-2.0 |
| `androidx.activity:activity-ktx:1.13.0` | Apache-2.0 |
| `androidx.annotation:annotation:1.10.0` | Apache-2.0 |
| `androidx.annotation:annotation-experimental:1.4.1` | Apache-2.0 |
| `androidx.annotation:annotation-jvm:1.10.0` | Apache-2.0 |
| `androidx.appcompat:appcompat:1.8.0` | Apache-2.0 |
| `androidx.appcompat:appcompat-resources:1.8.0` | Apache-2.0 |
| `androidx.arch.core:core-common:2.2.0` | Apache-2.0 |
| `androidx.arch.core:core-runtime:2.2.0` | Apache-2.0 |
| `androidx.collection:collection:1.6.0` | Apache-2.0 |
| `androidx.collection:collection-jvm:1.6.0` | Apache-2.0 |
| `androidx.compose.runtime:runtime-annotation:1.9.0` | Apache-2.0 |
| `androidx.compose.runtime:runtime-annotation-android:1.9.0` | Apache-2.0 |
| `androidx.concurrent:concurrent-futures:1.1.0` | Apache-2.0 |
| `androidx.coordinatorlayout:coordinatorlayout:1.3.0` | Apache-2.0 |
| `androidx.core:core:1.19.1` | Apache-2.0 |
| `androidx.core:core-ktx:1.19.1` | Apache-2.0 |
| `androidx.core:core-viewtree:1.0.0` | Apache-2.0 |
| `androidx.cursoradapter:cursoradapter:1.0.0` | Apache-2.0 |
| `androidx.customview:customview:1.0.0` | Apache-2.0 |
| `androidx.drawerlayout:drawerlayout:1.0.0` | Apache-2.0 |
| `androidx.emoji2:emoji2:1.3.0` | Apache-2.0 |
| `androidx.emoji2:emoji2-views-helper:1.3.0` | Apache-2.0 |
| `androidx.fragment:fragment:1.9.1` | Apache-2.0 |
| `androidx.interpolator:interpolator:1.0.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-common:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-common-jvm:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-livedata:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-livedata-core:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-livedata-core-ktx:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-process:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-runtime:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-runtime-android:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-runtime-ktx:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-runtime-ktx-android:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-viewmodel:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-viewmodel-android:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-viewmodel-ktx:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-viewmodel-savedstate:2.10.0` | Apache-2.0 |
| `androidx.lifecycle:lifecycle-viewmodel-savedstate-android:2.10.0` | Apache-2.0 |
| `androidx.loader:loader:1.0.0` | Apache-2.0 |
| `androidx.navigationevent:navigationevent:1.0.0` | Apache-2.0 |
| `androidx.navigationevent:navigationevent-android:1.0.0` | Apache-2.0 |
| `androidx.profileinstaller:profileinstaller:1.4.0` | Apache-2.0 |
| `androidx.resourceinspection:resourceinspection-annotation:1.0.1` | Apache-2.0 |
| `androidx.savedstate:savedstate:1.4.0` | Apache-2.0 |
| `androidx.savedstate:savedstate-android:1.4.0` | Apache-2.0 |
| `androidx.savedstate:savedstate-ktx:1.4.0` | Apache-2.0 |
| `androidx.startup:startup-runtime:1.1.1` | Apache-2.0 |
| `androidx.tracing:tracing:2.0.0` | Apache-2.0 |
| `androidx.tracing:tracing-android:2.0.0` | Apache-2.0 |
| `androidx.vectordrawable:vectordrawable:1.1.0` | Apache-2.0 |
| `androidx.vectordrawable:vectordrawable-animated:1.1.0` | Apache-2.0 |
| `androidx.versionedparcelable:versionedparcelable:1.1.1` | Apache-2.0 |
| `androidx.viewpager:viewpager:1.0.0` | Apache-2.0 |
| `androidx.webkit:webkit:1.17.1` | Apache-2.0 |
| `com.google.guava:listenablefuture:1.0` | Apache-2.0 |
| `net.java.dev.jna:jna:5.17.0` | LGPL-2.1-or-later OR Apache-2.0 (se toma Apache-2.0) |
| `org.jetbrains:annotations:23.0.0` | Apache-2.0 |
| `org.jetbrains.kotlin:kotlin-stdlib:2.2.10` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-bom:1.9.0` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:1.9.0` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-serialization-bom:1.7.3` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-serialization-core:1.7.3` | Apache-2.0 |
| `org.jetbrains.kotlinx:kotlinx-serialization-core-jvm:1.7.3` | Apache-2.0 |
| `org.jspecify:jspecify:1.0.0` | Apache-2.0 |

Repetir: `pnpm install --frozen-lockfile`, `cd apps/android && ./gradlew :app:dependencies --configuration debugRuntimeClasspath` y leer las licencias de los POM bajo `~/.gradle/caches/modules-2/files-2.1/`.

**Classpath de `release` (2026-12-04):** `./gradlew --offline :app:dependencies --configuration releaseRuntimeClasspath` da exactamente los mismos 68 módulos y versiones que la tabla (comparados uno a uno con `debugRuntimeClasspath` y con esta tabla: ninguna diferencia en ningún sentido), así que la revisión de licencias vale también para release. No se ha construido ni inspeccionado un APK `release` firmado, ni con minificación: lo que acabe empaquetado solo se comprueba al preparar la distribución.

## iOS (SwiftPM)

- `apps/ios/project.yml` declara un solo paquete, `Capacitor`, por **ruta local** (`apps/mobile/node_modules/@capacitor/ios`, MIT). Su `Package.swift` (tools 6.0) define solo destinos propios (`Capacitor`, `CapacitorObjC`, `CapacitorObjCShims`, `Cordova`, `CapacitorCordova`) y **no declara ninguna dependencia de SwiftPM externa**: no se descarga nada de otros repositorios al resolver.
- **Sin revisar:** `XcodeGen` (herramienta de compilación, versión fijada por hash en `scripts/mobile/ios-build.sh`; no viaja en la app) y los frameworks del sistema (UIKit, WebKit, NetworkExtension…), que no son una dependencia con licencia propia.

## Antes de distribuir

Nada de esto obliga hoy (solo hay builds de desarrollo). Antes de subir a TestFlight o a Google Play hay que incluir en la app los avisos de atribución de Apache-2.0 (y el aviso de MIT de Capacitor). La comparación con el classpath de `release` ya está hecha (arriba).
