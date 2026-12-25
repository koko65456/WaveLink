package com.wavelink.core.protocol

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.nio.ByteBuffer
import java.nio.ByteOrder

object ProtocolConstants {
    const val PROTOCOL_VERSION: Int = 1
    val CONTROL_MAGIC: ByteArray = byteArrayOf(0x57, 0x4C, 0x4E, 0x4B) // "WLNK"
    val AUDIO_MAGIC: ByteArray = byteArrayOf(0x57, 0x4C, 0x41, 0x55) // "WLAU"

    const val MDNS_SERVICE_TYPE: String = "_wavelink._tcp."
    const val DEFAULT_CONTROL_PORT: Int = 48200
    const val DISCOVERY_UDP_PORT: Int = 48201
    const val DISCOVERY_MULTICAST_V4: String = "239.255.48.20"
    const val PROTOCOL_IDENTIFIER: String = "wavelink"

    const val DISCOVERY_HEADER_LEN: Int = 16
    const val MAX_DISCOVERY_PAYLOAD_LEN: Int = 2048
    const val CONTROL_HEADER_LEN: Int = 36
    const val MAX_CONTROL_PAYLOAD_LEN: Int = 65536
    const val AUDIO_HEADER_LEN: Int = 28
    const val AEAD_TAG_LEN: Int = 16
    const val MAX_AUDIO_PAYLOAD_LEN: Int = 1400

    const val FLAG_ENCRYPTED: Int = 0x0001
    const val AUDIO_FLAG_DISCONTINUITY: Int = 0x04
    const val AUDIO_FLAG_DTX_SILENCE: Int = 0x08

    val SUPPORTED_SAMPLE_RATES = listOf(16000, 24000, 44100, 48000)
    val SUPPORTED_BITRATES = listOf(32000, 64000, 96000, 128000, 192000, 256000)
    val SUPPORTED_CHANNELS = listOf(1, 2)
    val SUPPORTED_FRAME_DURATIONS_MS = listOf(10, 20)
}

class ProtocolException(message: String) : Exception(message)

@Serializable
enum class Platform {
    @SerialName("linux") LINUX,
    @SerialName("android") ANDROID,
    @SerialName("windows") WINDOWS,
    @SerialName("macos") MACOS;

    fun asTxtStr(): String = when (this) {
        LINUX -> "linux"
        ANDROID -> "android"
        WINDOWS -> "windows"
        MACOS -> "macos"
    }

    companion object {
        fun fromTxtStr(s: String?): Platform? = when (s) {
            "linux" -> LINUX
            "android" -> ANDROID
            "windows" -> WINDOWS
            "macos" -> MACOS
            else -> null
        }
    }
}

@Serializable
enum class Capability {
    @SerialName("sys_cap") SYS_CAP,
    @SerialName("mic_cap") MIC_CAP,
    @SerialName("app_cap") APP_CAP,
    @SerialName("play") PLAY,
    @SerialName("virt_mic") VIRT_MIC,
    @SerialName("duplex") DUPLEX;

    fun asTxtToken(): String = when (this) {
        SYS_CAP -> "sys_cap"
        MIC_CAP -> "mic_cap"
        APP_CAP -> "app_cap"
        PLAY -> "play"
        VIRT_MIC -> "virt_mic"
        DUPLEX -> "duplex"
    }

    companion object {
        fun fromTxtToken(token: String): Capability? = when (token.trim()) {
            "sys_cap" -> SYS_CAP
            "mic_cap" -> MIC_CAP
            "app_cap" -> APP_CAP
            "play" -> PLAY
            "virt_mic" -> VIRT_MIC
            "duplex" -> DUPLEX
            else -> null
        }
    }
}

@Serializable
enum class DeviceAvailability {
    @SerialName("available") AVAILABLE,
    @SerialName("connecting") CONNECTING,
    @SerialName("connected") CONNECTED,
    @SerialName("busy") BUSY,
    @SerialName("unavailable") UNAVAILABLE;

    companion object {
        fun fromTxtStr(s: String?): DeviceAvailability = when (s) {
            "busy" -> BUSY
            else -> AVAILABLE
        }
    }
}

@Serializable
enum class StreamMode {
    @SerialName("desktop_to_android") DESKTOP_TO_ANDROID,
    @SerialName("android_mic_to_desktop") ANDROID_MIC_TO_DESKTOP,
    @SerialName("android_audio_to_desktop") ANDROID_AUDIO_TO_DESKTOP,
    @SerialName("desktop_mic_to_android") DESKTOP_MIC_TO_ANDROID,
    @SerialName("two_way") TWO_WAY
}

