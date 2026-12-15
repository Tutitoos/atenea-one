# Copyright 2026 Tutitoos
# SPDX-License-Identifier: Apache-2.0
# Reglas de R8 para `release`. Lo que se carga por reflexión o por nombre no se puede renombrar ni eliminar.

# JNA: busca clases, campos y métodos de `Structure`, `Callback` y `Library` por nombre y los reserva en nativo.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**

# UniFFI: el Kotlin generado (paquete `uniffi`) define las estructuras y callbacks que JNA llena desde Rust.
-keep class uniffi.** { *; }

# Capacitor instancia el plugin por el nombre de clase que figura en capacitor.plugins.json.
-keep class one.atenea.spike.AteneaOnePlugin { *; }
