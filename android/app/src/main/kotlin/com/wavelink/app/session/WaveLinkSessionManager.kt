package com.wavelink.app.session

import android.content.Context
import android.media.projection.MediaProjection
import com.wavelink.app.service.WaveLinkStreamingService
import com.wavelink.core.audio.AndroidAudioCapturer
import com.wavelink.core.audio.AndroidAudioEngineState
import com.wavelink.core.audio.AndroidAudioMetrics
import com.wavelink.core.audio.AndroidAudioMetricsSnapshot
import com.wavelink.core.audio.AndroidAudioPlayer
import com.wavelink.core.audio.BufferedAudioPacket
import com.wavelink.core.discovery.DiscoveredDevice
import com.wavelink.core.network.UdpAudioTransport
import com.wavelink.core.network.WaveLinkControlConnection
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.AudioConfigAckPayload
import com.wavelink.core.protocol.AudioConfigPayload
import com.wavelink.core.protocol.AudioStreamId
import com.wavelink.core.protocol.ControlUpdatePayload
import com.wavelink.core.protocol.MessageType
import com.wavelink.core.protocol.PairRequestPayload
import com.wavelink.core.protocol.PingPayload
import com.wavelink.core.protocol.PongPayload
import com.wavelink.core.protocol.ProtocolConstants
import com.wavelink.core.protocol.SessionStartAckPayload
import com.wavelink.core.protocol.StreamMode
import com.wavelink.core.security.AndroidIdentityStore
import com.wavelink.core.storage.TrustedDeviceDao
import com.wavelink.core.storage.WaveLinkPreferencesRepository
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import java.net.InetAddress
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import javax.inject.Inject
import javax.inject.Singleton

enum class ConnectionPhase { DISCONNECTED, CONNECTING, PAIRING, CONNECTED, STREAMING, RECONNECTING }

data class ActiveAndroidSessionState(
    val phase: ConnectionPhase = ConnectionPhase.DISCONNECTED,
    val peerDevice: DiscoveredDevice? = null,
    val mode: StreamMode = StreamMode.DESKTOP_TO_ANDROID,
    val audioConfig: AudioConfig = AudioConfig(),
    val volume: Float = 1.0f,
    val gainDb: Float = 0.0f,
    val muted: Boolean = false,
    val micMuted: Boolean = false,
    val paused: Boolean = false,
    val errorMessage: String? = null
)

data class PendingAndroidPairing(
    val peerName: String,
    val sasCode: String,
    val expiresInSecs: Long
)

/**
 * Coordinates the live encrypted TCP control connection, UDP audio transport,
 * Android AudioTrack/AudioRecord/MediaProjection audio pipelines, foreground service, and real metrics.
 */
