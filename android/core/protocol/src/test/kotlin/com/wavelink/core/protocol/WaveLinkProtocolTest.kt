package com.wavelink.core.protocol

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class WaveLinkProtocolTest {

    @Test
    fun controlHeaderMatchesRustGoldenBytes() {
        val sessionId = byteArrayOf(
            0x01, 0x23, 0x45, 0x67, 0x89.toByte(), 0xAB.toByte(), 0xCD.toByte(), 0xEF.toByte(),
            0x10, 0x32, 0x54, 0x76, 0x98.toByte(), 0xBA.toByte(), 0xDC.toByte(), 0xFE.toByte()
        )
        val hdr = ControlHeader(
            msgType = MessageType.PING,
            flags = ProtocolConstants.FLAG_ENCRYPTED,
            sessionId = sessionId,
            sequence = 7L,
            payloadLen = 40
        )
        val encoded = hdr.toBytes()
        assertEquals(36, encoded.size)
        assertArrayEquals("WLNK".toByteArray(), encoded.copyOfRange(0, 4))
        assertEquals(1, encoded[4].toInt())
        assertEquals(0x31, encoded[5].toInt())

        val decoded = ControlHeader.fromBytes(encoded)
        assertEquals(hdr.msgType, decoded.msgType)
        assertEquals(hdr.flags, decoded.flags)
        assertArrayEquals(hdr.sessionId, decoded.sessionId)
        assertEquals(hdr.sequence, decoded.sequence)
        assertEquals(hdr.payloadLen, decoded.payloadLen)
    }

    @Test
    fun rejectsMalformedDiscoveryAndAudioHeaders() {
        assertThrows(ProtocolException::class.java) {
            DiscoveryFrame.decode("BAD_MAGIC_BYTES_12345678".toByteArray())
        }
        assertThrows(ProtocolException::class.java) {
            AudioConfig(sampleRate = 32000).validate()
        }
    }
}
