// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException

class TunnelOutputTest {
    private fun packets(count: Int): () -> ByteArray? {
        var left = count
        return { if (left-- > 0) byteArrayOf(0x45) else null }
    }

    @Test fun `un fallo de escritura con la sesion en marcha cierra la entrada una sola vez y deja de escribir`() {
        val failures = mutableListOf<Exception>()
        var writes = 0
        pumpOutbound(packets(5), { writes++; throw IOException("EBADF") }, stopped = { false }, fail = { failures += it })
        assertEquals(1, writes)
        assertEquals(1, failures.size)
    }

    @Test fun `un fallo durante la parada no se trata como caida`() {
        val failures = mutableListOf<Exception>()
        pumpOutbound(packets(1), { throw IOException("cerrado") }, stopped = { true }, fail = { failures += it })
        assertTrue(failures.isEmpty())
    }

    @Test fun `un paquete descartado por saturacion no detiene el escritor`() {
        val failures = mutableListOf<Exception>()
        var writes = 0
        // `write` descarta (cola llena) y sigue: el escritor entrega los demás.
        pumpOutbound(packets(3), { writes++; true }, stopped = { false }, fail = { failures += it })
        assertEquals(3, writes)
        assertTrue(failures.isEmpty())
    }

    @Test fun `el fin de la sesion o del descriptor termina sin caida`() {
        val failures = mutableListOf<Exception>()
        pumpOutbound(packets(0), { true }, stopped = { false }, fail = { failures += it })
        var writes = 0
        pumpOutbound(packets(3), { writes++; false }, stopped = { false }, fail = { failures += it })
        assertEquals(1, writes)
        assertTrue(failures.isEmpty())
    }
}
