package com.wavelink.core.audio

import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.LatencyPreset
import com.wavelink.core.protocol.ProtocolConstants
import io.github.jaredmdobson.concentus.OpusApplication
import io.github.jaredmdobson.concentus.OpusDecoder
import io.github.jaredmdobson.concentus.OpusEncoder
import io.github.jaredmdobson.concentus.OpusSignal
import kotlin.math.floor
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Lightweight zero-latency PCM16 DSP helpers: volume/gain/mute, RMS level, clipping, and 44.1 <-> 48 kHz resampling.
 */
object PcmDsp {
    data class ProcessResult(val rms: Float, val clipped: Boolean)

    fun applyGainAndMeter(
        pcm: ShortArray,
        volume: Float,
        gainDb: Float,
        muted: Boolean
    ): ProcessResult {
        if (pcm.isEmpty()) return ProcessResult(0f, false)
        if (muted || volume <= 0f) {
            pcm.fill(0)
            return ProcessResult(0f, false)
        }
        val dbLin = 10.0.pow(gainDb.coerceIn(-12f, 12f) / 20.0).toFloat()
        val mult = volume.coerceIn(0f, 2f) * dbLin

        var sumSq = 0.0
        var clipped = false
        for (i in pcm.indices) {
            val scaled = pcm[i] * mult
            val clamped = when {
                scaled > 32767f -> {
                    clipped = true
                    32767
                }
                scaled < -32768f -> {
                    clipped = true
                    -32768
                }
                else -> scaled.roundToInt()
            }
            pcm[i] = clamped.toShort()
            val norm = clamped / 32768.0
            sumSq += norm * norm
        }
        val rms = sqrt(sumSq / pcm.size).toFloat().coerceIn(0f, 1f)
        return ProcessResult(rms, clipped)
    }

    fun resampleInterleavedPcm16(
        input: ShortArray,
        channels: Int,
        inRate: Int,
        outRate: Int,
        outFrames: Int
    ): ShortArray {
        if (inRate == outRate || channels <= 0) return input
        val inFrames = input.size / channels
        if (inFrames == 0 || outFrames == 0) return ShortArray(outFrames * channels)

        val out = ShortArray(outFrames * channels)
        val ratio = inFrames.toDouble() / outFrames.toDouble()
        for (f in 0 until outFrames) {
            val srcPos = f * ratio
            val idx0 = min(floor(srcPos).toInt(), inFrames - 1)
            val idx1 = min(idx0 + 1, inFrames - 1)
            val frac = (srcPos - idx0).toFloat()
            for (ch in 0 until channels) {
                val s0 = input[idx0 * channels + ch].toFloat()
                val s1 = input[idx1 * channels + ch].toFloat()
                out[f * channels + ch] = (s0 + (s1 - s0) * frac).roundToInt()
                    .coerceIn(-32768, 32767).toShort()
            }
        }
        return out
    }
}

/**
 * Real RFC 6716 Opus encoder (Concentus) supporting 16/24/44.1/48 kHz, Mono/Stereo, 32-256 kbps, FEC, and live bitrate updates.
 */
class WaveLinkOpusEncoder(
    val config: AudioConfig,
    voiceOptimized: Boolean
) {
    private val encoder: OpusEncoder

    init {
        config.validate()
        val app = when {
            voiceOptimized -> OpusApplication.OPUS_APPLICATION_VOIP
            config.preset == LatencyPreset.LOW_LATENCY -> OpusApplication.OPUS_APPLICATION_RESTRICTED_LOWDELAY
            else -> OpusApplication.OPUS_APPLICATION_AUDIO
        }
        encoder = OpusEncoder(config.opusSampleRate(), config.channels, app).apply {
            bitrate = config.bitrateBps
            useVBR = true
            useInbandFEC = true
            packetLossPercent = 5
            signalType = if (voiceOptimized) OpusSignal.OPUS_SIGNAL_VOICE else OpusSignal.OPUS_SIGNAL_MUSIC
        }
    }

    fun setBitrate(bitrateBps: Int) {
        encoder.bitrate = bitrateBps.coerceIn(16000, 510000)
    }

    fun encode(pcmInterleaved: ShortArray): ByteArray {
        val ch = config.channels
        val expected = config.pcmFrameSamplesPerChannel() * ch
        require(pcmInterleaved.size == expected) {
            "Expected $expected PCM16 samples, got ${pcmInterleaved.size}"
        }
        val opusFrames = config.opusFrameSamplesPerChannel()
        val source = if (config.sampleRate != config.opusSampleRate()) {
            PcmDsp.resampleInterleavedPcm16(pcmInterleaved, ch, config.sampleRate, config.opusSampleRate(), opusFrames)
        } else {
            pcmInterleaved
        }
        val outBuf = ByteArray(ProtocolConstants.MAX_AUDIO_PAYLOAD_LEN)
        val written = encoder.encode(source, 0, opusFrames, outBuf, 0, outBuf.size)
        require(written >= 0) { "Opus encode error: $written" }
        return outBuf.copyOf(written)
    }
}

/**
 * Real RFC 6716 Opus decoder (Concentus) with in-band FEC and native Packet Loss Concealment (PLC).
 */
class WaveLinkOpusDecoder(val config: AudioConfig) {
    private val decoder: OpusDecoder

    init {
        config.validate()
        decoder = OpusDecoder(config.opusSampleRate(), config.channels)
    }

    fun decode(opusPacket: ByteArray, decodeFec: Boolean = false): ShortArray {
        val ch = config.channels
        val opusFrames = config.opusFrameSamplesPerChannel()
        val pcm = ShortArray(opusFrames * ch)
        val decoded = decoder.decode(opusPacket, 0, opusPacket.size, pcm, 0, opusFrames, decodeFec)
        require(decoded >= 0) { "Opus decode error: $decoded" }
        val slice = if (decoded * ch == pcm.size) pcm else pcm.copyOf(decoded * ch)
        return if (config.sampleRate != config.opusSampleRate()) {
            PcmDsp.resampleInterleavedPcm16(
                slice,
                ch,
                config.opusSampleRate(),
                config.sampleRate,
                config.pcmFrameSamplesPerChannel()
            )
        } else {
            slice
        }
    }

    /**
     * Generates concealed audio for a missing frame using Opus PLC.
     */
    fun decodePlc(): ShortArray {
        val ch = config.channels
        val opusFrames = config.opusFrameSamplesPerChannel()
        val pcm = ShortArray(opusFrames * ch)
        val decoded = decoder.decode(null, 0, 0, pcm, 0, opusFrames, false)
        require(decoded >= 0) { "Opus PLC error: $decoded" }
        val slice = if (decoded * ch == pcm.size) pcm else pcm.copyOf(decoded * ch)
        return if (config.sampleRate != config.opusSampleRate()) {
            PcmDsp.resampleInterleavedPcm16(
                slice,
                ch,
                config.opusSampleRate(),
                config.sampleRate,
                config.pcmFrameSamplesPerChannel()
            )
        } else {
            slice
        }
    }
}
