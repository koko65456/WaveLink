package com.wavelink.core.network

import com.wavelink.core.protocol.AudioPacketHeader
import com.wavelink.core.protocol.AudioStreamId
import com.wavelink.core.protocol.ProtocolConstants
import com.wavelink.core.security.ReplayWindow
import com.wavelink.core.security.WaveLinkCrypto
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

data class DecryptedAudioPacket(
    val streamId: AudioStreamId,
    val flags: Int,
    val sequence: Int,
    val extendedSequence: Long,
    val timestampUs: Long,
    val opusPayload: ByteArray
)

/**
 * ChaCha20-Poly1305 encrypted UDP audio transport with 64-packet per-stream replay protection.
 */
class UdpAudioTransport(
    sessionId: ByteArray,
    private val sendKey: ByteArray,
    private val recvKey: ByteArray
) {
    private val socket = DatagramSocket(0).apply {
        receiveBufferSize = 256 * 1024
        sendBufferSize = 256 * 1024
    }
    private val sessionToken = AudioPacketHeader.sessionTokenFromId(sessionId)
    private val sendSequences = ConcurrentHashMap<AudioStreamId, AtomicLong>()
    private val replayWindows = ConcurrentHashMap<AudioStreamId, ReplayWindow>()

    val packetsSent = AtomicLong(0)
    val bytesSent = AtomicLong(0)
    val packetsReceived = AtomicLong(0)
    val bytesReceived = AtomicLong(0)
    val packetsRejectedAuth = AtomicLong(0)
    val packetsRejectedReplay = AtomicLong(0)
    val packetsRejectedMalformed = AtomicLong(0)

    val localPort: Int get() = socket.localPort

    fun sendAudio(
        remoteHost: InetAddress,
        remotePort: Int,
        streamId: AudioStreamId,
        flags: Int,
        timestampUs: Long,
        opusPayload: ByteArray
    ): Int {
        require(opusPayload.size <= ProtocolConstants.MAX_AUDIO_PAYLOAD_LEN) {
            "Opus frame exceeds MAX_AUDIO_PAYLOAD_LEN"
        }
        val extSeq = sendSequences.getOrPut(streamId) { AtomicLong(0) }.incrementAndGet()
        val wireSeq = extSeq.toInt()
        val hdr = AudioPacketHeader(
            streamId = streamId,
            flags = flags,
            payloadLen = opusPayload.size,
            sessionToken = sessionToken,
            sequence = wireSeq,
            timestampUs = timestampUs
        )
        val datagram = WaveLinkCrypto.encryptAudioPacket(sendKey, hdr, extSeq, opusPayload)
        socket.send(DatagramPacket(datagram, datagram.size, remoteHost, remotePort))
        packetsSent.incrementAndGet()
        bytesSent.addAndGet(datagram.size.toLong())
        return wireSeq
    }

    /**
     * Blocks until a valid, authenticated, non-replayed audio packet arrives (or socket is closed).
     */
    fun receiveAudio(): DecryptedAudioPacket {
        val buf = ByteArray(ProtocolConstants.AUDIO_HEADER_LEN + ProtocolConstants.MAX_AUDIO_PAYLOAD_LEN + ProtocolConstants.AEAD_TAG_LEN + 64)
        val packet = DatagramPacket(buf, buf.size)
        while (true) {
            socket.receive(packet)
            val hdr = runCatching { AudioPacketHeader.fromBytes(packet.data, packet.length) }.getOrElse {
                packetsRejectedMalformed.incrementAndGet()
                continue
            }
            if (hdr.sessionToken != sessionToken) {
                packetsRejectedAuth.incrementAndGet()
                continue
            }
            val rw = replayWindows.getOrPut(hdr.streamId) { ReplayWindow() }
            val extSeq = synchronized(rw) {
                val seq = rw.expandSeq(hdr.sequence)
                if (!rw.isFresh(seq)) {
                    packetsRejectedReplay.incrementAndGet()
                    return@synchronized -1L
                }
                seq
            }
            if (extSeq < 0L) continue

            val opus = runCatching {
                WaveLinkCrypto.decryptAudioPacket(recvKey, packet.data, packet.length, hdr, extSeq)
            }.getOrElse {
                packetsRejectedAuth.incrementAndGet()
                continue
            }

            synchronized(rw) { rw.markAccepted(extSeq) }
            packetsReceived.incrementAndGet()
            bytesReceived.addAndGet(packet.length.toLong())

            return DecryptedAudioPacket(
                streamId = hdr.streamId,
                flags = hdr.flags,
                sequence = hdr.sequence,
                extendedSequence = extSeq,
                timestampUs = hdr.timestampUs,
                opusPayload = opus
            )
        }
    }

    fun close() {
        runCatching { socket.close() }
    }
}
