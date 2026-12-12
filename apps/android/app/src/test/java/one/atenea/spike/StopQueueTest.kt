// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class StopQueueTest {
    @Test fun `pedir una parada lenta vuelve al momento y un arranque espera a que termine`() {
        val queue = StopQueue()
        val release = CountDownLatch(1)
        val done = CountDownLatch(1)
        val asked = System.nanoTime()
        // Plazo finito: si `submit` ejecutara la parada en el hilo que llama, la prueba falla en vez de colgarse.
        queue.submit { release.await(1, TimeUnit.SECONDS); done.countDown() }
        assertTrue("submit no debe esperar a la parada", System.nanoTime() - asked < TimeUnit.MILLISECONDS.toNanos(200))
        val drained = CountDownLatch(1)
        Thread { queue.drain(); drained.countDown() }.start()
        assertTrue("el arranque no debe seguir con la parada pendiente", !drained.await(100, TimeUnit.MILLISECONDS))
        release.countDown()
        assertTrue(drained.await(2, TimeUnit.SECONDS))
        assertEquals(0L, done.count)
    }

    @Test fun `las paradas terminan en orden y un fallo no bloquea las siguientes`() {
        val queue = StopQueue()
        val order = Collections.synchronizedList(mutableListOf<Int>())
        queue.submit { order += 1; throw IllegalStateException("motor") }
        queue.submit { order += 2 }
        queue.drain()
        assertEquals(listOf(1, 2), order)
    }
}
