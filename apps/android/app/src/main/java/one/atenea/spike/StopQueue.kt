// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import java.util.concurrent.Executors

/**
 * Paradas del motor fuera del hilo que las pide, en orden. `Session.stop` espera hasta 5 s y `onStartCommand`,
 * `onDestroy` y `onRevoke` corren en el hilo principal. Un arranque llama a [drain] antes de crear su motor: el
 * anterior ya ha soltado la plaza, que es única por proceso.
 */
internal class StopQueue {
    private val executor = Executors.newSingleThreadExecutor { work -> Thread(work, "atenea-one-stop").apply { isDaemon = true } }

    /** Encola [work] y vuelve al momento. Un fallo de [work] no impide las paradas siguientes. */
    fun submit(work: () -> Unit) {
        executor.execute { runCatching(work) }
    }

    /** Espera a que terminen las paradas pedidas hasta ahora. */
    fun drain() {
        executor.submit {}.get()
    }
}
