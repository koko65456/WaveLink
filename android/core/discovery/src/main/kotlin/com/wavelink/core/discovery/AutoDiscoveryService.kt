package com.wavelink.core.discovery

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import com.wavelink.core.protocol.Capability
import com.wavelink.core.protocol.DeviceAvailability
import com.wavelink.core.protocol.DiscoverPayload
import com.wavelink.core.protocol.DiscoverResponsePayload
import com.wavelink.core.protocol.DiscoveryFrame
import com.wavelink.core.protocol.DiscoveryHeader
import com.wavelink.core.protocol.MessageType
import com.wavelink.core.protocol.Platform
import com.wavelink.core.protocol.ProtocolConstants
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.MulticastSocket
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap

enum class DiscoverySource { MDNS, UDP_FALLBACK }

data class DiscoveredDevice(
    val deviceId: String,
    val deviceName: String,
    val platform: Platform,
    val appVersion: String,
    val protocolVersion: Int,
    val capabilities: List<Capability>,
    val address: String,
    val controlPort: Int,
    val identityFingerprint: String,
    val availability: DeviceAvailability,
    val discoveredVia: DiscoverySource,
    val lastSeenMs: Long
)

data class AndroidNetworkStatus(
    val connected: Boolean = false,
    val isWifi: Boolean = false,
    val isEthernet: Boolean = false,
    val vpnActive: Boolean = false,
    val diagnosticIpv4: String? = null,
    val linkSpeedMbps: Int? = null,
    val rssiDbm: Int? = null,
    val warning: String? = null
)

data class LocalAndroidDiscoveryProfile(
    val deviceId: String,
    val deviceName: String,
    val appVersion: String,
    val controlPort: Int,
    val identityFingerprint: String,
    val capabilities: List<Capability> = listOf(
        Capability.PLAY,
        Capability.MIC_CAP,
        Capability.APP_CAP,
        Capability.DUPLEX
    )
)

/**
 * Pure deduplicating discovery registry for unit testing & live service state.
 */
class DiscoveryRegistry(private val localDeviceId: String) {
    private val peers = ConcurrentHashMap<String, Pair<DiscoveredDevice, String?>>()
    private val activeNonces = ConcurrentHashMap<String, Long>()
    private val rateLimits = ConcurrentHashMap<String, MutableList<Long>>()

    fun registerProbeNonce(nonce: String, nowMs: Long) {
        activeNonces.entries.removeIf { nowMs - it.value > 10_000L }
        activeNonces[nonce] = nowMs
    }

    fun validateProbeNonce(nonce: String, nowMs: Long): Boolean {
        activeNonces.entries.removeIf { nowMs - it.value > 10_000L }
        return activeNonces.containsKey(nonce)
    }

    @Synchronized
    fun checkRateLimit(sourceIp: String, nowMs: Long): Boolean {
        val list = rateLimits.getOrPut(sourceIp) { mutableListOf() }
        list.removeAll { nowMs - it > 1_000L }
        if (list.size >= 10) return false
        list.add(nowMs)
        return true
    }

    fun upsert(device: DiscoveredDevice, nsdServiceName: String? = null): Boolean {
        if (device.deviceId == localDeviceId) return false
        if (device.protocolVersion != ProtocolConstants.PROTOCOL_VERSION) return false
        val mergedName = nsdServiceName ?: peers[device.deviceId]?.second
        peers[device.deviceId] = device to mergedName
        return true
    }

    fun removeByNsdName(serviceName: String): Boolean {
        val key = peers.entries.firstOrNull { it.value.second == serviceName }?.key ?: return false
        return peers.remove(key) != null
    }

    fun pruneStale(ttlMs: Long, nowMs: Long): Int {
        var removed = 0
        val iter = peers.entries.iterator()
        while (iter.hasNext()) {
            val entry = iter.next()
            if (nowMs - entry.value.first.lastSeenMs > ttlMs) {
                iter.remove()
                removed++
            }
        }
        return removed
    }

    fun snapshot(): List<DiscoveredDevice> =
        peers.values.map { it.first }.sortedBy { it.deviceName.lowercase() }

