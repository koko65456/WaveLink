package com.wavelink.core.audio

import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.LatencyPreset
import com.wavelink.core.protocol.ProtocolConstants
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.sin

class OpusAndJitterBufferTest {

    @Test
    fun concentusOpusRoundtripAcrossAllFormatsAndPlc() {
        for (sr in ProtocolConstants.SUPPORTED_SAMPLE_RATES) {
            for (ch in ProtocolConstants.SUPPORTED_CHANNELS) {
                val cfg = AudioConfig(sampleRate = sr, channels = ch, bitrateBps = 128000, frameDurationMs = 20)
                val enc = WaveLinkOpusEncoder(cfg, voiceOptimized = false)
                val dec = WaveLinkOpusDecoder(cfg)

                val frames = cfg.pcmFrameSamplesPerChannel()
                val pcm = ShortArray(frames * ch)
                for (i in 0 until frames) {
                    val sample = (sin(2.0 * PI * 440.0 * i / sr) * 16000.0).toInt().toShort()
                    for (c in 0 until ch) {
                        pcm[i * ch + c] = sample
                    }
                }
                val pkt1 = enc.encode(pcm)
                assertTrue(pkt1.isNotEmpty())
                assertEquals(pcm.size, dec.decode(pkt1).size)

                val pkt2 = enc.encode(pcm)
                val out2 = dec.decode(pkt2)
                val energy = out2.sumOf { (it.toDouble() / 32768.0).let { n -> n * n } }
                assertTrue("Decoded energy too low for ${sr}Hz/${ch}ch", energy > 0.1)

                val plc = dec.decodePlc()
                assertEquals(pcm.size, plc.size)
            }
        }
    }

    @Test
    fun adaptiveJitterBufferReordersRecoversAndHandlesUnderruns() {
        val jb = AdaptiveJitterBuffer(20, LatencyPreset.BALANCED, null)
        val t0 = 1_000_000_000L
        assertTrue(jb.push(BufferedAudioPacket(1, 20_000, byteArrayOf(1), false), t0))
        assertEquals(JitterPopResult.BufferingUnderrun, jb.pop())

        assertTrue(jb.push(BufferedAudioPacket(3, 60_000, byteArrayOf(3), false), t0 + 20_000_000L))
        assertTrue(jb.push(BufferedAudioPacket(2, 40_000, byteArrayOf(2), false), t0 + 25_000_000L))

        assertEquals(1, (jb.pop() as JitterPopResult.Packet).opusPayload[0].toInt())
        assertEquals(2, (jb.pop() as JitterPopResult.Packet).opusPayload[0].toInt())
        assertEquals(3, (jb.pop() as JitterPopResult.Packet).opusPayload[0].toInt())

        // Late packet dropped
        assertFalse(jb.push(BufferedAudioPacket(1, 20_000, byteArrayOf(1), false), t0 + 60_000_000L))
        assertEquals(1L, jb.stats().lateDropped)

        // Missing seq 4 with seq 5 present triggers FEC
        assertTrue(jb.push(BufferedAudioPacket(5, 100_000, byteArrayOf(5), false), t0 + 80_000_000L))
        assertTrue(jb.pop() is JitterPopResult.RecoverWithFec)
        assertEquals(5, (jb.pop() as JitterPopResult.Packet).opusPayload[0].toInt())

        // Underrun expands target buffer
        assertEquals(JitterPopResult.BufferingUnderrun, jb.pop())
        assertEquals(1L, jb.stats().underruns)
        assertTrue(jb.stats().targetMs >= 60)
    }
}
