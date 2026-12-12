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
        (lifecycle.request(network) {} as TunnelLifecycle.Decision.Start).run

    @Test fun `la primera peticion arranca y la misma red mientras conecta espera sin arrancar otra`() {
        val run = start()
        assertTrue(lifecycle.request("casa") {} is TunnelLifecycle.Decision.Connecting)
        assertTrue(lifecycle.adoptSession(run, "sesion"))
        assertTrue(lifecycle.request("casa") {} is TunnelLifecycle.Decision.Connecting)
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertTrue(lifecycle.request("casa") {} is TunnelLifecycle.Decision.Connected)
    }

    @Test fun `otra red se rechaza mientras conecta y una vez conectada`() {
        val run = start("casa")
        val connecting = lifecycle.request("oficina") {} as TunnelLifecycle.Decision.OtherNetwork
        assertEquals("casa", connecting.running)
        lifecycle.adoptTunnel(run, "tun")
        assertTrue(lifecycle.request("oficina") {} is TunnelLifecycle.Decision.OtherNetwork)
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
        assertTrue(lifecycle.request("casa") {} is TunnelLifecycle.Decision.Connecting)
        assertEquals("nueva", lifecycle.stop(fresh).session)
    }

    @Test fun `la parada tardia de un arranque viejo no deja el servicio inactivo si hay otro en marcha`() {
        val old = start("casa")
        assertTrue(lifecycle.stopCurrent().idle)
        val fresh = start("casa")
        assertTrue(lifecycle.adoptTunnel(fresh, "tun"))
        // El hilo del arranque viejo falla tarde: no debe quitar la notificación ni parar el servicio de `fresh`.
        assertFalse(lifecycle.stop(old).idle)
        assertTrue(lifecycle.request("casa") {} is TunnelLifecycle.Decision.Connected)
        assertTrue(lifecycle.stop(fresh).idle)
    }

    @Test fun `parar el arranque en marcha o sin ninguno deja el servicio inactivo`() {
        assertTrue(lifecycle.stopCurrent().idle)
        val run = start()
        assertTrue(lifecycle.stop(run).idle)
        assertTrue(lifecycle.stop(run).idle)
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
            val run = (l.request("casa") {} as TunnelLifecycle.Decision.Start).run
            val adopted = java.util.concurrent.atomic.AtomicBoolean()
            val starter = Thread { adopted.set(l.adoptSession(run, "s")) }
            var released: String? = null
            val stopper = Thread { released = l.stopCurrent().session }
            starter.start(); stopper.start(); starter.join(); stopper.join()
            // O la adoptó y la parada la devolvió, o no la adoptó y la parada no vio nada: nunca ambas ni ninguna.
            if (adopted.get()) assertEquals("s", released) else assertNull(released)
        }
    }

    @Test fun `quienes piden la misma red mientras conecta reciben el resultado del arranque, una sola vez`() {
        val seen = mutableListOf<String>()
        val run = (lifecycle.request("casa") { seen += "a:$it" } as TunnelLifecycle.Decision.Start).run
        assertTrue(lifecycle.request("casa") { seen += "b:$it" } is TunnelLifecycle.Decision.Connecting)
        lifecycle.finish(run).forEach { it("fallo") }
        assertEquals(listOf("a:fallo", "b:fallo"), seen)
        assertTrue(lifecycle.finish(run).isEmpty())
    }

    @Test fun `la respuesta de otra red no llega a quien ya espera el arranque de la red en marcha`() {
        val casa = mutableListOf<String?>()
        val oficina = mutableListOf<String?>()
        val run = (lifecycle.request("casa") { casa += it } as TunnelLifecycle.Decision.Start).run
        assertTrue(lifecycle.request("oficina") { oficina += it } is TunnelLifecycle.Decision.OtherNetwork)
        lifecycle.finish(run).forEach { it(null) }
        assertEquals(listOf<String?>(null), casa)
        assertTrue(oficina.isEmpty())
    }

    @Test fun `una peticion de la red ya conectada no queda esperando el resultado del arranque`() {
        val casa = mutableListOf<String?>()
        val run = (lifecycle.request("casa") { casa += it } as TunnelLifecycle.Decision.Start).run
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertTrue(lifecycle.request("casa") { casa += "tarde" } is TunnelLifecycle.Decision.Connected)
        lifecycle.finish(run).forEach { it(null) }
        assertEquals(listOf<String?>(null), casa)
    }

    @Test fun `la parada no entrega el descriptor mientras un hilo del tunel lo usa, y lo entrega el ultimo en soltarlo`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertEquals("tun", lifecycle.acquireTunnel(run))
        assertEquals("tun", lifecycle.acquireTunnel(run))
        assertNull(lifecycle.stop(run).tunnel)
        assertNull(lifecycle.releaseTunnel(run, "tun"))
        assertEquals("tun", lifecycle.releaseTunnel(run, "tun"))
    }

    @Test fun `un uso que termina antes de la parada no se lleva el descriptor`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertEquals("tun", lifecycle.acquireTunnel(run))
        assertNull(lifecycle.releaseTunnel(run, "tun"))
        assertEquals("tun", lifecycle.stop(run).tunnel)
    }

    @Test fun `tras la parada ningun hilo obtiene el descriptor`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "tun"))
        assertEquals("tun", lifecycle.stop(run).tunnel)
        assertNull(lifecycle.acquireTunnel(run))
    }

    @Test fun `un cambio de red pasa los usos nuevos al descriptor nuevo y deja cerrar el viejo al soltarlo`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "viejo"))
        assertEquals("viejo", lifecycle.acquireTunnel(run))
        val replaced = lifecycle.replaceTunnel(run, "nuevo")
        assertTrue(replaced.accepted)
        assertNull(replaced.close)
        assertEquals("nuevo", lifecycle.acquireTunnel(run))
        assertEquals("viejo", lifecycle.releaseTunnel(run, "viejo"))
        assertNull(lifecycle.releaseTunnel(run, "nuevo"))
        assertEquals("nuevo", lifecycle.stop(run).tunnel)
    }

    @Test fun `un descriptor viejo sin uso se cierra en el cambio y uno nuevo tras la parada es de quien lo creo`() {
        val run = start()
        assertTrue(lifecycle.adoptTunnel(run, "viejo"))
        val replaced = lifecycle.replaceTunnel(run, "nuevo")
        assertTrue(replaced.accepted)
        assertEquals("viejo", replaced.close)
        assertEquals("nuevo", lifecycle.stop(run).tunnel)
        val late = lifecycle.replaceTunnel(run, "tarde")
        assertFalse(late.accepted)
        assertEquals("tarde", late.close)
    }

    @Test fun `cambios, usos y parada concurrentes cierran cada descriptor una vez y nunca en uso`() {
        repeat(200) {
            val l = TunnelLifecycle<String, String>()
            val run = (l.request("casa") {} as TunnelLifecycle.Decision.Start).run
            assertTrue(l.adoptTunnel(run, "t0"))
            val inUse = java.util.concurrent.ConcurrentHashMap<String, Int>()
            val closed = java.util.concurrent.ConcurrentLinkedQueue<String>()
            val closedInUse = java.util.concurrent.ConcurrentLinkedQueue<String>()
            fun close(t: String?) {
                if (t == null) return
                if ((inUse[t] ?: 0) != 0) closedInUse += t
                closed += t
            }
            val users = List(2) {
                Thread {
                    while (true) {
                        val t = l.acquireTunnel(run) ?: break
                        inUse.merge(t, 1, Int::plus)
                        Thread.yield()
                        inUse.merge(t, -1, Int::plus)
                        close(l.releaseTunnel(run, t))
                    }
                }
            }
            val switcher = Thread { for (i in 1..20) close(l.replaceTunnel(run, "t$i").close) }
            users.forEach(Thread::start)
            switcher.start()
            switcher.join()
            close(l.stop(run).tunnel)
            users.forEach(Thread::join)
            assertEquals((0..20).map { "t$it" }.toSet(), closed.toSet())
            assertEquals(21, closed.size)
            assertTrue(closedInUse.isEmpty())
        }
    }
}
