package com.wavelink.core.network

import android.util.Base64
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.AudioConfigAckPayload
import com.wavelink.core.protocol.AudioConfigPayload
import com.wavelink.core.protocol.AuthenticatePayload
import com.wavelink.core.protocol.AuthenticateResultPayload
import com.wavelink.core.protocol.Capability
import com.wavelink.core.protocol.ControlHeader
import com.wavelink.core.protocol.ControlUpdatePayload
import com.wavelink.core.protocol.DisconnectPayload
import com.wavelink.core.protocol.ErrorPayload
import com.wavelink.core.protocol.HeartbeatPayload
import com.wavelink.core.protocol.HelloAckPayload
import com.wavelink.core.protocol.HelloPayload
import com.wavelink.core.protocol.MessageType
import com.wavelink.core.protocol.PairRequestPayload
import com.wavelink.core.protocol.PairResponsePayload
import com.wavelink.core.protocol.PingPayload
import com.wavelink.core.protocol.Platform
import com.wavelink.core.protocol.PongPayload
import com.wavelink.core.protocol.ProtocolConstants
import com.wavelink.core.protocol.SessionStartAckPayload
import com.wavelink.core.protocol.SessionStartPayload
import com.wavelink.core.protocol.SessionStopPayload
import com.wavelink.core.protocol.StreamMode
import com.wavelink.core.protocol.WireErrorCode
import com.wavelink.core.security.EphemeralKeyPair
import com.wavelink.core.security.LocalDeviceIdentity
import com.wavelink.core.security.SessionKeys
import com.wavelink.core.security.WaveLinkCrypto
import com.wavelink.core.storage.TrustedDeviceDao
import com.wavelink.core.storage.TrustedDeviceEntity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import java.io.DataInputStream
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket

class ControlChannelException(
    message: String,
    val wireCode: WireErrorCode? = null
) : Exception(message)

data class AuthenticatedServerPeer(
    val deviceId: String,
    val deviceName: String,
    val platform: Platform,
    val appVersion: String,
    val capabilities: List<Capability>,
    val identityPubkey: ByteArray,
    val remoteHost: String,
    val remoteControlPort: Int,
    val sessionId: ByteArray,
    val sessionIdHex: String,
    val newlyPaired: Boolean
)

/**
 * Authenticated, ChaCha20-Poly1305 encrypted TCP control session with strict anti-replay sequencing.
 * Wire-compatible byte-for-byte with Rust `wavelink-network::sessions::accept_control_handshake`.
 */
