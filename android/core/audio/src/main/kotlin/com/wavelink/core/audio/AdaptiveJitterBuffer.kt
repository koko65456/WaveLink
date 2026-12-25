package com.wavelink.core.audio

import com.wavelink.core.protocol.LatencyPreset
import java.util.TreeMap
import kotlin.math.abs
import kotlin.math.ceil

data class BufferedAudioPacket(
    val sequence: Long,
    val timestampUs: Long,
    val opusPayload: ByteArray,
    val discontinuity: Boolean
)

sealed interface JitterPopResult {
    data class Packet(val opusPayload: ByteArray) : JitterPopResult
    data class RecoverWithFec(val nextPacket: ByteArray) : JitterPopResult
    data object MissingPacketPlc : JitterPopResult
    data object BufferingUnderrun : JitterPopResult
}

data class JitterStats(
    val targetMs: Int,
    val queuedFrames: Int,
    val jitterUs: Long,
    val lateDropped: Long,
    val lostPackets: Long,
    val underruns: Long
)

/**
 * Adaptive jitter buffer with out-of-order reordering, RFC 3550 jitter estimation,
 * late packet dropping, FEC/PLC loss concealment triggers, and underrun recovery.
 */
class AdaptiveJitterBuffer(
    frameDurationMs: Int,
    preset: LatencyPreset,
    customBufferMs: Int?
) {
    private val frameMs = frameDurationMs.coerceAtLeast(10)
    private var minMs: Int
    private var maxMs: Int
    private var targetMs: Int

    private val queue = TreeMap<Long, BufferedAudioPacket>()
    private var nextPlayoutSeq: Long? = null
    private var priming = true

    private var lastArrivalNs: Long? = null
    private var lastSenderTsUs: Long? = null
    private var jitterUsEst = 0.0
    private var cleanPops = 0

    private var lateDropped = 0L
    private var lostPackets = 0L
    private var underruns = 0L

    init {
        val (mn, tg, mx) = preset.bufferBoundsMs(customBufferMs)
        minMs = mn
        targetMs = tg
        maxMs = mx
    }

    @Synchronized
    fun updatePreset(preset: LatencyPreset, customBufferMs: Int?) {
        val (mn, tg, mx) = preset.bufferBoundsMs(customBufferMs)
        minMs = mn
        maxMs = mx
        targetMs = tg.coerceIn(mn, mx)
    }

    @Synchronized
    fun reset() {
        queue.clear()
        nextPlayoutSeq = null
        priming = true
        lastArrivalNs = null
        lastSenderTsUs = null
        cleanPops = 0
    }

    @Synchronized
    fun push(packet: BufferedAudioPacket, arrivalNs: Long = System.nanoTime()): Boolean {
        if (packet.discontinuity) reset()

        val prevArr = lastArrivalNs
        val prevTs = lastSenderTsUs
        if (prevArr != null && prevTs != null) {
            val arrivalDeltaUs = (arrivalNs - prevArr) / 1000L
            val senderDeltaUs = packet.timestampUs - prevTs
            val diff = abs(arrivalDeltaUs - senderDeltaUs).toDouble()
            jitterUsEst += (diff - jitterUsEst) / 16.0
        }
        lastArrivalNs = arrivalNs
        lastSenderTsUs = packet.timestampUs

        val desiredFromJitter = ceil((jitterUsEst / 1000.0) * 3.0).toInt()
        if (desiredFromJitter > targetMs) {
            targetMs = desiredFromJitter.coerceAtMost(maxMs)
            cleanPops = 0
        }

        val cursor = nextPlayoutSeq
        if (cursor != null && packet.sequence < cursor) {
            lateDropped++
            return false
        }

        queue[packet.sequence] = packet

        val maxFrames = (maxMs / frameMs).coerceAtLeast(4) + 2
        while (queue.size > maxFrames) {
            val oldest = queue.firstKey()
            queue.remove(oldest)
            val c = nextPlayoutSeq
            if (c != null && oldest >= c) {
                nextPlayoutSeq = oldest + 1L
            }
        }
        return true
    }

    @Synchronized
    fun pop(): JitterPopResult {
        val targetFrames = (targetMs / frameMs).coerceAtLeast(1)
        if (priming) {
            if (queue.size < targetFrames) return JitterPopResult.BufferingUnderrun
            priming = false
            if (nextPlayoutSeq == null) {
                nextPlayoutSeq = queue.firstKey()
            }
        }

        val seq = nextPlayoutSeq ?: run {
            priming = true
            underruns++
            return JitterPopResult.BufferingUnderrun
        }

        val pkt = queue.remove(seq)
        if (pkt != null) {
            nextPlayoutSeq = seq + 1L
            cleanPops++
            if (cleanPops >= 250 && targetMs > minMs) {
                val floorMs = ceil((jitterUsEst / 1000.0) * 2.5).toInt().coerceAtLeast(minMs)
                if (targetMs > floorMs) {
                    targetMs = (targetMs - frameMs).coerceAtLeast(floorMs)
                }
                cleanPops = 0
            }
            return JitterPopResult.Packet(pkt.opusPayload)
        }

        if (queue.isEmpty()) {
            underruns++
            priming = true
            cleanPops = 0
            targetMs = (targetMs + frameMs).coerceAtMost(maxMs)
            return JitterPopResult.BufferingUnderrun
        }

        lostPackets++
        nextPlayoutSeq = seq + 1L
        cleanPops = 0
        val nextPkt = queue[seq + 1L]
        return if (nextPkt != null) {
            JitterPopResult.RecoverWithFec(nextPkt.opusPayload)
        } else {
            JitterPopResult.MissingPacketPlc
        }
    }

    @Synchronized
    fun stats(): JitterStats = JitterStats(
        targetMs = targetMs,
        queuedFrames = queue.size,
        jitterUs = jitterUsEst.toLong(),
        lateDropped = lateDropped,
        lostPackets = lostPackets,
        underruns = underruns
    )
}