enum class AudioStreamId(val code: Int) {
    DESKTOP_SYSTEM_TO_ANDROID(0),
    ANDROID_MIC_TO_DESKTOP(1),
    DESKTOP_MIC_TO_ANDROID(2),
    ANDROID_APP_TO_DESKTOP(3);

    fun isServerToClient(): Boolean =
        this == DESKTOP_SYSTEM_TO_ANDROID || this == DESKTOP_MIC_TO_ANDROID

    companion object {
        fun fromByte(byte: Int): AudioStreamId = when (byte and 0x03) {
            0 -> DESKTOP_SYSTEM_TO_ANDROID
            1 -> ANDROID_MIC_TO_DESKTOP
            2 -> DESKTOP_MIC_TO_ANDROID
            3 -> ANDROID_APP_TO_DESKTOP
            else -> throw ProtocolException("Invalid audio stream id: $byte")
        }
    }
}

@Serializable
enum class LatencyPreset {
    @SerialName("low_latency") LOW_LATENCY,
    @SerialName("balanced") BALANCED,
    @SerialName("high_quality") HIGH_QUALITY,
    @SerialName("custom") CUSTOM;

    fun bufferBoundsMs(customMs: Int?): Triple<Int, Int, Int> = when (this) {
        LOW_LATENCY -> Triple(10, 20, 60)
        BALANCED -> Triple(20, 40, 120)
        HIGH_QUALITY -> Triple(40, 80, 240)
        CUSTOM -> {
            val target = (customMs ?: 40).coerceIn(10, 300)
            val min = (target / 2).coerceAtLeast(10)
            val max = (target * 3).coerceIn(target, 400)
            Triple(min, target, max)
        }
    }
}

@Serializable
data class AudioConfig(
    @SerialName("sample_rate") val sampleRate: Int = 48000,
    val channels: Int = 2,
    @SerialName("bitrate_bps") val bitrateBps: Int = 128000,
    @SerialName("frame_duration_ms") val frameDurationMs: Int = 20,
    val preset: LatencyPreset = LatencyPreset.BALANCED,
    @SerialName("custom_buffer_ms") val customBufferMs: Int? = null,
    @SerialName("auto_bitrate") val autoBitrate: Boolean = true
) {
    fun validate() {
        if (sampleRate !in ProtocolConstants.SUPPORTED_SAMPLE_RATES) {
            throw ProtocolException("Unsupported sample rate: $sampleRate")
        }
        if (channels !in ProtocolConstants.SUPPORTED_CHANNELS) {
            throw ProtocolException("Unsupported channel count: $channels")
        }
        if (bitrateBps !in ProtocolConstants.SUPPORTED_BITRATES) {
            throw ProtocolException("Unsupported bitrate: $bitrateBps")
        }
        if (frameDurationMs !in ProtocolConstants.SUPPORTED_FRAME_DURATIONS_MS) {
            throw ProtocolException("Unsupported frame duration: $frameDurationMs")
        }
        if (customBufferMs != null && customBufferMs !in 10..300) {
            throw ProtocolException("Custom buffer out of range: $customBufferMs")
        }
    }

    fun opusSampleRate(): Int = if (sampleRate == 44100) 48000 else sampleRate
    fun opusFrameSamplesPerChannel(): Int = (opusSampleRate() * frameDurationMs) / 1000
    fun pcmFrameSamplesPerChannel(): Int = (sampleRate * frameDurationMs) / 1000
}

enum class MessageType(val code: Int) {
    DISCOVER(0x01),
    DISCOVER_RESPONSE(0x02),
    HELLO(0x10),
    HELLO_ACK(0x11),
    PAIR_REQUEST(0x12),
    PAIR_RESPONSE(0x13),
    AUTHENTICATE(0x14),
    AUTHENTICATE_RESULT(0x15),
    SESSION_START(0x20),
    SESSION_START_ACK(0x21),
    SESSION_STOP(0x22),
    AUDIO_CONFIG(0x23),
    AUDIO_CONFIG_ACK(0x24),
    CONTROL_UPDATE(0x25),
    HEARTBEAT(0x30),
    PING(0x31),
    PONG(0x32),
    DISCONNECT(0x3F),
    ERROR(0xFF);

    companion object {
        private val byCode = entries.associateBy { it.code }
        fun fromByte(byte: Int): MessageType =
            byCode[byte and 0xFF] ?: throw ProtocolException("Unknown message type 0x${(byte and 0xFF).toString(16)}")
    }
}