class WaveLinkControlConnection private constructor(
    private val socket: Socket,
    private val input: DataInputStream,
    private val output: OutputStream,
    val peer: AuthenticatedServerPeer,
    val keys: SessionKeys,
    private var sendSeq: Long = 1L,
    private var lastRecvSeq: Long = 1L
) {
    private val writeLock = Any()

    companion object {
        private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

        suspend fun connectAndAuthenticate(
            host: String,
            port: Int,
            identity: LocalDeviceIdentity,
            trustedDeviceDao: TrustedDeviceDao,
            onPairingCodeRequired: suspend (PairRequestPayload) -> String?
        ): WaveLinkControlConnection = withContext(Dispatchers.IO) {
            val socket = Socket().apply {
                tcpNoDelay = true
                connect(InetSocketAddress(host, port), 10_000)
                soTimeout = 15_000
            }
            try {
                val input = DataInputStream(socket.getInputStream())
                val output = socket.getOutputStream()

                val eph = EphemeralKeyPair.generate()
                val clientNonce = WaveLinkCrypto.randomBytes(32)

                val hello = HelloPayload(
                    deviceId = identity.deviceId,
                    deviceName = identity.deviceName,
                    platform = Platform.ANDROID,
                    appVersion = "0.1.0",
                    capabilities = listOf(
                        Capability.PLAY,
                        Capability.MIC_CAP,
                        Capability.APP_CAP,
                        Capability.DUPLEX
                    ),
                    identityPubkeyB64 = identity.publicKeyBase64,
                    ephemeralPubkeyB64 = Base64.encodeToString(eph.publicBytes, Base64.NO_WRAP),
                    nonceB64 = Base64.encodeToString(clientNonce, Base64.NO_WRAP)
                )
                writePlainFrame(
                    output,
                    MessageType.HELLO,
                    ByteArray(16),
                    1L,
                    json.encodeToString(HelloPayload.serializer(), hello).toByteArray(Charsets.UTF_8)
                )

                val (ackHdr, ackPayload) = readRawFrame(input)
                if (ackHdr.msgType == MessageType.ERROR) {
                    val err = json.decodeFromString(ErrorPayload.serializer(), ackPayload.toString(Charsets.UTF_8))
                    throw ControlChannelException(err.message, err.code)
                }
                if (ackHdr.msgType != MessageType.HELLO_ACK) {
                    throw ControlChannelException("Expected HELLO_ACK, got ${ackHdr.msgType}")
                }
                val ack = json.decodeFromString(HelloAckPayload.serializer(), ackPayload.toString(Charsets.UTF_8))
                if (ack.protocolVersion != ProtocolConstants.PROTOCOL_VERSION) {
                    throw ControlChannelException("Protocol version mismatch", WireErrorCode.PROTOCOL_MISMATCH)
                }

                val serverIdPub = Base64.decode(ack.identityPubkeyB64, Base64.DEFAULT)
                val serverEphPub = Base64.decode(ack.ephemeralPubkeyB64, Base64.DEFAULT)
                val serverNonce = Base64.decode(ack.nonceB64, Base64.DEFAULT)
                val sessionId = hexToBytes(ack.sessionIdHex)

                // Verify server public key hasn't unexpectedly changed (MITM protection)
                val existingTrust = trustedDeviceDao.getById(ack.deviceId)
                if (existingTrust != null && !existingTrust.revoked) {
                    val storedPub = Base64.decode(existingTrust.identityPubkeyB64, Base64.DEFAULT)
                    if (!storedPub.contentEquals(serverIdPub)) {
                        throw ControlChannelException(
                            "Desktop security identity changed! Remove the old trusted entry before re-pairing.",
                            WireErrorCode.IDENTITY_CHANGED
                        )
                    }
                }

                val sharedSecret = eph.diffieHellman(serverEphPub)
                val transcriptHash = WaveLinkCrypto.computeTranscriptHash(
                    clientDeviceId = identity.deviceId,
                    serverDeviceId = ack.deviceId,
                    clientIdentityPub = identity.ed25519PublicKey,
                    serverIdentityPub = serverIdPub,
                    clientEphemeralPub = eph.publicBytes,
                    serverEphemeralPub = serverEphPub,
                    clientNonce = clientNonce,
                    serverNonce = serverNonce,
                    sessionId = sessionId
                )
                val keys = WaveLinkCrypto.deriveSessionKeys(sharedSecret, transcriptHash)

                val peer = AuthenticatedServerPeer(
                    deviceId = ack.deviceId,
                    deviceName = ack.deviceName,
                    platform = ack.platform,
                    appVersion = ack.appVersion,
                    capabilities = ack.capabilities,
                    identityPubkey = serverIdPub,
                    remoteHost = host,
                    remoteControlPort = port,
                    sessionId = sessionId,
                    sessionIdHex = ack.sessionIdHex,
                    newlyPaired = false
                )

                val conn = WaveLinkControlConnection(socket, input, output, peer, keys)

                // Mutual encrypted Ed25519 identity signature exchange
                val clientSig = WaveLinkCrypto.signTranscript(identity.ed25519Seed, true, keys.transcriptHash)
                conn.sendEncrypted(
                    MessageType.AUTHENTICATE,
                    AuthenticatePayload(Base64.encodeToString(clientSig, Base64.NO_WRAP)),
                    AuthenticatePayload.serializer()
                )

                val serverAuth = conn.recvEncryptedJson(MessageType.AUTHENTICATE, AuthenticatePayload.serializer())
                val serverSig = Base64.decode(serverAuth.signatureB64, Base64.DEFAULT)
                if (!WaveLinkCrypto.verifyTranscriptSignature(serverIdPub, false, keys.transcriptHash, serverSig)) {
                    throw ControlChannelException("Desktop Ed25519 identity verification failed", WireErrorCode.UNAUTHORIZED)
                }

                // Wait for PairRequest (first-time) or AuthenticateResult (already trusted)
                socket.soTimeout = 65_000
                val (nextType, nextBytes) = conn.recvEncryptedRaw()
                var newlyPaired = false

                val authResult: AuthenticateResultPayload = when (nextType) {
                    MessageType.PAIR_REQUEST -> {
                        val pairReq = json.decodeFromString(PairRequestPayload.serializer(), nextBytes.toString(Charsets.UTF_8))
                        val code = onPairingCodeRequired(pairReq)
                        if (code.isNullOrBlank()) {
                            conn.sendEncrypted(
                                MessageType.PAIR_RESPONSE,
                                PairResponsePayload(accepted = false, codeMacB64 = ""),
                                PairResponsePayload.serializer()
                            )
                            throw ControlChannelException("Pairing cancelled by user", WireErrorCode.PAIRING_FAILED)
                        }
                        val mac = WaveLinkCrypto.computePairingMac(keys.pairingMacKey, code, keys.transcriptHash)
                        conn.sendEncrypted(
                            MessageType.PAIR_RESPONSE,
                            PairResponsePayload(
                                accepted = true,
                                codeMacB64 = Base64.encodeToString(mac, Base64.NO_WRAP)
                            ),
                            PairResponsePayload.serializer()
                        )
                        newlyPaired = true
                        conn.recvEncryptedJson(MessageType.AUTHENTICATE_RESULT, AuthenticateResultPayload.serializer())
                    }

                    MessageType.AUTHENTICATE_RESULT ->
                        json.decodeFromString(AuthenticateResultPayload.serializer(), nextBytes.toString(Charsets.UTF_8))

                    MessageType.ERROR -> {
                        val err = json.decodeFromString(ErrorPayload.serializer(), nextBytes.toString(Charsets.UTF_8))
                        throw ControlChannelException(err.message, err.code)
                    }

                    else -> throw ControlChannelException("Unexpected handshake message: $nextType")
                }

                if (!authResult.authenticated) {
                    throw ControlChannelException(
                        authResult.reason ?: "Authentication rejected (${authResult.status})",
                        WireErrorCode.UNAUTHORIZED
                    )
                }

                // Persist or update trusted desktop in Room
                val nowSec = System.currentTimeMillis() / 1000L
                if (newlyPaired || existingTrust == null) {
                    trustedDeviceDao.upsert(
                        TrustedDeviceEntity(
                            deviceId = ack.deviceId,
                            deviceName = ack.deviceName,
                            customAlias = existingTrust?.customAlias,
                            platform = ack.platform.asTxtStr(),
                            identityPubkeyB64 = ack.identityPubkeyB64,
                            fingerprint = WaveLinkCrypto.publicKeyFingerprint(serverIdPub),
                            trustedAtUnix = nowSec,
                            lastConnectedUnix = nowSec,
                            autoConnect = true,
                            revoked = false
                        )
                    )
                } else {
                    trustedDeviceDao.markConnected(ack.deviceId, nowSec)
                }

                socket.soTimeout = 0 // Ready for long-lived async control session
                WaveLinkControlConnection(
                    socket = socket,
                    input = input,
                    output = output,
                    peer = peer.copy(newlyPaired = newlyPaired),
                    keys = keys,
                    sendSeq = conn.sendSeq,
                    lastRecvSeq = conn.lastRecvSeq
                )
            } catch (e: Exception) {
                runCatching { socket.close() }
                throw e
            }
        }

        private fun writePlainFrame(
            output: OutputStream,
            msgType: MessageType,
            sessionId: ByteArray,
            seq: Long,
            payload: ByteArray
        ) {
            val hdr = ControlHeader(
                msgType = msgType,
                flags = 0,
                sessionId = sessionId,
                sequence = seq,
                payloadLen = payload.size
            )
            output.write(hdr.toBytes())
            output.write(payload)
            output.flush()
        }

        private fun readRawFrame(input: DataInputStream): Pair<ControlHeader, ByteArray> {
            val hdrBuf = ByteArray(ProtocolConstants.CONTROL_HEADER_LEN)
            input.readFully(hdrBuf)
            val hdr = ControlHeader.fromBytes(hdrBuf)
            val payload = ByteArray(hdr.payloadLen)
            if (payload.isNotEmpty()) {
                input.readFully(payload)
            }
            return hdr to payload
        }

        private fun hexToBytes(hex: String): ByteArray {
            val clean = hex.trim()
            require(clean.length == 32) { "session_id_hex must be 32 hex chars" }
            return ByteArray(16) { i ->
                clean.substring(i * 2, i * 2 + 2).toInt(16).toByte()
            }
        }
    }

    fun <T> sendEncrypted(msgType: MessageType, payload: T, serializer: KSerializer<T>) {
        val plaintext = json.encodeToString(serializer, payload).toByteArray(Charsets.UTF_8)
        synchronized(writeLock) {
            sendSeq += 1L
            val hdr = ControlHeader(
                msgType = msgType,
                flags = ProtocolConstants.FLAG_ENCRYPTED,
                sessionId = peer.sessionId,
                sequence = sendSeq,
                payloadLen = plaintext.size + ProtocolConstants.AEAD_TAG_LEN
            )
            val ct = WaveLinkCrypto.encryptControlPayload(keys.c2sControlKey, hdr, plaintext)
            output.write(hdr.toBytes())
            output.write(ct)
            output.flush()
        }
    }

    fun recvEncryptedRaw(): Pair<MessageType, ByteArray> {
        val (hdr, payload) = readRawFrame(input)
        if (!hdr.isEncrypted()) {
            if (hdr.msgType == MessageType.ERROR) {
                val err = runCatching {
                    json.decodeFromString(ErrorPayload.serializer(), payload.toString(Charsets.UTF_8))
                }.getOrNull()
                throw ControlChannelException(err?.message ?: "Unencrypted remote error", err?.code)
            }
            throw ControlChannelException("Received unencrypted frame on authenticated channel")
        }
        if (!hdr.sessionId.contentEquals(peer.sessionId)) {
            throw ControlChannelException("Session ID mismatch")
        }
        if (hdr.sequence <= lastRecvSeq) {
            throw ControlChannelException("Replay control frame detected: seq=${hdr.sequence}")
        }
        val plaintext = WaveLinkCrypto.decryptControlPayload(keys.s2cControlKey, hdr, payload)
        lastRecvSeq = hdr.sequence
        return hdr.msgType to plaintext
    }

    fun <T> recvEncryptedJson(expected: MessageType, serializer: KSerializer<T>): T {
        val (type, bytes) = recvEncryptedRaw()
        if (type == MessageType.ERROR) {
            val err = json.decodeFromString(ErrorPayload.serializer(), bytes.toString(Charsets.UTF_8))
            throw ControlChannelException(err.message, err.code)
        }
        if (type != expected) {
            throw ControlChannelException("Expected $expected, received $type")
        }
        return json.decodeFromString(serializer, bytes.toString(Charsets.UTF_8))
    }

    fun sendSessionStart(mode: StreamMode, clientUdpPort: Int, config: AudioConfig) {
        sendEncrypted(
            MessageType.SESSION_START,
            SessionStartPayload(mode, clientUdpPort, config),
            SessionStartPayload.serializer()
        )
    }

    fun sendSessionStop(reason: String = "Stopped by user") {
        sendEncrypted(MessageType.SESSION_STOP, SessionStopPayload(reason), SessionStopPayload.serializer())
    }

    fun sendAudioConfig(config: AudioConfig) {
        sendEncrypted(MessageType.AUDIO_CONFIG, AudioConfigPayload(config), AudioConfigPayload.serializer())
    }

    fun sendControlUpdate(update: ControlUpdatePayload) {
        sendEncrypted(MessageType.CONTROL_UPDATE, update, ControlUpdatePayload.serializer())
    }

    fun sendPing(pingId: Long, clientTimestampUs: Long) {
        sendEncrypted(MessageType.PING, PingPayload(pingId, clientTimestampUs), PingPayload.serializer())
    }

    fun sendPong(ping: PingPayload, localTimestampUs: Long) {
        sendEncrypted(
            MessageType.PONG,
            PongPayload(ping.pingId, ping.clientTimestampUs, localTimestampUs),
            PongPayload.serializer()
        )
    }

    fun sendHeartbeat(uptimeMs: Long, activeStreaming: Boolean) {
        sendEncrypted(
            MessageType.HEARTBEAT,
            HeartbeatPayload(uptimeMs, activeStreaming),
            HeartbeatPayload.serializer()
        )
    }

    fun disconnectGracefully(reason: String = "Disconnected by Android user") {
        runCatching {
            sendEncrypted(MessageType.DISCONNECT, DisconnectPayload(reason), DisconnectPayload.serializer())
        }
        close()
    }

    fun close() {
        keys.zeroize()
        runCatching { socket.close() }
    }
}
