package com.wavelink.core.security

import com.wavelink.core.protocol.AudioPacketHeader
import com.wavelink.core.protocol.AudioStreamId
import com.wavelink.core.protocol.ControlHeader
import com.wavelink.core.protocol.ProtocolConstants
import org.bouncycastle.crypto.digests.SHA256Digest
import org.bouncycastle.crypto.generators.HKDFBytesGenerator
import org.bouncycastle.crypto.macs.HMac
import org.bouncycastle.crypto.modes.ChaCha20Poly1305
import org.bouncycastle.crypto.params.AEADParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.params.HKDFParameters
import org.bouncycastle.crypto.params.KeyParameter
import org.bouncycastle.crypto.params.X25519PrivateKeyParameters
import org.bouncycastle.crypto.params.X25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Locale

class CryptoException(message: String, cause: Throwable? = null) : Exception(message, cause)

/**
 * Ephemeral X25519 key pair (RFC 7748) for a single WaveLink handshake.
 */
class EphemeralKeyPair private constructor(
    private val privateKey: X25519PrivateKeyParameters
) {
    val publicBytes: ByteArray = privateKey.generatePublicKey().encoded

    fun diffieHellman(peerPublicBytes: ByteArray): ByteArray {
        if (peerPublicBytes.size != 32) {
            throw CryptoException("Peer X25519 public key must be 32 bytes")
        }
        val peerPub = X25519PublicKeyParameters(peerPublicBytes, 0)
        val shared = ByteArray(32)
        try {
            privateKey.generateSecret(peerPub, shared, 0)
        } catch (e: Exception) {
            throw CryptoException("Non-contributory X25519 shared secret rejected", e)
        }
        // Reject non-contributory all-zero shared secrets (low-order Curve25519 points)
        var acc = 0
        for (b in shared) acc = acc or (b.toInt() and 0xFF)
        if (acc == 0) {
            throw CryptoException("Non-contributory X25519 shared secret rejected")
        }
        return shared
    }

    companion object {
        fun generate(rng: SecureRandom = SecureRandom()): EphemeralKeyPair =
            EphemeralKeyPair(X25519PrivateKeyParameters(rng))

        fun fromSecretBytes(secret: ByteArray): EphemeralKeyPair {
            require(secret.size == 32)
            return EphemeralKeyPair(X25519PrivateKeyParameters(secret, 0))
        }
    }
}

/**
 * Directional session keys derived via HKDF-SHA256 (RFC 5869).
 * Secret key arrays can be explicitly wiped via [zeroize].
 */
class SessionKeys(
    val c2sControlKey: ByteArray,
    val s2cControlKey: ByteArray,
    val c2sAudioKey: ByteArray,
    val s2cAudioKey: ByteArray,
    val pairingMacKey: ByteArray,
    val sasCode: String,
    val transcriptHash: ByteArray
) {
    fun zeroize() {
        c2sControlKey.fill(0)
        s2cControlKey.fill(0)
        c2sAudioKey.fill(0)
        s2cAudioKey.fill(0)
        pairingMacKey.fill(0)
    }

    override fun toString(): String = "SessionKeys(sasCode=$sasCode, keys=<redacted>)"
}

/**
 * Audited cryptographic primitives interoperable byte-for-byte with Rust `wavelink-network`.
 */
object WaveLinkCrypto {
    private val secureRandom = SecureRandom()

    private val TRANSCRIPT_DOMAIN = "WaveLink-v1-Transcript".toByteArray(Charsets.UTF_8)
    private val CLIENT_AUTH_DOMAIN = "WaveLink-v1-ClientAuth".toByteArray(Charsets.UTF_8)
    private val SERVER_AUTH_DOMAIN = "WaveLink-v1-ServerAuth".toByteArray(Charsets.UTF_8)
    private val INFO_C2S_CTRL = "wavelink-v1-c2s-ctrl".toByteArray(Charsets.UTF_8)
    private val INFO_S2C_CTRL = "wavelink-v1-s2c-ctrl".toByteArray(Charsets.UTF_8)
    private val INFO_C2S_AUDIO = "wavelink-v1-c2s-audio".toByteArray(Charsets.UTF_8)
    private val INFO_S2C_AUDIO = "wavelink-v1-s2c-audio".toByteArray(Charsets.UTF_8)
    private val INFO_PAIRING_MAC = "wavelink-v1-pairing-mac".toByteArray(Charsets.UTF_8)
    private val INFO_SAS = "wavelink-v1-sas".toByteArray(Charsets.UTF_8)

    fun randomBytes(count: Int): ByteArray = ByteArray(count).also { secureRandom.nextBytes(it) }

    fun generateEd25519Seed(): ByteArray = randomBytes(32)

