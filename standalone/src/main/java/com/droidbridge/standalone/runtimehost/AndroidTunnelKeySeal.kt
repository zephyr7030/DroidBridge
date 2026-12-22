package com.droidbridge.standalone.runtimehost

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Encrypts the ChatGPT tunnel's API key under a key that never leaves the Android keystore. */
internal object AndroidTunnelKeySeal {
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val KEY_ALIAS = "droidbridge_tunnel_api_key_v1"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val GCM_TAG_BITS = 128
    private const val GCM_IV_BYTES = 12
    private const val MAX_CIPHERTEXT_BYTES = 528
    private val encoder: Base64.Encoder = Base64.getUrlEncoder().withoutPadding()
    private val decoder: Base64.Decoder = Base64.getUrlDecoder()

    /** Called by the native connections; `seal` answers `ciphertext.iv`, `open` the API key. */
    @JvmStatic
    fun run(operation: String, tunnelId: String, value: String, iv: String): String = when (operation) {
        "seal" -> seal(tunnelId, value)
        "open" -> open(tunnelId, value, iv)
        "forget" -> "".also { keyStore().run { if (containsAlias(KEY_ALIAS)) deleteEntry(KEY_ALIAS) } }
        else -> error("unknown keystore operation")
    }

    private fun seal(tunnelId: String, apiKey: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key(create = true))
        cipher.updateAAD(tunnelId.encodeToByteArray())
        val ciphertext = cipher.doFinal(apiKey.encodeToByteArray())
        return "${encoder.encodeToString(ciphertext)}.${encoder.encodeToString(cipher.iv)}"
    }

    private fun open(tunnelId: String, sealed: String, sealedIv: String): String {
        val iv = decoder.decode(sealedIv).also { check(it.size == GCM_IV_BYTES) }
        val ciphertext = decoder.decode(sealed).also { check(it.size <= MAX_CIPHERTEXT_BYTES) }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(create = false), GCMParameterSpec(GCM_TAG_BITS, iv))
        cipher.updateAAD(tunnelId.encodeToByteArray())
        return cipher.doFinal(ciphertext).toString(Charsets.UTF_8)
    }

    private fun key(create: Boolean): SecretKey {
        (keyStore().getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        check(create)
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE).run {
            init(
                KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                )
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build(),
            )
            generateKey()
        }
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
}
