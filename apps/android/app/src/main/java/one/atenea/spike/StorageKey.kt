// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.Os
import android.system.OsConstants
import java.io.File
import java.io.FileOutputStream
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.atenea_one_mobile.installStorageKey

/**
 * Clave de almacenamiento del núcleo (ADR-037). El núcleo cifra con ella las claves privadas y el estado de
 * cada red; aquí se custodia: 32 bytes aleatorios envueltos con una clave AES-GCM del Android Keystore que
 * no sale del sistema (y del chip seguro, si lo hay). El envoltorio vive en `noBackupFilesDir`, fuera de las
 * copias de seguridad, así que restaurar en otro teléfono no trae claves que no se puedan abrir.
 */
internal object StorageKey {
    private const val ALIAS = "one.atenea.storage"
    private const val FILE = "storage.key"
    private const val IV_BYTES = 12

    @Volatile private var installed = false

    /** Entrega la clave al núcleo una vez por proceso. Si el envoltorio existe pero no se abre, falla: generar otra dejaría huérfanas las claves ya cifradas. */
    @Synchronized
    fun ensure(context: Context, root: String) {
        if (installed) return
        val wrapper = File(context.noBackupFilesDir, FILE)
        val key = if (wrapper.exists()) unwrap(wrapper.readBytes()) else create(context.noBackupFilesDir)
        try {
            installStorageKey(root, key)
        } finally {
            key.fill(0)
        }
        installed = true
    }

    private fun keystoreKey(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            .apply { init(spec) }
            .generateKey()
    }

    private fun create(dir: File): ByteArray {
        val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, keystoreKey()) }
        writeWrapperDurably(dir, FILE, cipher.iv + cipher.doFinal(key)) { syncDirectory(it) }
        return key
    }

    /** Sin esto, el renombrado de [create] puede perderse en un corte aunque el contenido ya esté en disco. */
    private fun syncDirectory(dir: File) {
        val fd = Os.open(dir.path, OsConstants.O_RDONLY, 0)
        try {
            Os.fsync(fd)
        } finally {
            Os.close(fd)
        }
    }

    private fun unwrap(blob: ByteArray): ByteArray {
        if (blob.size <= IV_BYTES) error(UNREADABLE)
        return try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply {
                init(Cipher.DECRYPT_MODE, keystoreKey(), GCMParameterSpec(128, blob, 0, IV_BYTES))
            }
            cipher.doFinal(blob, IV_BYTES, blob.size - IV_BYTES)
        } catch (e: Exception) {
            throw IllegalStateException(UNREADABLE, e)
        }
    }

    private const val UNREADABLE =
        "La clave de almacenamiento no se puede abrir (el Keystore de este teléfono ya no la reconoce). Borra los datos de la app y vuelve a unirte a la red."
}

/**
 * Escribe [blob] como `dir/name` sin dejar un envoltorio truncado si se corta la energía: escribe un temporal, lo lleva
 * al disco, lo renombra y sincroniza el directorio con [syncDir]. Si algo falla, el temporal no queda.
 */
internal fun writeWrapperDurably(dir: File, name: String, blob: ByteArray, syncDir: (File) -> Unit) {
    val target = File(dir, name)
    val tmp = File(dir, "$name.tmp")
    try {
        FileOutputStream(tmp).use { out ->
            out.write(blob)
            out.fd.sync()
        }
        if (!tmp.renameTo(target)) error("No se pudo guardar la clave de almacenamiento.")
        syncDir(dir)
    } catch (e: Throwable) {
        tmp.delete()
        throw e
    }
}
