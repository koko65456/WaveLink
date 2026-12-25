package com.wavelink.core.security

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.io.File
import java.security.KeyStore
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

data class LocalDeviceIdentity(
    val deviceId: String,
    val deviceName: String,
    val ed25519Seed: ByteArray,
    val ed25519PublicKey: ByteArray,
    val fingerprint: String
) {
    val publicKeyBase64: String
        get() = Base64.encodeToString(ed25519PublicKey, Base64.NO_WRAP)

    override fun toString(): String =
        "LocalDeviceIdentity(deviceId=$deviceId, deviceName=$deviceName, fingerprint=$fingerprint)"
}

/**
 * Protects the device's Ed25519 private identity key using an Android Keystore AES-256-GCM wrapping key.
 * Private keys are never stored in plaintext and never logged.
 */
class AndroidIdentityStore(private val context: Context) {
    companion object {
        private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        private const val KEY_ALIAS = "wavelink_identity_wrap_aes256"
        private const val IDENTITY_FILE = "wavelink_identity.bin"
        private const val DEVICE_ID_PREF = "wavelink_device_meta"
    }

    @Synchronized
    fun loadOrCreate(customName: String? = null): LocalDeviceIdentity {
        val prefs = context.getSharedPreferences(DEVICE_ID_PREF, Context.MODE_PRIVATE)
        val file = File(context.filesDir, IDENTITY_FILE)
        val existingId = prefs.getString("device_id", null)
        val savedName = customName ?: prefs.getString("device_name", null) ?: defaultAndroidName()

        if (existingId != null && file.exists()) {
            val wrapped = file.readBytes()
            if (wrapped.size > 12) {
                val iv = wrapped.copyOfRange(0, 12)
                val ciphertext = wrapped.copyOfRange(12, wrapped.size)
                val seed = unwrapKey(iv, ciphertext)
                val pub = WaveLinkCrypto.ed25519PublicFromSeed(seed)
                return LocalDeviceIdentity(
                    deviceId = existingId,
                    deviceName = savedName,
                    ed25519Seed = seed,
                    ed25519PublicKey = pub,
                    fingerprint = WaveLinkCrypto.publicKeyFingerprint(pub)
                )
            }
        }

        val deviceId = UUID.randomUUID().toString()
        val seed = WaveLinkCrypto.generateEd25519Seed()
        val (iv, ciphertext) = wrapKey(seed)
        file.writeBytes(iv + ciphertext)
        prefs.edit()
            .putString("device_id", deviceId)
            .putString("device_name", savedName)
            .apply()

        val pub = WaveLinkCrypto.ed25519PublicFromSeed(seed)
        return LocalDeviceIdentity(
            deviceId = deviceId,
            deviceName = savedName,
            ed25519Seed = seed,
            ed25519PublicKey = pub,
            fingerprint = WaveLinkCrypto.publicKeyFingerprint(pub)
        )
    }

    fun updateDeviceName(name: String) {
        val clean = name.trim().take(64)
        if (clean.isEmpty()) return
        context.getSharedPreferences(DEVICE_ID_PREF, Context.MODE_PRIVATE)
            .edit()
            .putString("device_name", clean)
            .apply()
    }

    private fun getOrCreateMasterKey(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }

        val keyGen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        keyGen.init(spec)
        return keyGen.generateKey()
    }

    private fun wrapKey(seed: ByteArray): Pair<ByteArray, ByteArray> {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateMasterKey())
        val ct = cipher.doFinal(seed)
        return cipher.iv to ct
    }

    private fun unwrapKey(iv: ByteArray, ciphertext: ByteArray): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateMasterKey(), GCMParameterSpec(128, iv))
        return cipher.doFinal(ciphertext)
    }

    private fun defaultAndroidName(): String {
        val model = Build.MODEL?.trim().orEmpty()
        return if (model.isNotEmpty()) model else "Android Phone"
    }
}
