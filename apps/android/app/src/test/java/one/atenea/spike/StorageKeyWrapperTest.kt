// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class StorageKeyWrapperTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun `el envoltorio queda completo, sin temporal, y se sincroniza su directorio`() {
        val synced = mutableListOf<File>()
        writeWrapperDurably(folder.root, "storage.key", byteArrayOf(1, 2, 3)) { synced += it }
        assertArrayEquals(byteArrayOf(1, 2, 3), File(folder.root, "storage.key").readBytes())
        assertFalse(File(folder.root, "storage.key.tmp").exists())
        assertEquals(listOf(folder.root), synced)
    }

    @Test fun `si no se puede renombrar el temporal, falla y no deja nada`() {
        // Un directorio con contenido en el destino impide el renombrado.
        File(folder.root, "storage.key").apply { mkdir(); File(this, "dentro").createNewFile() }
        assertThrows(IllegalStateException::class.java) {
            writeWrapperDurably(folder.root, "storage.key", byteArrayOf(1)) {}
        }
        assertFalse(File(folder.root, "storage.key.tmp").exists())
    }

    @Test fun `si falla la sincronizacion del directorio, el error llega a quien llama`() {
        assertThrows(IOException::class.java) {
            writeWrapperDurably(folder.root, "storage.key", byteArrayOf(1)) { throw IOException("sin fsync") }
        }
    }

    @Test fun `si no se puede escribir el temporal, no queda nada en su lugar`() {
        // Un directorio vacío donde iría el temporal impide abrirlo para escribir.
        File(folder.root, "storage.key.tmp").mkdir()
        assertThrows(FileNotFoundException::class.java) {
            writeWrapperDurably(folder.root, "storage.key", byteArrayOf(1)) {}
        }
        assertFalse(File(folder.root, "storage.key.tmp").exists())
        assertFalse(File(folder.root, "storage.key").exists())
    }
}