    fun ed25519PublicFromSeed(seed: ByteArray): ByteArray {
        require(seed.size == 32)
        return Ed25519PrivateKeyParameters(seed, 0).generatePublicKey().encoded
    }

    fun publicKeyFingerprint(ed25519Pub: ByteArray): String {
        val digest = sha256(ed25519Pub)
        return digest.take(8).joinToString("") { String.format(Locale.US, "%02x", it) }
    }

    fun sha256(vararg parts: ByteArray): ByteArray {
        val md = SHA256Digest()
        for (p in parts) md.update(p, 0, p.size)
        val out = ByteArray(32)
        md.doFinal(out, 0)
        return out
    }

    fun computeTranscriptHash(
        clientDeviceId: String,
        serverDeviceId: String,
        clientIdentityPub: ByteArray,
        serverIdentityPub: ByteArray,
        clientEphemeralPub: ByteArray,
        serverEphemeralPub: ByteArray,
        clientNonce: ByteArray,
        serverNonce: ByteArray,
        sessionId: ByteArray
    ): ByteArray = sha256(
        TRANSCRIPT_DOMAIN,
        clientDeviceId.toByteArray(Charsets.UTF_8),
        serverDeviceId.toByteArray(Charsets.UTF_8),
        clientIdentityPub,
        serverIdentityPub,
        clientEphemeralPub,
        serverEphemeralPub,
        clientNonce,
        serverNonce,
        sessionId
    )

    fun deriveSessionKeys(sharedSecret: ByteArray, transcriptHash: ByteArray): SessionKeys {
        fun expand(info: ByteArray, len: Int): ByteArray {
            val hkdf = HKDFBytesGenerator(SHA256Digest())
            hkdf.init(HKDFParameters(sharedSecret, transcriptHash, info))
            val out = ByteArray(len)
            hkdf.generateBytes(out, 0, len)
            return out
        }

        val c2sCtrl = expand(INFO_C2S_CTRL, 32)
        val s2cCtrl = expand(INFO_S2C_CTRL, 32)
        val c2sAudio = expand(INFO_C2S_AUDIO, 32)
        val s2cAudio = expand(INFO_S2C_AUDIO, 32)
        val pairMac = expand(INFO_PAIRING_MAC, 32)
        val sasRaw = expand(INFO_SAS, 4)

        val sasUint = ByteBuffer.wrap(sasRaw).order(ByteOrder.BIG_ENDIAN).int.toLong() and 0xFFFFFFFFL
        val sasCode = String.format(Locale.US, "%06d", sasUint % 1_000_000L)

        return SessionKeys(
            c2sControlKey = c2sCtrl,
            s2cControlKey = s2cCtrl,
            c2sAudioKey = c2sAudio,
            s2cAudioKey = s2cAudio,
            pairingMacKey = pairMac,
            sasCode = sasCode,
            transcriptHash = transcriptHash.copyOf()
        )
    }

    fun signTranscript(ed25519Seed: ByteArray, isClient: Boolean, transcriptHash: ByteArray): ByteArray {
        val domain = if (isClient) CLIENT_AUTH_DOMAIN else SERVER_AUTH_DOMAIN
        val msg = domain + transcriptHash
        val signer = Ed25519Signer()
        signer.init(true, Ed25519PrivateKeyParameters(ed25519Seed, 0))
        signer.update(msg, 0, msg.size)
        return signer.generateSignature()
    }

    fun verifyTranscriptSignature(
        peerIdentityPub: ByteArray,
        peerIsClient: Boolean,
        transcriptHash: ByteArray,
        signature: ByteArray
    ): Boolean {
        if (peerIdentityPub.size != 32 || signature.size != 64) return false
        val domain = if (peerIsClient) CLIENT_AUTH_DOMAIN else SERVER_AUTH_DOMAIN
        val msg = domain + transcriptHash
        val verifier = Ed25519Signer()
        verifier.init(false, Ed25519PublicKeyParameters(peerIdentityPub, 0))
        verifier.update(msg, 0, msg.size)
        return verifier.verifySignature(signature)
    }

    fun computePairingMac(
        pairingMacKey: ByteArray,
        pairingCode: String,
        transcriptHash: ByteArray
    ): ByteArray {
        val hmac = HMac(SHA256Digest())
        hmac.init(KeyParameter(pairingMacKey))
        val codeBytes = pairingCode.trim().toByteArray(Charsets.UTF_8)
        hmac.update(codeBytes, 0, codeBytes.size)
        hmac.update(transcriptHash, 0, transcriptHash.size)
        val out = ByteArray(32)
        hmac.doFinal(out, 0)
        return out
    }

