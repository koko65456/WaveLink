package com.wavelink.core.audio

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.os.Process
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.AudioStreamId
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

enum class AndroidAudioEngineState { IDLE, STARTING, STREAMING, PAUSED, ERROR }

data class AndroidAudioMetricsSnapshot(
    val engineState: AndroidAudioEngineState = AndroidAudioEngineState.IDLE,
    val latencyMs: Float = 0f,
    val jitterMs: Float = 0f,
    val packetLossPercent: Float = 0f,
    val currentBitrateBps: Int = 0,
    val bufferSizeMs: Int = 0,
    val audioUnderruns: Long = 0,
    val clippingEvents: Long = 0,
    val packetsSent: Long = 0,
    val packetsReceived: Long = 0,
    val packetsLost: Long = 0,
    val plcFrames: Long = 0,
    val outputLevelRms: Float = 0f,
    val inputLevelRms: Float = 0f,
    val uptimeSecs: Long = 0
)

class AndroidAudioMetrics {
    @Volatile var state: AndroidAudioEngineState = AndroidAudioEngineState.IDLE
    @Volatile private var startedAtMs: Long = 0L
    private val latencyUs = AtomicLong(0)
    private val jitterUs = AtomicLong(0)
    private val bitrateBps = AtomicInteger(0)
    private val bufferMs = AtomicInteger(0)
    private val underruns = AtomicLong(0)
    private val clipping = AtomicLong(0)
    private val pktsSent = AtomicLong(0)
    private val pktsRecv = AtomicLong(0)
    private val pktsLost = AtomicLong(0)
    private val plcFrames = AtomicLong(0)
    private val outRmsE4 = AtomicInteger(0)
    private val inRmsE4 = AtomicInteger(0)

    fun reset() {
        startedAtMs = System.currentTimeMillis()
        latencyUs.set(0)
        jitterUs.set(0)
        bitrateBps.set(0)
        bufferMs.set(0)
        underruns.set(0)
        clipping.set(0)
        pktsSent.set(0)
        pktsRecv.set(0)
        pktsLost.set(0)
        plcFrames.set(0)
        outRmsE4.set(0)
        inRmsE4.set(0)
    }

    fun recordRttUs(rttUs: Long) = latencyUs.set(rttUs / 2L)
    fun recordJitterUs(us: Long) = jitterUs.set(us)
    fun recordBitrateBps(bps: Int) = bitrateBps.set(bps)
    fun recordBufferMs(ms: Int) = bufferMs.set(ms)
    fun incUnderrun() = underruns.incrementAndGet()
    fun incClipping() = clipping.incrementAndGet()
    fun incPacketsSent() = pktsSent.incrementAndGet()
    fun incPacketsReceived() = pktsRecv.incrementAndGet()
    fun incPacketsLost() = pktsLost.incrementAndGet()
    fun incPlcFrame() = plcFrames.incrementAndGet()
    fun setOutputRms(rms: Float) = outRmsE4.set((rms.coerceIn(0f, 1f) * 10_000f).toInt())
    fun setInputRms(rms: Float) = inRmsE4.set((rms.coerceIn(0f, 1f) * 10_000f).toInt())

    fun snapshot(): AndroidAudioMetricsSnapshot {
        val rx = pktsRecv.get()
        val lost = pktsLost.get()
        val total = rx + lost
        val lossPct = if (total > 0) (lost.toFloat() / total.toFloat()) * 100f else 0f
        val uptime = if (state == AndroidAudioEngineState.IDLE || startedAtMs == 0L) {
            0L
        } else {
            (System.currentTimeMillis() - startedAtMs) / 1000L
        }
        return AndroidAudioMetricsSnapshot(
            engineState = state,
            latencyMs = latencyUs.get() / 1000f,
            jitterMs = jitterUs.get() / 1000f,
            packetLossPercent = lossPct,
            currentBitrateBps = bitrateBps.get(),
            bufferSizeMs = bufferMs.get(),
            audioUnderruns = underruns.get(),
            clippingEvents = clipping.get(),
            packetsSent = pktsSent.get(),
            packetsReceived = rx,
            packetsLost = lost,
            plcFrames = plcFrames.get(),
            outputLevelRms = outRmsE4.get() / 10_000f,
            inputLevelRms = inRmsE4.get() / 10_000f,
            uptimeSecs = uptime
        )
    }
}