@Singleton
class WaveLinkSessionManager @Inject constructor(
    @ApplicationContext private val context: Context,
    private val identityStore: AndroidIdentityStore,
    private val trustedDeviceDao: TrustedDeviceDao,
    private val preferencesRepository: WaveLinkPreferencesRepository
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val json = Json { ignoreUnknownKeys = true }

    private val metrics = AndroidAudioMetrics()
    private val _sessionState = MutableStateFlow(ActiveAndroidSessionState())
    val sessionState: StateFlow<ActiveAndroidSessionState> = _sessionState.asStateFlow()

    private val _metricsState = MutableStateFlow(AndroidAudioMetricsSnapshot())
    val metricsState: StateFlow<AndroidAudioMetricsSnapshot> = _metricsState.asStateFlow()

    private val _pendingPairing = MutableStateFlow<PendingAndroidPairing?>(null)
    val pendingPairing: StateFlow<PendingAndroidPairing?> = _pendingPairing.asStateFlow()

    private var pairingDeferred: CompletableDeferred<String?>? = null
    private var controlConn: WaveLinkControlConnection? = null
    private var udpTransport: UdpAudioTransport? = null
    private var audioPlayer: AndroidAudioPlayer? = null
    private var audioCapturer: AndroidAudioCapturer? = null
    private var mediaProjection: MediaProjection? = null

    private var controlLoopJob: Job? = null
    private var pingLoopJob: Job? = null
    private var udpRecvJob: Job? = null
    private var metricsTickerJob: Job? = null

    private val pendingPings = ConcurrentHashMap<Long, Long>()
    private var lastServerUdpPort: Int = 0
    private var lastConnectedDevice: DiscoveredDevice? = null

    init {
        metricsTickerJob = scope.launch {
            while (isActive) {
                _metricsState.value = metrics.snapshot()
                delay(500L)
            }
        }
    }

    fun connect(device: DiscoveredDevice) {
        scope.launch {
            disconnectInternal(clearError = true)
            val settings = preferencesRepository.settingsFlow.first()
            lastConnectedDevice = device
            _sessionState.value = _sessionState.value.copy(
                phase = ConnectionPhase.CONNECTING,
                peerDevice = device,
                mode = settings.preferredMode,
                audioConfig = settings.audioConfig,
                errorMessage = null
            )

            try {
                val identity = identityStore.loadOrCreate()
                val conn = WaveLinkControlConnection.connectAndAuthenticate(
                    host = device.address,
                    port = device.controlPort,
                    identity = identity,
                    trustedDeviceDao = trustedDeviceDao,
                    onPairingCodeRequired = { pairReq: PairRequestPayload ->
                        _sessionState.value = _sessionState.value.copy(phase = ConnectionPhase.PAIRING)
                        val deferred = CompletableDeferred<String?>()
                        pairingDeferred = deferred
                        _pendingPairing.value = PendingAndroidPairing(
                            peerName = pairReq.peerName,
                            sasCode = pairReq.sasCode,
                            expiresInSecs = pairReq.expiresInSecs
                        )
                        try {
                            deferred.await()
                        } finally {
                            _pendingPairing.value = null
                            pairingDeferred = null
                        }
                    }
                )
                controlConn = conn
                _sessionState.value = _sessionState.value.copy(
                    phase = ConnectionPhase.CONNECTED,
                    peerDevice = device.copy(deviceName = conn.peer.deviceName),
                    errorMessage = null
                )
                startControlAndPingLoops(conn)

                // Immediately begin Mode A (Desktop -> Android) if preferred and no extra runtime consent needed
                if (settings.preferredMode == StreamMode.DESKTOP_TO_ANDROID ||
                    settings.preferredMode == StreamMode.DESKTOP_MIC_TO_ANDROID
                ) {
                    startStreaming(settings.preferredMode, settings.audioConfig, null)
                }
            } catch (e: Exception) {
                _sessionState.value = _sessionState.value.copy(
                    phase = ConnectionPhase.DISCONNECTED,
                    peerDevice = null,
                    errorMessage = e.message ?: "Connection failed"
                )
            }
        }
    }

    fun submitPairingCode(code: String?) {
        pairingDeferred?.complete(code?.trim())
    }

    fun startStreaming(
        mode: StreamMode,
        config: AudioConfig,
        projection: MediaProjection? = null
    ) {
        scope.launch {
            val conn = controlConn ?: run {
                _sessionState.value = _sessionState.value.copy(errorMessage = "Not connected to any desktop")
                return@launch
            }
            stopAudioPipelines()
            mediaProjection = projection
            metrics.reset()
            metrics.state = AndroidAudioEngineState.STARTING

            try {
                config.validate()
                val transport = UdpAudioTransport(
                    sessionId = conn.peer.sessionId,
                    sendKey = conn.keys.c2sAudioKey,
                    recvKey = conn.keys.s2cAudioKey
                )
                udpTransport = transport
                _sessionState.value = _sessionState.value.copy(
                    mode = mode,
                    audioConfig = config,
                    paused = false,
                    errorMessage = null
                )
                WaveLinkStreamingService.start(
                    context = context,
                    deviceName = conn.peer.deviceName,
                    mode = mode
                )
                conn.sendSessionStart(mode, transport.localPort, config)
            } catch (e: Exception) {
                stopAudioPipelines()
                metrics.state = AndroidAudioEngineState.ERROR
                _sessionState.value = _sessionState.value.copy(
                    errorMessage = e.message ?: "Failed to start audio stream"
                )
            }
        }
    }

    fun stopStreaming() {
        scope.launch {
            runCatching { controlConn?.sendSessionStop() }
            stopAudioPipelines()
            if (controlConn != null) {
                _sessionState.value = _sessionState.value.copy(
                    phase = ConnectionPhase.CONNECTED,
                    paused = false
                )
            }
        }
    }

    fun setVolume(volume: Float) {
        val clamped = volume.coerceIn(0f, 2f)
        audioPlayer?.volume = clamped
        _sessionState.value = _sessionState.value.copy(volume = clamped)
        scope.launch {
            runCatching {
                controlConn?.sendControlUpdate(ControlUpdatePayload(volume = clamped))
            }
        }
    }

    fun setGainDb(gainDb: Float) {
        val clamped = gainDb.coerceIn(-12f, 12f)
        audioPlayer?.gainDb = clamped
        _sessionState.value = _sessionState.value.copy(gainDb = clamped)
    }

    fun toggleMute() {
        val next = !_sessionState.value.muted
        audioPlayer?.muted = next
        _sessionState.value = _sessionState.value.copy(muted = next)
        scope.launch {
            runCatching {
                controlConn?.sendControlUpdate(ControlUpdatePayload(muted = next))
            }
        }
    }

    fun toggleMicMute() {
        val next = !_sessionState.value.micMuted
        audioCapturer?.muted = next
        _sessionState.value = _sessionState.value.copy(micMuted = next)
    }

    fun applyAudioConfig(config: AudioConfig) {
        scope.launch {
            preferencesRepository.updateAudioConfig(config)
            _sessionState.value = _sessionState.value.copy(audioConfig = config)
            runCatching { controlConn?.sendAudioConfig(config) }
        }
    }

    fun disconnect() {
        scope.launch {
            lastConnectedDevice = null
            disconnectInternal(clearError = true)
        }
    }

    fun clearError() {
        _sessionState.value = _sessionState.value.copy(errorMessage = null)
    }

    private fun startControlAndPingLoops(conn: WaveLinkControlConnection) {
        val sessionStartMs = System.currentTimeMillis()
        controlLoopJob?.cancel()
        controlLoopJob = scope.launch {
            try {
                while (isActive) {
                    val (msgType, bytes) = conn.recvEncryptedRaw()
                    val text = bytes.toString(Charsets.UTF_8)
                    when (msgType) {
                        MessageType.SESSION_START_ACK -> {
                            val ack = json.decodeFromString(SessionStartAckPayload.serializer(), text)
                            if (ack.accepted) {
                                lastServerUdpPort = ack.serverUdpPort
                                activateLocalAudioPipelines(conn, ack.mode, ack.negotiatedConfig, ack.serverUdpPort)
                            } else {
                                stopAudioPipelines()
                                _sessionState.value = _sessionState.value.copy(
                                    phase = ConnectionPhase.CONNECTED,
                                    errorMessage = ack.reason ?: "Desktop rejected streaming start"
                                )
                            }
                        }

                        MessageType.SESSION_STOP -> {
                            stopAudioPipelines()
                            _sessionState.value = _sessionState.value.copy(phase = ConnectionPhase.CONNECTED)
                        }

                        MessageType.AUDIO_CONFIG -> {
                            val payload = json.decodeFromString(AudioConfigPayload.serializer(), text)
                            _sessionState.value = _sessionState.value.copy(audioConfig = payload.config)
                            runCatching {
                                conn.sendEncrypted(
                                    MessageType.AUDIO_CONFIG_ACK,
                                    AudioConfigAckPayload(applied = true, config = payload.config),
                                    AudioConfigAckPayload.serializer()
                                )
                            }
                        }

                        MessageType.CONTROL_UPDATE -> {
                            val upd = json.decodeFromString(ControlUpdatePayload.serializer(), text)
                            upd.volume?.let { v ->
                                audioPlayer?.volume = v
                                _sessionState.value = _sessionState.value.copy(volume = v)
                            }
                            upd.muted?.let { m ->
                                audioPlayer?.muted = m
                                _sessionState.value = _sessionState.value.copy(muted = m)
                            }
                            upd.paused?.let { p ->
                                _sessionState.value = _sessionState.value.copy(paused = p)
                            }
                        }

                        MessageType.PING -> {
                            val ping = json.decodeFromString(PingPayload.serializer(), text)
                            conn.sendPong(ping, (System.currentTimeMillis() - sessionStartMs) * 1000L)
                        }

                        MessageType.PONG -> {
                            val pong = json.decodeFromString(PongPayload.serializer(), text)
                            val sentNs = pendingPings.remove(pong.pingId)
                            if (sentNs != null) {
                                val rttUs = (System.nanoTime() - sentNs) / 1000L
                                metrics.recordRttUs(rttUs)
                            }
                        }

                        MessageType.DISCONNECT -> {
                            disconnectInternal(clearError = false, reason = "Desktop disconnected")
                            break
                        }

                        else -> {}
                    }
                }
            } catch (e: Exception) {
                val shouldAutoReconnect = runCatching {
                    preferencesRepository.settingsFlow.first().autoReconnect
                }.getOrDefault(false)
                val target = lastConnectedDevice
                disconnectInternal(
                    clearError = false,
                    reason = "Audio stream interrupted: ${e.message ?: "connection lost"}"
                )
                if (shouldAutoReconnect && target != null) {
                    attemptAutoReconnect(target)
                }
            }
        }

        pingLoopJob?.cancel()
        pingLoopJob = scope.launch {
            var pingId = 1L
            while (isActive && controlConn === conn) {
                val id = pingId++
                pendingPings[id] = System.nanoTime()
                runCatching {
                    conn.sendPing(id, (System.currentTimeMillis() - sessionStartMs) * 1000L)
                    conn.sendHeartbeat(
                        System.currentTimeMillis() - sessionStartMs,
                        metrics.state == AndroidAudioEngineState.STREAMING
                    )
                }
                delay(2_000L)
            }
        }
    }

    private fun activateLocalAudioPipelines(
        conn: WaveLinkControlConnection,
        mode: StreamMode,
        config: AudioConfig,
        serverUdpPort: Int
    ) {
        val transport = udpTransport ?: return
        val remoteInet = InetAddress.getByName(conn.peer.remoteHost)
        val needsPlayback = mode == StreamMode.DESKTOP_TO_ANDROID ||
            mode == StreamMode.DESKTOP_MIC_TO_ANDROID ||
            mode == StreamMode.TWO_WAY
        val needsMicCapture = mode == StreamMode.ANDROID_MIC_TO_DESKTOP || mode == StreamMode.TWO_WAY
        val needsAppCapture = mode == StreamMode.ANDROID_AUDIO_TO_DESKTOP

        if (needsPlayback) {
            val player = AndroidAudioPlayer(config, metrics).apply {
                volume = _sessionState.value.volume
                gainDb = _sessionState.value.gainDb
                muted = _sessionState.value.muted
                start()
            }
            audioPlayer = player

            udpRecvJob?.cancel()
            udpRecvJob = scope.launch {
                var winBytes = 0L
                var winStart = System.currentTimeMillis()
                while (isActive) {
                    val pkt = runCatching { transport.receiveAudio() }.getOrNull() ?: break
                    winBytes += pkt.opusPayload.size
                    val elapsed = System.currentTimeMillis() - winStart
                    if (elapsed >= 1000L) {
                        metrics.recordBitrateBps(((winBytes * 8_000L) / elapsed).toInt())
                        winBytes = 0L
                        winStart = System.currentTimeMillis()
                    }
                    player.pushPacket(
                        BufferedAudioPacket(
                            sequence = pkt.extendedSequence,
                            timestampUs = pkt.timestampUs,
                            opusPayload = pkt.opusPayload,
                            discontinuity = (pkt.flags and ProtocolConstants.AUDIO_FLAG_DISCONTINUITY) != 0
                        )
                    )
                }
            }
        }

        if (needsMicCapture || needsAppCapture) {
            val streamId = if (needsAppCapture) AudioStreamId.ANDROID_APP_TO_DESKTOP else AudioStreamId.ANDROID_MIC_TO_DESKTOP
            val firstFlag = AtomicBoolean(true)
            val capturer = AndroidAudioCapturer(
                config = config,
                streamId = streamId,
                metrics = metrics,
                mediaProjection = if (needsAppCapture) mediaProjection else null
            ) { sid, tsUs, opus ->
                val flags = if (firstFlag.compareAndSet(true, false)) {
                    ProtocolConstants.AUDIO_FLAG_DISCONTINUITY
                } else {
                    0
                }
                runCatching {
                    transport.sendAudio(remoteInet, serverUdpPort, sid, flags, tsUs, opus)
                }
            }.apply {
                muted = _sessionState.value.micMuted
                start()
            }
            audioCapturer = capturer
        }

        metrics.state = AndroidAudioEngineState.STREAMING
        _sessionState.value = _sessionState.value.copy(
            phase = ConnectionPhase.STREAMING,
            mode = mode,
            audioConfig = config,
            errorMessage = null
        )
    }

    private fun attemptAutoReconnect(device: DiscoveredDevice) {
        scope.launch {
            _sessionState.value = _sessionState.value.copy(phase = ConnectionPhase.RECONNECTING)
            delay(2_500L)
            if (lastConnectedDevice?.deviceId == device.deviceId && controlConn == null) {
                connect(device)
            }
        }
    }

    private fun stopAudioPipelines() {
        udpRecvJob?.cancel()
        udpRecvJob = null
        audioCapturer?.stop()
        audioCapturer = null
        audioPlayer?.stop()
        audioPlayer = null
        udpTransport?.close()
        udpTransport = null
        runCatching { mediaProjection?.stop() }
        mediaProjection = null
        metrics.state = AndroidAudioEngineState.IDLE
        WaveLinkStreamingService.stop(context)
    }

    private fun disconnectInternal(clearError: Boolean, reason: String? = null) {
        pairingDeferred?.complete(null)
        _pendingPairing.value = null
        pingLoopJob?.cancel()
        pingLoopJob = null
        controlLoopJob?.cancel()
        controlLoopJob = null
        stopAudioPipelines()
        controlConn?.disconnectGracefully()
        controlConn = null
        pendingPings.clear()
        _sessionState.value = _sessionState.value.copy(
            phase = ConnectionPhase.DISCONNECTED,
            peerDevice = null,
            paused = false,
            errorMessage = if (clearError) null else reason
        )
    }
}
