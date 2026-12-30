package dev.h82.note.example

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal class DeviceKeys(val appKey: String, val authKey: String) {
    fun valid() = appKey.length == 16 && appKey.all { it.code in 32..126 } &&
        authKey.matches(Regex("[0-9a-fA-F]{32}"))

    override fun toString() = "DeviceKeys"
}

internal object DeviceKeyStore {
    private const val alias = "dev.h82.note.example.credentials"
    private const val transformation = "AES/GCM/NoPadding"

    fun save(directory: File, credentials: DeviceKeys) {
        check(directory.isDirectory || directory.mkdirs())
        val cipher = Cipher.getInstance(transformation)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.updateAAD(directory.name.toByteArray(Charsets.US_ASCII))
        val data = cipher.doFinal((credentials.appKey + credentials.authKey).toByteArray(Charsets.US_ASCII))
        val file = file(directory)
        val output = file.startWrite()
        try {
            output.write(cipher.iv)
            output.write(data)
            file.finishWrite(output)
        } catch (error: Exception) {
            file.failWrite(output)
            throw error
        }
    }

    fun load(directory: File): DeviceKeys? {
        val encrypted = file(directory)
        if (!encrypted.baseFile.isFile) return null
        val data = encrypted.readFully()
        require(data.size == 76)
        val cipher = Cipher.getInstance(transformation)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data, 0, 12))
        cipher.updateAAD(directory.name.toByteArray(Charsets.US_ASCII))
        val plain = cipher.doFinal(data, 12, data.size - 12).toString(Charsets.US_ASCII)
        return DeviceKeys(plain.substring(0, 16), plain.substring(16)).also { require(it.valid()) }
    }

    fun forget(directory: File) = file(directory).delete()

    private fun file(directory: File) = AtomicFile(File(directory, "device-credentials"))

    @Synchronized
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build(),
            )
        }.generateKey()
    }
}
