// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class TunnelLifecycleTest {
    private val lifecycle = TunnelLifecycle<String, String>()

    private fun start(network: String = "casa"): TunnelLifecycle.Run<String, String> =
        (lifecycle.request(network) as TunnelLifecycle.Decision.Start).run

    @Test fun `la primera peticion arranca y la misma red mientras conecta espera sin arrancar otra`() {
        val run = start()
        assertTrue(lifecycle.request("casa") is TunnelLifecycle.Decision.Connecting)
        assertTrue(lifecycle.adoptSession(run, "sesion"))
        assertTrue(lifecycle.request("casa") is TunnelLifecycle.Decision.Connecting)
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertTrue(lifecycle.request("casa") is TunnelLifecycle.Decision.Connected)
    }

    @Test fun `otra red se rechaza mientras conecta y una vez conectada`() {
        val run = start("casa")
        val connecting = lifecycle.request("oficina") as TunnelLifecycle.Decision.OtherNetwork
        assertEquals("casa", connecting.running)
        lifecycle.adoptTunnel(run, "tun")
        assertTrue(lifecycle.request("oficina") is TunnelLifecycle.Decision.OtherNetwork)
    }

    @Test fun `una parada durante el arranque deja el recurso que llega despues en manos de quien lo creo`() {
        val run = start()
        val resources = lifecycle.stopCurrent()
        assertNull(resources.session)
        assertTrue(run.stopped)
        // El motor termina de arrancar tras la parada: no se registra, así que quien lo creó lo para.
        assertFalse(lifecycle.adoptSession(run, "sesion"))
        assertFalse(lifecycle.adoptTunnel(run, "tun"))
        assertNull(lifecycle.stopCurrent().session)
    }

    @Test fun `la parada entrega cada recurso una sola vez`() {
        val run = start()
        lifecycle.adoptSession(run, "sesion")
        lifecycle.adoptTunnel(run, "tun")
        val first = lifecycle.stopCurrent()
        assertEquals("sesion", first.session)
        assertEquals("tun", first.tunnel)
        val second = lifecycle.stopCurrent()
        assertNull(second.session)
        assertNull(second.tunnel)
    }

    @Test fun `tras parar se puede arrancar de nuevo y la parada vieja no afecta al arranque nuevo`() {
        val old = start("casa")
        lifecycle.stopCurrent()
        val fresh = start("casa")
        assertFalse(fresh.stopped)
        assertTrue(lifecycle.adoptSession(fresh, "nueva"))
        // El hilo del arranque viejo termina tarde y limpia lo suyo: no toca al nuevo.
        val late = lifecycle.stop(old)
        assertNull(late.session)
        assertFalse(fresh.stopped)
        assertTrue(lifecycle.request("casa") is TunnelLifecycle.Decision.Connecting)
        assertEquals("nueva", lifecycle.stop(fresh).session)
    }

    @Test fun `parar un arranque fallido libera la plaza para otra red`() {
        val run = start("casa")
        lifecycle.adoptSession(run, "sesion")
        assertEquals("sesion", lifecycle.stop(run).session)
        assertNotNull(start("oficina"))
    }

    @Test fun `una parada concurrente con el arranque nunca pierde ni duplica la sesion`() {
        repeat(200) {
            val l = TunnelLifecycle<String, String>()
            val run = (l.request("casa") as TunnelLifecycle.Decision.Start).run
            val adopted = java.util.concurrent.atomic.AtomicBoolean()
            val starter = Thread { adopted.set(l.adoptSession(run, "s")) }
            var released: String? = null
            val stopper = Thread { released = l.stopCurrent().session }
            starter.start(); stopper.start(); starter.join(); stopper.join()
            // O la adoptó y la parada la devolvió, o no la adoptó y la parada no vio nada: nunca ambas ni ninguna.
            if (adopted.get()) assertEquals("s", released) else assertNull(released)
        }
    }

    @Test fun `los avisos del arranque llegan a todos los que lo pidieron y una sola vez`() {
        val results = StartResults()
        val seen = mutableListOf<String>()
        results.add { seen += "a:$it" }
        results.add { seen += "b:$it" }
        results.report("fallo")
        results.report("otro")
        assertEquals(listOf("a:fallo", "b:fallo"), seen)
        results.add { seen += "c:$it" }
        results.report(null)
        assertEquals("c:null", seen.last())
    }

    @Test fun `un aviso sin nadie esperando no falla`() {
        StartResults().report("nadie")
    }

    @Test fun `la parada no entrega el descriptor mientras un hilo del tunel lo usa, y lo entrega el ultimo en soltarlo`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertTrue(lifecycle.addUsers(run, 2))
        assertNull(lifecycle.stop(run).tunnel)
        assertNull(lifecycle.releaseUser(run))
        assertEquals("tun", lifecycle.releaseUser(run))
    }

    @Test fun `un hilo que termina antes de la parada no se lleva el descriptor`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertTrue(lifecycle.addUsers(run, 1))
        assertNull(lifecycle.releaseUser(run))
        assertEquals("tun", lifecycle.stop(run).tunnel)
    }

    @Test fun `un hilo que se registra despues de la parada no arranca`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertEquals("tun", lifecycle.stop(run).tunnel)
        assertFalse(lifecycle.addUsers(run, 2))
    }
}