@Serializable
enum class WireErrorCode {
    PROTOCOL_MISMATCH,
    MALFORMED_PACKET,
    RATE_LIMITED,
    UNAUTHORIZED,
    PAIRING_REQUIRED,
    PAIRING_FAILED,
    PAIRING_EXPIRED,
    IDENTITY_CHANGED,
    DEVICE_REVOKED,
    UNSUPPORTED_CODEC,
    AUDIO_DEVICE_UNAVAILABLE,
    SESSION_BUSY,
    INTERNAL_ERROR
}

@Serializable
data class DiscoverPayload(
    val protocol: String = ProtocolConstants.PROTOCOL_IDENTIFIER,
    @SerialName("protocol_version") val protocolVersion: Int = ProtocolConstants.PROTOCOL_VERSION,
    @SerialName("device_id") val deviceId: String,
    @SerialName("service_port") val servicePort: Int,
    val nonce: String
)

@Serializable
data class DiscoverResponsePayload(
    val protocol: String = ProtocolConstants.PROTOCOL_IDENTIFIER,
    @SerialName("protocol_version") val protocolVersion: Int = ProtocolConstants.PROTOCOL_VERSION,
    @SerialName("device_id") val deviceId: String,
    @SerialName("device_name") val deviceName: String,
    val platform: Platform,
    @SerialName("app_version") val appVersion: String,
    val capabilities: List<Capability>,
    @SerialName("control_port") val controlPort: Int,
    @SerialName("identity_fingerprint") val identityFingerprint: String,
    val status: String,
    val nonce: String
)

@Serializable
data class HelloPayload(
    @SerialName("device_id") val deviceId: String,
    @SerialName("device_name") val deviceName: String,
    val platform: Platform,
    @SerialName("app_version") val appVersion: String,
    @SerialName("protocol_version") val protocolVersion: Int = ProtocolConstants.PROTOCOL_VERSION,
    val capabilities: List<Capability>,
    @SerialName("identity_pubkey_b64") val identityPubkeyB64: String,
    @SerialName("ephemeral_pubkey_b64") val ephemeralPubkeyB64: String,
    @SerialName("nonce_b64") val nonceB64: String
)

@Serializable
data class HelloAckPayload(
    @SerialName("device_id") val deviceId: String,
    @SerialName("device_name") val deviceName: String,
    val platform: Platform,
    @SerialName("app_version") val appVersion: String,
    @SerialName("protocol_version") val protocolVersion: Int,
    val capabilities: List<Capability>,
    @SerialName("identity_pubkey_b64") val identityPubkeyB64: String,
    @SerialName("ephemeral_pubkey_b64") val ephemeralPubkeyB64: String,
    @SerialName("nonce_b64") val nonceB64: String,
    @SerialName("session_id_hex") val sessionIdHex: String,
    val trusted: Boolean,
    @SerialName("pairing_required") val pairingRequired: Boolean
)

@Serializable
data class AuthenticatePayload(
    @SerialName("signature_b64") val signatureB64: String
)

@Serializable
data class PairRequestPayload(
    @SerialName("expires_in_secs") val expiresInSecs: Long,
    @SerialName("sas_code") val sasCode: String,
    @SerialName("peer_name") val peerName: String,
    @SerialName("code_required") val codeRequired: Boolean
)

@Serializable
data class PairResponsePayload(
    val accepted: Boolean,
    @SerialName("code_mac_b64") val codeMacB64: String
)

@Serializable
data class AuthenticateResultPayload(
    val authenticated: Boolean,
    val status: String,
    val reason: String? = null
)

@Serializable
data class SessionStartPayload(
    val mode: StreamMode,
    @SerialName("client_udp_port") val clientUdpPort: Int,
    @SerialName("audio_config") val audioConfig: AudioConfig
)

@Serializable
data class SessionStartAckPayload(
    val accepted: Boolean,
    val mode: StreamMode,
    @SerialName("server_udp_port") val serverUdpPort: Int,
    @SerialName("negotiated_config") val negotiatedConfig: AudioConfig,
    val reason: String? = null
)

@Serializable
data class SessionStopPayload(val reason: String)

@Serializable
data class AudioConfigPayload(val config: AudioConfig)

@Serializable
data class AudioConfigAckPayload(
    val applied: Boolean,
    val config: AudioConfig,
    val reason: String? = null
)

@Serializable
data class ControlUpdatePayload(
    val volume: Float? = null,
    val muted: Boolean? = null,
    val paused: Boolean? = null,
    @SerialName("desktop_to_android_enabled") val desktopToAndroidEnabled: Boolean? = null,
    @SerialName("android_to_desktop_enabled") val androidToDesktopEnabled: Boolean? = null
)