/**
 * Low-latency Android AudioTrack playback pipeline driven by AdaptiveJitterBuffer + Concentus Opus Decoder.
 */
class AndroidAudioPlayer(
    private val config: AudioConfig,
    private val metrics: AndroidAudioMetrics
) {
    private val jitterBuffer = AdaptiveJitterBuffer(config.frameDurationMs, config.preset, config.customBufferMs)
    private val running = AtomicBoolean(false)
    @Volatile var volume: Float = 1.0f
    @Volatile var gainDb: Float = 0.0f
    @Volatile var muted: Boolean = false

    private var thread: Thread? = null
    private var audioTrack: AudioTrack? = null

    fun start() {
        if (!running.compareAndSet(false, true)) return
        config.validate()

        val channelMask = if (config.channels == 2) AudioFormat.CHANNEL_OUT_STEREO else AudioFormat.CHANNEL_OUT_MONO
        val minBuf = AudioTrack.getMinBufferSize(config.sampleRate, channelMask, AudioFormat.ENCODING_PCM_16BIT)
        val frameBytes = config.pcmFrameSamplesPerChannel() * config.channels * 2
        val targetBufBytes = (minBuf).coerceAtLeast(frameBytes * 3)

        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build()
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(config.sampleRate)
                    .setChannelMask(channelMask)
                    .build()
            )
            .setBufferSizeInBytes(targetBufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()
        audioTrack = track
        track.play()

        val decoder = WaveLinkOpusDecoder(config)
        val silence = ShortArray(config.pcmFrameSamplesPerChannel() * config.channels)
        val frameNs = config.frameDurationMs * 1_000_000L

        thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            var nextTickNs = System.nanoTime()
            var lastUnderrunCount = track.underrunCount

            while (running.get()) {
                nextTickNs += frameNs
                val waitNs = nextTickNs - System.nanoTime()
                if (waitNs > 1_000_000L) {
                    runCatching { Thread.sleep(waitNs / 1_000_000L, (waitNs % 1_000_000L).toInt()) }
                } else if (waitNs < -frameNs * 4) {
                    nextTickNs = System.nanoTime()
                }

                val currentUnderruns = track.underrunCount
                if (currentUnderruns > lastUnderrunCount) {
                    repeat(currentUnderruns - lastUnderrunCount) { metrics.incUnderrun() }
                    lastUnderrunCount = currentUnderruns
                }

                val pop = jitterBuffer.pop()
                val stats = jitterBuffer.stats()
                metrics.recordBufferMs(stats.targetMs)
                metrics.recordJitterUs(stats.jitterUs)

                val pcm: ShortArray = when (pop) {
                    is JitterPopResult.Packet -> runCatching { decoder.decode(pop.opusPayload, false) }
                        .getOrElse { silence.copyOf() }
                    is JitterPopResult.RecoverWithFec -> {
                        metrics.incPacketsLost()
                        runCatching { decoder.decode(pop.nextPacket, true) }
                            .getOrElse {
                                metrics.incPlcFrame()
                                runCatching { decoder.decodePlc() }.getOrElse { silence.copyOf() }
                            }
                    }
                    JitterPopResult.MissingPacketPlc -> {
                        metrics.incPacketsLost()
                        metrics.incPlcFrame()
                        runCatching { decoder.decodePlc() }.getOrElse { silence.copyOf() }
                    }
                    JitterPopResult.BufferingUnderrun -> silence.copyOf()
                }

                val dsp = PcmDsp.applyGainAndMeter(pcm, volume, gainDb, muted)
                metrics.setOutputRms(dsp.rms)
                if (dsp.clipped) metrics.incClipping()

                track.write(pcm, 0, pcm.size, AudioTrack.WRITE_BLOCKING)
            }
        }, "wavelink-android-playout").apply { start() }
    }

    fun pushPacket(packet: BufferedAudioPacket) {
        metrics.incPacketsReceived()
        jitterBuffer.push(packet)
    }

    fun stop() {
        running.set(false)
        runCatching { thread?.join(500) }
        thread = null
        runCatching {
            audioTrack?.pause()
            audioTrack?.flush()
            audioTrack?.release()
        }
        audioTrack = null
        metrics.setOutputRms(0f)
    }
}