    fun clear() {
        peers.clear()
    }
}

/**
 * Automatic zero-configuration discovery service for Android:
 * - Android NsdManager discovery + registration (`_wavelink._tcp.`)
 * - Proper WifiManager.MulticastLock lifecycle management
 * - ConnectivityManager.NetworkCallback monitoring and reconnect recovery
 * - Controlled UDP fallback discovery (`239.255.48.20:48201` + LAN broadcast)
 */
class AutoDiscoveryService(
    private val context: Context,
    private val profileProvider: () -> LocalAndroidDiscoveryProfile
) {
    companion object {
        private const val DEVICE_TTL_MS = 20_000L
        private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as NsdManager
    private val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
    private val connectivityManager = context.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager

    private val registry = DiscoveryRegistry(profileProvider().deviceId)
    private val secureRandom = SecureRandom()

    private val _devices = MutableStateFlow<List<DiscoveredDevice>>(emptyList())
    val devices: StateFlow<List<DiscoveredDevice>> = _devices.asStateFlow()

    private val _networkStatus = MutableStateFlow(AndroidNetworkStatus())
    val networkStatus: StateFlow<AndroidNetworkStatus> = _networkStatus.asStateFlow()

    private val _scanning = MutableStateFlow(false)
    val scanning: StateFlow<Boolean> = _scanning.asStateFlow()

    @Volatile
    var udpFallbackEnabled: Boolean = true

    private var multicastLock: WifiManager.MulticastLock? = null
    private var discoveryListener: NsdManager.DiscoveryListener? = null
    private var registrationListener: NsdManager.RegistrationListener? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var udpSocket: DatagramSocket? = null
    private var backgroundJobs = mutableListOf<Job>()

    @Synchronized
    fun start() {
        if (_scanning.value) return
        _scanning.value = true

        acquireMulticastLock()
        registerNetworkCallback()
        updateCurrentNetworkStatus()
        startNsdDiscovery()
        registerNsdService()
        startUdpFallback()
        startStalePruner()
    }

    @Synchronized
    fun stop() {
        if (!_scanning.value) return
        _scanning.value = false

        backgroundJobs.forEach { it.cancel() }
        backgroundJobs.clear()

        runCatching { udpSocket?.close() }
        udpSocket = null

        stopNsdDiscovery()
        unregisterNsdService()
        unregisterNetworkCallback()
        releaseMulticastLock()
    }

    fun forceRefresh() {
        if (!_scanning.value) {
            start()
            return
        }
        updateCurrentNetworkStatus()
        stopNsdDiscovery()
        startNsdDiscovery()
    }

    private fun acquireMulticastLock() {
        runCatching {
            if (multicastLock == null) {
                multicastLock = wifiManager.createMulticastLock("wavelink-mdns-lock").apply {
                    setReferenceCounted(false)
                }
            }
            if (multicastLock?.isHeld == false) {
                multicastLock?.acquire()
            }
        }
    }

    private fun releaseMulticastLock() {
        runCatching {
            if (multicastLock?.isHeld == true) {
                multicastLock?.release()
            }
        }
    }

    private fun registerNetworkCallback() {
        val req = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED)
            .build()
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                updateCurrentNetworkStatus()
                // Recover discovery automatically when Wi-Fi reconnects
                scope.launch {
                    delay(500)
                    if (_scanning.value) {
                        stopNsdDiscovery()
                        startNsdDiscovery()
                    }
                }
            }

            override fun onLost(network: Network) {
                updateCurrentNetworkStatus()
            }

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                updateCurrentNetworkStatus()
            }

            override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                updateCurrentNetworkStatus()
            }
        }
        networkCallback = cb
        runCatching { connectivityManager.registerNetworkCallback(req, cb) }
    }

    private fun unregisterNetworkCallback() {
        networkCallback?.let { runCatching { connectivityManager.unregisterNetworkCallback(it) } }
        networkCallback = null
    }

    private fun updateCurrentNetworkStatus() {
        val activeNet = connectivityManager.activeNetwork
        val caps = activeNet?.let { connectivityManager.getNetworkCapabilities(it) }
        val linkProps = activeNet?.let { connectivityManager.getLinkProperties(it) }

        val isWifi = caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
        val isEth = caps?.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) == true
        val isVpn = caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        val connected = isWifi || isEth

        val ipv4 = linkProps?.linkAddresses
            ?.mapNotNull { it.address as? Inet4Address }
            ?.firstOrNull { !it.isLoopbackAddress }
            ?.hostAddress

        @Suppress("DEPRECATION")
        val wifiInfo = runCatching { wifiManager.connectionInfo }.getOrNull()
        val linkSpeed = wifiInfo?.linkSpeed?.takeIf { it > 0 }
        val rssi = wifiInfo?.rssi?.takeIf { it in -120..-1 }

        val warning = when {
            !connected -> "Wi-Fi is disconnected. Connect to the same local Wi-Fi network as your computer."
            isVpn -> "VPN detected. If your computer does not appear, enable local network / LAN bypass in your VPN."
            else -> null
        }

        _networkStatus.value = AndroidNetworkStatus(
            connected = connected,
            isWifi = isWifi,
            isEthernet = isEth,
            vpnActive = isVpn,
            diagnosticIpv4 = ipv4,
            linkSpeedMbps = linkSpeed,
            rssiDbm = rssi,
            warning = warning
        )
    }

    private fun startNsdDiscovery() {
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) {}
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                runCatching { nsdManager.stopServiceDiscovery(this) }
            }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                if (!serviceInfo.serviceType.contains("_wavelink")) return
                resolveNsdService(serviceInfo)
            }

            override fun onServiceLost(serviceInfo: NsdServiceInfo) {
                if (registry.removeByNsdName(serviceInfo.serviceName)) {
                    _devices.value = registry.snapshot()
                }
            }
        }
        discoveryListener = listener
        runCatching {
            nsdManager.discoverServices(
                ProtocolConstants.MDNS_SERVICE_TYPE,
                NsdManager.PROTOCOL_DNS_SD,
                listener
            )
        }
    }

    private fun resolveNsdService(info: NsdServiceInfo) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            runCatching {
                nsdManager.registerServiceInfoCallback(
                    info,
                    { it.run() },
                    object : NsdManager.ServiceInfoCallback {
                        override fun onServiceInfoCallbackRegistrationFailed(errorCode: Int) {}
                        override fun onServiceUpdated(serviceInfo: NsdServiceInfo) {
                            handleResolvedNsdInfo(serviceInfo)
                            runCatching { nsdManager.unregisterServiceInfoCallback(this) }
                        }
                        override fun onServiceLost() {}
                        override fun onServiceInfoCallbackUnregistered() {}
                    }
                )
            }
        } else {
            @Suppress("DEPRECATION")
            runCatching {
                nsdManager.resolveService(info, object : NsdManager.ResolveListener {
                    override fun onResolveFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {}
                    override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
                        handleResolvedNsdInfo(serviceInfo)
                    }
                })
            }
        }
    }

    private fun handleResolvedNsdInfo(info: NsdServiceInfo) {
        val attrs = info.attributes
        fun txt(key: String): String? = attrs[key]?.toString(Charsets.UTF_8)

        val deviceId = txt("id") ?: return
        val deviceName = txt("name") ?: info.serviceName
        val platform = Platform.fromTxtStr(txt("platform")) ?: return
        val proto = txt("proto")?.toIntOrNull() ?: return
        val appVer = txt("ver") ?: "0.1.0"
        val fp = txt("fp") ?: ""
        val status = DeviceAvailability.fromTxtStr(txt("status"))
        val caps = txt("caps")
            ?.split(",")
            ?.mapNotNull { Capability.fromTxtToken(it) }
            ?: emptyList()

        val hostAddr = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            info.hostAddresses.firstOrNull { it is Inet4Address && !it.isLoopbackAddress }
                ?: info.hostAddresses.firstOrNull { !it.isLoopbackAddress }
        } else {
            @Suppress("DEPRECATION")
            info.host
        } ?: return

        val device = DiscoveredDevice(
            deviceId = deviceId,
            deviceName = deviceName,
            platform = platform,
            appVersion = appVer,
            protocolVersion = proto,
            capabilities = caps,
            address = hostAddr.hostAddress ?: return,
            controlPort = info.port,
            identityFingerprint = fp,
            availability = status,
            discoveredVia = DiscoverySource.MDNS,
            lastSeenMs = System.currentTimeMillis()
        )
        if (registry.upsert(device, info.serviceName)) {
            _devices.value = registry.snapshot()
        }
    }

    private fun registerNsdService() {
        val profile = profileProvider()
        val shortId = profile.deviceId.filter { it.isLetterOrDigit() }.take(8)
        val info = NsdServiceInfo().apply {
            serviceName = "wavelink-android-$shortId"
            serviceType = ProtocolConstants.MDNS_SERVICE_TYPE
            port = profile.controlPort
            setAttribute("id", profile.deviceId)
            setAttribute("name", profile.deviceName.take(64))
            setAttribute("platform", Platform.ANDROID.asTxtStr())
            setAttribute("ver", profile.appVersion)
            setAttribute("proto", ProtocolConstants.PROTOCOL_VERSION.toString())
            setAttribute("caps", profile.capabilities.joinToString(",") { it.asTxtToken() })
            setAttribute("fp", profile.identityFingerprint)
            setAttribute("status", "avail")
        }
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(serviceInfo: NsdServiceInfo) {}
            override fun onRegistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {}
            override fun onServiceUnregistered(serviceInfo: NsdServiceInfo) {}
            override fun onUnregistrationFailed(serviceInfo: NsdServiceInfo, errorCode: Int) {}
        }
        registrationListener = listener
        runCatching {
            nsdManager.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
        }
    }

    private fun stopNsdDiscovery() {
        discoveryListener?.let { runCatching { nsdManager.stopServiceDiscovery(it) } }
        discoveryListener = null
    }

    private fun unregisterNsdService() {
        registrationListener?.let { runCatching { nsdManager.unregisterService(it) } }
        registrationListener = null
    }

    private fun startUdpFallback() {
        val sock = runCatching {
            MulticastSocket(null).apply {
                reuseAddress = true
                broadcast = true
                timeToLive = 1
                bind(InetSocketAddress(ProtocolConstants.DISCOVERY_UDP_PORT))
                runCatching {
                    @Suppress("DEPRECATION")
                    joinGroup(InetAddress.getByName(ProtocolConstants.DISCOVERY_MULTICAST_V4))
                }
            }
        }.getOrElse {
            runCatching {
                DatagramSocket().apply { broadcast = true }
            }.getOrNull()
        } ?: return

        udpSocket = sock

        // Receiver coroutine
        backgroundJobs += scope.launch {
            val buf = ByteArray(ProtocolConstants.MAX_DISCOVERY_PAYLOAD_LEN + 64)
            var replySeq = 1
            while (isActive && _scanning.value) {
                val packet = DatagramPacket(buf, buf.size)
                val ok = runCatching { sock.receive(packet) }.isSuccess
                if (!ok) continue
                if (!udpFallbackEnabled) continue

                val srcIp = packet.address.hostAddress ?: continue
                val now = System.currentTimeMillis()
                if (!registry.checkRateLimit(srcIp, now)) continue

                val frame = runCatching { DiscoveryFrame.decode(packet.data, packet.length) }.getOrNull()
                    ?: continue
                val profile = profileProvider()

                when (frame.header.msgType) {
                    MessageType.DISCOVER -> {
                        val req = runCatching {
                            json.decodeFromString<DiscoverPayload>(frame.payload.toString(Charsets.UTF_8))
                        }.getOrNull() ?: continue
                        if (req.protocol != ProtocolConstants.PROTOCOL_IDENTIFIER ||
                            req.protocolVersion != ProtocolConstants.PROTOCOL_VERSION ||
                            req.deviceId == profile.deviceId ||
                            req.nonce.length < 16
                        ) continue

                        val resp = DiscoverResponsePayload(
                            deviceId = profile.deviceId,
                            deviceName = profile.deviceName,
                            platform = Platform.ANDROID,
                            appVersion = profile.appVersion,
                            capabilities = profile.capabilities,
                            controlPort = profile.controlPort,
                            identityFingerprint = profile.identityFingerprint,
                            status = "avail",
                            nonce = req.nonce
                        )
                        val payload = json.encodeToString(DiscoverResponsePayload.serializer(), resp)
                            .toByteArray(Charsets.UTF_8)
                        val replyBytes = DiscoveryFrame(
                            DiscoveryHeader(msgType = MessageType.DISCOVER_RESPONSE, sequence = replySeq++, payloadLen = payload.size),
                            payload
                        ).encode()
                        runCatching {
                            sock.send(DatagramPacket(replyBytes, replyBytes.size, packet.address, packet.port))
                        }
                    }

                    MessageType.DISCOVER_RESPONSE -> {
                        val resp = runCatching {
                            json.decodeFromString<DiscoverResponsePayload>(frame.payload.toString(Charsets.UTF_8))
                        }.getOrNull() ?: continue
                        if (resp.protocol != ProtocolConstants.PROTOCOL_IDENTIFIER ||
                            resp.protocolVersion != ProtocolConstants.PROTOCOL_VERSION
                        ) continue
                        if (!registry.validateProbeNonce(resp.nonce, now)) continue

                        val dev = DiscoveredDevice(
                            deviceId = resp.deviceId,
                            deviceName = resp.deviceName,
                            platform = resp.platform,
                            appVersion = resp.appVersion,
                            protocolVersion = resp.protocolVersion,
                            capabilities = resp.capabilities,
                            address = srcIp,
                            controlPort = resp.controlPort,
                            identityFingerprint = resp.identityFingerprint,
                            availability = DeviceAvailability.fromTxtStr(resp.status),
                            discoveredVia = DiscoverySource.UDP_FALLBACK,
                            lastSeenMs = now
                        )
                        if (registry.upsert(dev)) {
                            _devices.value = registry.snapshot()
                        }
                    }

                    else -> {}
                }
            }
        }

        // Controlled periodic probe coroutine (every 4 seconds)
        backgroundJobs += scope.launch {
            var seq = 1
            val multicastAddr = InetAddress.getByName(ProtocolConstants.DISCOVERY_MULTICAST_V4)
            val broadcastAddr = InetAddress.getByName("255.255.255.255")
            while (isActive && _scanning.value) {
                if (udpFallbackEnabled && _networkStatus.value.connected) {
                    val nonceBytes = ByteArray(16).also { secureRandom.nextBytes(it) }
                    val nonce = nonceBytes.joinToString("") { String.format(java.util.Locale.US, "%02x", it) }
                    registry.registerProbeNonce(nonce, System.currentTimeMillis())

                    val profile = profileProvider()
                    val probe = DiscoverPayload(
                        deviceId = profile.deviceId,
                        servicePort = profile.controlPort,
                        nonce = nonce
                    )
                    val payload = json.encodeToString(DiscoverPayload.serializer(), probe)
                        .toByteArray(Charsets.UTF_8)
                    val bytes = DiscoveryFrame(
                        DiscoveryHeader(msgType = MessageType.DISCOVER, sequence = seq++, payloadLen = payload.size),
                        payload
                    ).encode()

                    runCatching {
                        sock.send(DatagramPacket(bytes, bytes.size, multicastAddr, ProtocolConstants.DISCOVERY_UDP_PORT))
                    }
                    runCatching {
                        sock.send(DatagramPacket(bytes, bytes.size, broadcastAddr, ProtocolConstants.DISCOVERY_UDP_PORT))
                    }
                }
                delay(4_000L)
            }
        }
    }

    private fun startStalePruner() {
        backgroundJobs += scope.launch {
            while (isActive && _scanning.value) {
                delay(3_000L)
                if (registry.pruneStale(DEVICE_TTL_MS, System.currentTimeMillis()) > 0) {
                    _devices.value = registry.snapshot()
                }
            }
        }
    }
}