@Serializable
data class HeartbeatPayload(
    @SerialName("uptime_ms") val uptimeMs: Long,
    @SerialName("active_streaming") val activeStreaming: Boolean
)

@Serializable
data class PingPayload(
    @SerialName("ping_id") val pingId: Long,
    @SerialName("client_timestamp_us") val clientTimestampUs: Long
)

@Serializable
data class PongPayload(
    @SerialName("ping_id") val pingId: Long,
    @SerialName("client_timestamp_us") val clientTimestampUs: Long,
    @SerialName("server_timestamp_us") val serverTimestampUs: Long
)

@Serializable
data class DisconnectPayload(val reason: String)

@Serializable
data class ErrorPayload(
    val code: WireErrorCode,
    val message: String
)

// --- Strict Big-Endian Binary Framing (byte-for-byte identical to Rust wavelink-protocol) ---

data class DiscoveryHeader(
    val version: Int = ProtocolConstants.PROTOCOL_VERSION,
    val msgType: MessageType,
    val flags: Int = 0,
    val sequence: Int,
    val payloadLen: Int
) {
    fun toBytes(): ByteArray {
        val bb = ByteBuffer.allocate(ProtocolConstants.DISCOVERY_HEADER_LEN).order(ByteOrder.BIG_ENDIAN)
        bb.put(ProtocolConstants.CONTROL_MAGIC)
        bb.put(version.toByte())
        bb.put(msgType.code.toByte())
        bb.putShort(flags.toShort())
        bb.putInt(sequence)
        bb.putInt(payloadLen)
        return bb.array()
    }

    companion object {
        fun fromBytes(buf: ByteArray): DiscoveryHeader {
            if (buf.size < ProtocolConstants.DISCOVERY_HEADER_LEN) {
                throw ProtocolException("Discovery frame truncated: ${buf.size}")
            }
            for (i in 0..3) {
                if (buf[i] != ProtocolConstants.CONTROL_MAGIC[i]) {
                    throw ProtocolException("Invalid discovery magic bytes")
                }
            }
            val bb = ByteBuffer.wrap(buf, 4, 12).order(ByteOrder.BIG_ENDIAN)
            val version = bb.get().toInt() and 0xFF
            if (version != ProtocolConstants.PROTOCOL_VERSION) {
                throw ProtocolException("Unsupported protocol version: $version")
            }
            val msgType = MessageType.fromByte(bb.get().toInt())
            if (msgType != MessageType.DISCOVER && msgType != MessageType.DISCOVER_RESPONSE) {
                throw ProtocolException("Invalid discovery message type: $msgType")
            }
            val flags = bb.short.toInt() and 0xFFFF
            val seq = bb.int
            val payloadLen = bb.int
            if (payloadLen < 0 || payloadLen > ProtocolConstants.MAX_DISCOVERY_PAYLOAD_LEN) {
                throw ProtocolException("Discovery payload length out of bounds: $payloadLen")
            }
            return DiscoveryHeader(version, msgType, flags, seq, payloadLen)
        }
    }
}

data class DiscoveryFrame(val header: DiscoveryHeader, val payload: ByteArray) {
    fun encode(): ByteArray {
        if (payload.size > ProtocolConstants.MAX_DISCOVERY_PAYLOAD_LEN) {
            throw ProtocolException("Discovery payload too large")
        }
        val hdr = header.copy(payloadLen = payload.size).toBytes()
        return hdr + payload
    }

    companion object {
        fun decode(datagram: ByteArray, length: Int = datagram.size): DiscoveryFrame {
            val slice = if (length == datagram.size) datagram else datagram.copyOf(length)
            val header = DiscoveryHeader.fromBytes(slice)
            val expected = ProtocolConstants.DISCOVERY_HEADER_LEN + header.payloadLen
            if (slice.size != expected) {
                throw ProtocolException("Discovery length mismatch: declared $expected, got ${slice.size}")
            }
            return DiscoveryFrame(header, slice.copyOfRange(ProtocolConstants.DISCOVERY_HEADER_LEN, expected))
        }
    }
}

