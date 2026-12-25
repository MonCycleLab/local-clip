package com.localclip.android.store

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** `{"v":1,"code":"…","group_id":"…"}` (plan §7.2). Never logged. */
@Serializable
data class GroupSecret(val v: Int = 1, val code: String, @kotlinx.serialization.SerialName("group_id") val groupId: String) {
    override fun toString() = "GroupSecret(v=$v)"
}

sealed class SecretRead {
    data object None : SecretRead()
    data class Ok(val secret: GroupSecret) : SecretRead()
    /** Present but can't be decrypted or parsed: back to the join screen, never a new code. */
    data object Unreadable : SecretRead()
}

interface SecretStore {
    fun load(): SecretRead
    fun save(secret: GroupSecret)
    fun clear()
}

/**
 * Android Keystore AES-GCM key (not exportable) encrypting the secret into
 * `filesDir/secret.bin` = 12-byte IV ‖ ciphertext.
 */
class KeystoreSecretStore(private val file: File, private val alias: String = "localclip.group") : SecretStore {
    private val json = Json { ignoreUnknownKeys = true }

    override fun load(): SecretRead {
        if (!file.exists()) return SecretRead.None
        return try {
            val blob = file.readBytes()
            val key = existingKey() ?: return SecretRead.Unreadable
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, blob, 0, IV_LEN))
            val plain = cipher.doFinal(blob, IV_LEN, blob.size - IV_LEN)
            val s = json.decodeFromString(GroupSecret.serializer(), plain.toString(Charsets.UTF_8))
            if (s.v != 1 || s.code.isEmpty()) SecretRead.Unreadable else SecretRead.Ok(s)
        } catch (e: Exception) {
            SecretRead.Unreadable
        }
    }

    override fun save(secret: GroupSecret) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, existingKey() ?: newKey())
        val iv = cipher.iv
        check(iv.size == IV_LEN)
        val blob = iv + cipher.doFinal(json.encodeToString(GroupSecret.serializer(), secret).toByteArray(Charsets.UTF_8))
        val tmp = File(file.parentFile, "${file.name}.tmp")
        tmp.writeBytes(blob)
        if (!tmp.renameTo(file)) {
            tmp.delete()
            error("secret.bin rename failed")
        }
    }

    override fun clear() {
        file.delete()
    }

    private fun keyStore() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    private fun existingKey(): SecretKey? = (keyStore().getEntry(alias, null) as? KeyStore.SecretKeyEntry)?.secretKey

    private fun newKey(): SecretKey {
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return gen.generateKey()
    }

    private companion object {
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_LEN = 12
    }
}