    fun verifyPairingMac(
        pairingMacKey: ByteArray,
        expectedCode: String,
        transcriptHash: ByteArray,
        providedMac: ByteArray
    ): Boolean {
        if (providedMac.size != 32) return false
        val expected = computePairingMac(pairingMacKey, expectedCode, transcriptHash)
        return MessageDigest.isEqual(expected, providedMac)
    }

    private fun controlNonce(sequence: Long): ByteArray {
        val bb = ByteBuffer.allocate(12).order(ByteOrder.BIG_ENDIAN)
        bb.putInt(0)
        bb.putLong(sequence)
        return bb.array()
    }

    private fun audioNonce(streamId: AudioStreamId, extendedSeq: Long): ByteArray {
        val bb = ByteBuffer.allocate(12).order(ByteOrder.BIG_ENDIAN)
        bb.put(streamId.code.toByte())
        bb.put(0)
        bb.put(0)
        bb.put(0)
        bb.putLong(extendedSeq)
        return bb.array()
    }

    private fun aeadProcess(
        encrypt: Boolean,
        key: ByteArray,
        nonce: ByteArray,
        aad: ByteArray,
        input: ByteArray,
        inOffset: Int = 0,
        inLen: Int = input.size
    ): ByteArray {
        val cipher = ChaCha20Poly1305()
        cipher.init(encrypt, AEADParameters(KeyParameter(key), 128, nonce, aad))
        val out = ByteArray(cipher.getOutputSize(inLen))
        var len = cipher.processBytes(input, inOffset, inLen, out, 0)
        try {
            len += cipher.doFinal(out, len)
        } catch (e: Exception) {
            throw CryptoException("ChaCha20-Poly1305 authentication failed", e)
        }
        return if (len == out.size) out else out.copyOf(len)
    }

    fun encryptControlPayload(key: ByteArray, header: ControlHeader, plaintext: ByteArray): ByteArray =
        aeadProcess(true, key, controlNonce(header.sequence), header.toBytes(), plaintext)

    fun decryptControlPayload(key: ByteArray, header: ControlHeader, ciphertextWithTag: ByteArray): ByteArray =
        aeadProcess(false, key, controlNonce(header.sequence), header.toBytes(), ciphertextWithTag)

    fun encryptAudioPacket(
        key: ByteArray,
        header: AudioPacketHeader,
        extendedSeq: Long,
        opusPayload: ByteArray
    ): ByteArray {
        val aad = header.toBytes()
        val ct = aeadProcess(true, key, audioNonce(header.streamId, extendedSeq), aad, opusPayload)
        return aad + ct
    }

    fun decryptAudioPacket(
        key: ByteArray,
        datagram: ByteArray,
        datagramLen: Int,
        header: AudioPacketHeader,
        extendedSeq: Long
    ): ByteArray {
        val aad = datagram.copyOfRange(0, ProtocolConstants.AUDIO_HEADER_LEN)
        val ctLen = datagramLen - ProtocolConstants.AUDIO_HEADER_LEN
        return aeadProcess(
            false,
            key,
            audioNonce(header.streamId, extendedSeq),
            aad,
            datagram,
            ProtocolConstants.AUDIO_HEADER_LEN,
            ctLen
        )
    }
}

/**
 * 64-packet sliding-window anti-replay tracker for UDP audio streams.
 */
class ReplayWindow {
    private var initialized = false
    private var maxSeq = 0L
    private var bitmap = 0L

    fun expandSeq(seq32: Int): Long {
        if (!initialized) return seq32.toLong() and 0xFFFFFFFFL
        val currentLow = maxSeq.toInt()
        val diff = seq32 - currentLow // signed 32-bit wrap-aware delta
        return if (diff >= 0) {
            maxSeq + diff.toLong()
        } else {
            val back = (-diff.toLong())
            if (maxSeq >= back) maxSeq - back else (maxSeq and 0xFFFFFFFF00000000UL.toLong()) or (seq32.toLong() and 0xFFFFFFFFL)
        }
    }

    fun isFresh(seq: Long): Boolean {
        if (!initialized) return true
        if (seq > maxSeq) return true
        val delta = maxSeq - seq
        if (delta >= 64L) return false
        return (bitmap and (1L shl delta.toInt())) == 0L
    }

    fun markAccepted(seq: Long) {
        if (!initialized) {
            initialized = true
            maxSeq = seq
            bitmap = 1L
            return
        }
        if (seq > maxSeq) {
            val shift = seq - maxSeq
            bitmap = if (shift >= 64L) 1L else (bitmap shl shift.toInt()) or 1L
            maxSeq = seq
        } else {
            val delta = maxSeq - seq
            if (delta < 64L) {
                bitmap = bitmap or (1L shl delta.toInt())
            }
        }
    }
}