data class ControlHeader(
    val version: Int = ProtocolConstants.PROTOCOL_VERSION,
    val msgType: MessageType,
    val flags: Int,
    val sessionId: ByteArray,
    val sequence: Long,
    val payloadLen: Int
) {
    init {
        require(sessionId.size == 16) { "sessionId must be 16 bytes" }
    }

    fun isEncrypted(): Boolean = (flags and ProtocolConstants.FLAG_ENCRYPTED) != 0

    fun toBytes(): ByteArray {
        val bb = ByteBuffer.allocate(ProtocolConstants.CONTROL_HEADER_LEN).order(ByteOrder.BIG_ENDIAN)
        bb.put(ProtocolConstants.CONTROL_MAGIC)
        bb.put(version.toByte())
        bb.put(msgType.code.toByte())
        bb.putShort(flags.toShort())
        bb.put(sessionId)
        bb.putLong(sequence)
        bb.putInt(payloadLen)
        return bb.array()
    }

    companion object {
        fun fromBytes(buf: ByteArray): ControlHeader {
            if (buf.size < ProtocolConstants.CONTROL_HEADER_LEN) {
                throw ProtocolException("Control header truncated: ${buf.size}")
            }
            for (i in 0..3) {
                if (buf[i] != ProtocolConstants.CONTROL_MAGIC[i]) {
                    throw ProtocolException("Invalid control magic bytes")
                }
            }
            val bb = ByteBuffer.wrap(buf, 4, 32).order(ByteOrder.BIG_ENDIAN)
            val version = bb.get().toInt() and 0xFF
            if (version != ProtocolConstants.PROTOCOL_VERSION) {
                throw ProtocolException("Unsupported protocol version: $version")
            }
            val msgType = MessageType.fromByte(bb.get().toInt())
            val flags = bb.short.toInt() and 0xFFFF
            val sessionId = ByteArray(16)
            bb.get(sessionId)
            val sequence = bb.long
            val payloadLen = bb.int
            if (payloadLen < 0 || payloadLen > ProtocolConstants.MAX_CONTROL_PAYLOAD_LEN) {
                throw ProtocolException("Control payload length out of bounds: $payloadLen")
            }
            return ControlHeader(version, msgType, flags, sessionId, sequence, payloadLen)
        }
    }
}

data class AudioPacketHeader(
    val version: Int = ProtocolConstants.PROTOCOL_VERSION,
    val streamId: AudioStreamId,
    val flags: Int = 0,
    val payloadLen: Int,
    val sessionToken: Long,
    val sequence: Int,
    val timestampUs: Long
) {
    fun streamFlagsByte(): Int = (streamId.code and 0x03) or (flags and 0xFC)

    fun toBytes(): ByteArray {
        val bb = ByteBuffer.allocate(ProtocolConstants.AUDIO_HEADER_LEN).order(ByteOrder.BIG_ENDIAN)
        bb.put(ProtocolConstants.AUDIO_MAGIC)
        bb.put(version.toByte())
        bb.put(streamFlagsByte().toByte())
        bb.putShort(payloadLen.toShort())
        bb.putLong(sessionToken)
        bb.putInt(sequence)
        bb.putLong(timestampUs)
        return bb.array()
    }

    companion object {
        fun sessionTokenFromId(sessionId: ByteArray): Long {
            require(sessionId.size == 16)
            return ByteBuffer.wrap(sessionId, 0, 8).order(ByteOrder.BIG_ENDIAN).long
        }

        fun fromBytes(datagram: ByteArray, length: Int = datagram.size): AudioPacketHeader {
            val minLen = ProtocolConstants.AUDIO_HEADER_LEN + ProtocolConstants.AEAD_TAG_LEN
            if (length < minLen) {
                throw ProtocolException("Audio datagram truncated: $length")
            }
            for (i in 0..3) {
                if (datagram[i] != ProtocolConstants.AUDIO_MAGIC[i]) {
                    throw ProtocolException("Invalid audio magic bytes")
                }
            }
            val bb = ByteBuffer.wrap(datagram, 4, 24).order(ByteOrder.BIG_ENDIAN)
            val version = bb.get().toInt() and 0xFF
            if (version != ProtocolConstants.PROTOCOL_VERSION) {
                throw ProtocolException("Unsupported audio protocol version: $version")
            }
            val sf = bb.get().toInt() and 0xFF
            val streamId = AudioStreamId.fromByte(sf)
            val flags = sf and 0xFC
            val payloadLen = bb.short.toInt() and 0xFFFF
            if (payloadLen > ProtocolConstants.MAX_AUDIO_PAYLOAD_LEN) {
                throw ProtocolException("Audio payload too large: $payloadLen")
            }
            val expectedTotal = ProtocolConstants.AUDIO_HEADER_LEN + payloadLen + ProtocolConstants.AEAD_TAG_LEN
            if (length != expectedTotal) {
                throw ProtocolException("Audio datagram length mismatch: declared $expectedTotal, got $length")
            }
            val sessionToken = bb.long
            val sequence = bb.int
            val timestampUs = bb.long
            return AudioPacketHeader(version, streamId, flags, payloadLen, sessionToken, sequence, timestampUs)
        }
    }
}
