// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

/**
 * Entrega al sistema los paquetes de [next] con [write] hasta que la sesión termina ([next] da `null`) o ya no hay
 * descriptor ([write] da `false`). [write] descarta por sí mismo lo que no cabe. Cualquier otro fallo de escritura,
 * si no viene de una parada, es terminal y se avisa con [fail]: sin eso la VPN seguía «conectada» sin tráfico de vuelta.
 */
internal fun pumpOutbound(
    next: () -> ByteArray?,
    write: (ByteArray) -> Boolean,
    stopped: () -> Boolean,
    fail: (Exception) -> Unit,
) {
    try {
        while (true) {
            val packet = next() ?: return
            if (!write(packet)) return
        }
    } catch (e: Exception) {
        if (!stopped()) fail(e)
    }
}
