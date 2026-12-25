package com.wavelink.core.security

import com.wavelink.core.protocol.AudioPacketHeader
import com.wavelink.core.protocol.AudioStreamId
import com.wavelink.core.protocol.ControlHeader
import com.wavelink.core.protocol.MessageType
import com.wavelink.core.protocol.ProtocolConstants
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class WaveLinkCryptoTest {

    @Test
    fun matchesRustGoldenCrossPlatformVector() {
        val clientEph = EphemeralKeyPair.fromSecretBytes(ByteArray(32) { 0x11 })
        val serverEph = EphemeralKeyPair.fromSecretBytes(ByteArray(32) { 0x22 })
        val clientSeed = ByteArray(32) { 0x33 }
        val serverSeed = ByteArray(32) { 0x44 }
        val clientPub = WaveLinkCrypto.ed25519PublicFromSeed(clientSeed)
        val serverPub = WaveLinkCrypto.ed25519PublicFromSeed(serverSeed)
        val clientNonce = ByteArray(32) { 0x55 }
        val serverNonce = ByteArray(32) { 0x66 }
        val sessionId = ByteArray(16) { 0x77 }

        val ssC = clientEph.diffieHellman(serverEph.publicBytes)
        val ssS = serverEph.diffieHellman(clientEph.publicBytes)
        assertArrayEquals(ssC, ssS)

        val th = WaveLinkCrypto.computeTranscriptHash(
            "android-dev-01",
            "fedora-dev-01",
            clientPub,
            serverPub,
            clientEph.publicBytes,
            serverEph.publicBytes,
            clientNonce,
            serverNonce,
            sessionId
        )
        val keys = WaveLinkCrypto.deriveSessionKeys(ssC, th)
        assertEquals("319793", keys.sasCode)
        assertEquals(
            "e57fe6452fc4cdef0a0a10a73ddbac5073a996b6c4893933fe229b7060b0f966",
            th.joinToString("") { "%02x".format(it) }
        )
        assertEquals(
            "b1e6d61045d14ff38e10df38fe88609e8b5f1894e605f9efd4baf9cff09dc196",
            keys.s2cAudioKey.joinToString("") { "%02x".format(it) }
        )

        // Ed25519 signature verification & domain separation
        val sig = WaveLinkCrypto.signTranscript(clientSeed, true, th)
        assertTrue(WaveLinkCrypto.verifyTranscriptSignature(clientPub, true, th, sig))
        assertFalse(WaveLinkCrypto.verifyTranscriptSignature(clientPub, false, th, sig))

        // Pairing HMAC verification (bit-for-bit identical to Rust wavelink-network!)
        val mac = WaveLinkCrypto.computePairingMac(keys.pairingMacKey, "482917", th)
        assertEquals(
            "94c0feb8a47a7c3c567650db22538a920e33e92e75c0c96f9edc563b8cdc4d6c",
            mac.joinToString("") { "%02x".format(it) }
        )
        assertTrue(WaveLinkCrypto.verifyPairingMac(keys.pairingMacKey, "482917", th, mac))
        assertFalse(WaveLinkCrypto.verifyPairingMac(keys.pairingMacKey, "000000", th, mac))

        // ChaCha20-Poly1305 control roundtrip & tamper detection
        val pt = """{"volume":0.85,"muted":false}""".toByteArray()
        val hdr = ControlHeader(
            msgType = MessageType.CONTROL_UPDATE,
            flags = ProtocolConstants.FLAG_ENCRYPTED,
            sessionId = sessionId,
            sequence = 1L,
            payloadLen = pt.size + ProtocolConstants.AEAD_TAG_LEN
        )
        val ct = WaveLinkCrypto.encryptControlPayload(keys.c2sControlKey, hdr, pt)
        assertArrayEquals(pt, WaveLinkCrypto.decryptControlPayload(keys.c2sControlKey, hdr, ct))
        assertThrows(CryptoException::class.java) {
            WaveLinkCrypto.decryptControlPayload(keys.c2sControlKey, hdr.copy(sequence = 2L), ct)
        }

        // ChaCha20-Poly1305 UDP audio roundtrip & bit-for-bit match against Rust ciphertext+tag!
        val opus = byteArrayOf(0xFC.toByte(), 0x10, 0x20, 0x30, 0x40)
        val ah = AudioPacketHeader(
            streamId = AudioStreamId.DESKTOP_SYSTEM_TO_ANDROID,
            payloadLen = opus.size,
            sessionToken = AudioPacketHeader.sessionTokenFromId(sessionId),
            sequence = 10,
            timestampUs = 200_000L
        )
        val dgram = WaveLinkCrypto.encryptAudioPacket(keys.s2cAudioKey, ah, 10L, opus)
        assertEquals(
            "574c41550100000577777777777777770000000a0000000000030d40507bf8169696843f87339056d3fa97d7418bb173ab",
            dgram.joinToString("") { "%02x".format(it) }
        )
        val parsed = AudioPacketHeader.fromBytes(dgram)
        assertArrayEquals(opus, WaveLinkCrypto.decryptAudioPacket(keys.s2cAudioKey, dgram, dgram.size, parsed, 10L))

        dgram[dgram.lastIndex] = (dgram.last().toInt() xor 0x01).toByte()
        assertThrows(CryptoException::class.java) {
            WaveLinkCrypto.decryptAudioPacket(keys.s2cAudioKey, dgram, dgram.size, parsed, 10L)
        }
    }

    @Test
    fun replayWindowAndLowOrderKeyProtection() {
        val kp = EphemeralKeyPair.generate()
        assertThrows(CryptoException::class.java) {
            kp.diffieHellman(ByteArray(32))
        }

        val rw = ReplayWindow()
        assertTrue(rw.isFresh(10))
        rw.markAccepted(10)
        assertFalse(rw.isFresh(10))
        assertTrue(rw.isFresh(7))
        rw.markAccepted(7)
        assertFalse(rw.isFresh(7))
        assertTrue(rw.isFresh(80))
        rw.markAccepted(80)
        assertFalse(rw.isFresh(16))
        assertTrue(rw.isFresh(17))
    }
}