/**
 * Real Android audio capture using AudioRecord:
 * - Mode B / Mode E: Microphone capture (`MediaRecorder.AudioSource.VOICE_COMMUNICATION`)
 * - Mode C: System playback capture via `MediaProjection` + `AudioPlaybackCaptureConfiguration`
 *   (strictly respects Android DRM / ALLOW_CAPTURE_BY_NONE restrictions).
 */
class AndroidAudioCapturer(
    private val config: AudioConfig,
    private val streamId: AudioStreamId,
    private val metrics: AndroidAudioMetrics,
    private val mediaProjection: MediaProjection? = null,
    private val onEncodedPacket: (AudioStreamId, Long, ByteArray) -> Unit
) {
    private val running = AtomicBoolean(false)
    @Volatile var volume: Float = 1.0f
    @Volatile var gainDb: Float = 0.0f
    @Volatile var muted: Boolean = false

    private var thread: Thread? = null
    private var audioRecord: AudioRecord? = null

    @SuppressLint("MissingPermission")
    fun start() {
        if (!running.compareAndSet(false, true)) return
        config.validate()

        val channelMask = if (config.channels == 2) AudioFormat.CHANNEL_IN_STEREO else AudioFormat.CHANNEL_IN_MONO
        val minBuf = AudioRecord.getMinBufferSize(config.sampleRate, channelMask, AudioFormat.ENCODING_PCM_16BIT)
        val frameShorts = config.pcmFrameSamplesPerChannel() * config.channels
        val bufBytes = minBuf.coerceAtLeast(frameShorts * 2 * 4)

        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(config.sampleRate)
            .setChannelMask(channelMask)
            .build()

        val builder = AudioRecord.Builder()
            .setAudioFormat(format)
            .setBufferSizeInBytes(bufBytes)

        if (mediaProjection != null) {
            val captureCfg = AudioPlaybackCaptureConfiguration.Builder(mediaProjection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()
            builder.setAudioPlaybackCaptureConfig(captureCfg)
        } else {
            builder.setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
        }

        val record = builder.build()
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            running.set(false)
            throw IllegalStateException("Android AudioRecord failed to initialize (check microphone or MediaProjection permission)")
        }
        audioRecord = record
        record.startRecording()

        val encoder = WaveLinkOpusEncoder(config, voiceOptimized = mediaProjection == null)
        val frameUs = config.frameDurationMs * 1000L

        thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            val pcm = ShortArray(frameShorts)
            var tsUs = 0L
            var winBytes = 0L
            var winStartMs = System.currentTimeMillis()

            while (running.get()) {
                var filled = 0
                while (filled < frameShorts && running.get()) {
                    val read = record.read(pcm, filled, frameShorts - filled, AudioRecord.READ_BLOCKING)
                    if (read <= 0) break
                    filled += read
                }
                if (filled < frameShorts || !running.get()) continue

                val dsp = PcmDsp.applyGainAndMeter(pcm, volume, gainDb, muted)
                metrics.setInputRms(dsp.rms)
                if (dsp.clipped) metrics.incClipping()

                val opus = runCatching { encoder.encode(pcm) }.getOrNull() ?: continue
                winBytes += opus.size
                val elapsedMs = System.currentTimeMillis() - winStartMs
                if (elapsedMs >= 1000L) {
                    val bps = ((winBytes * 8_000L) / elapsedMs).toInt()
                    metrics.recordBitrateBps(bps)
                    winBytes = 0L
                    winStartMs = System.currentTimeMillis()
                }
                metrics.incPacketsSent()
                onEncodedPacket(streamId, tsUs, opus)
                tsUs += frameUs
            }
        }, "wavelink-android-capture").apply { start() }
    }

    fun stop() {
        running.set(false)
        runCatching { audioRecord?.stop() }
        runCatching { thread?.join(500) }
        thread = null
        runCatching { audioRecord?.release() }
        audioRecord = null
        metrics.setInputRms(0f)
    }
}
