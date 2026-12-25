package com.wavelink.app.ui

import android.media.projection.MediaProjection
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.wavelink.app.session.ActiveAndroidSessionState
import com.wavelink.app.session.PendingAndroidPairing
import com.wavelink.app.session.WaveLinkSessionManager
import com.wavelink.core.audio.AndroidAudioMetricsSnapshot
import com.wavelink.core.discovery.AndroidNetworkStatus
import com.wavelink.core.discovery.AutoDiscoveryService
import com.wavelink.core.discovery.DiscoveredDevice
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.StreamMode
import com.wavelink.core.security.AndroidIdentityStore
import com.wavelink.core.storage.TrustedDeviceDao
import com.wavelink.core.storage.TrustedDeviceEntity
import com.wavelink.core.storage.WaveLinkPreferencesRepository
import com.wavelink.core.storage.WaveLinkSettings
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import javax.inject.Inject

data class WaveLinkUiState(
    val localDeviceName: String = "Android",
    val localFingerprint: String = "",
    val scanning: Boolean = false,
    val networkStatus: AndroidNetworkStatus = AndroidNetworkStatus(),
    val discoveredDevices: List<DiscoveredDevice> = emptyList(),
    val trustedDevices: List<TrustedDeviceEntity> = emptyList(),
    val session: ActiveAndroidSessionState = ActiveAndroidSessionState(),
    val metrics: AndroidAudioMetricsSnapshot = AndroidAudioMetricsSnapshot(),
    val pendingPairing: PendingAndroidPairing? = null,
    val settings: WaveLinkSettings = WaveLinkSettings()
)

@HiltViewModel
class WaveLinkViewModel @Inject constructor(
    private val discoveryService: AutoDiscoveryService,
    private val sessionManager: WaveLinkSessionManager,
    private val trustedDeviceDao: TrustedDeviceDao,
    private val preferencesRepository: WaveLinkPreferencesRepository,
    private val identityStore: AndroidIdentityStore
) : ViewModel() {

    private val localIdentity = identityStore.loadOrCreate()

    private data class CoreFlows(
        val scanning: Boolean,
        val network: AndroidNetworkStatus,
        val devices: List<DiscoveredDevice>,
        val trusted: List<TrustedDeviceEntity>,
        val settings: WaveLinkSettings
    )

    private val coreFlows = combine(
        discoveryService.scanning,
        discoveryService.networkStatus,
        discoveryService.devices,
        trustedDeviceDao.observeAll(),
        preferencesRepository.settingsFlow
    ) { scanning, network, devices, trusted, settings ->
        discoveryService.udpFallbackEnabled = settings.udpFallbackDiscovery
        CoreFlows(scanning, network, devices, trusted, settings)
    }

    val uiState: StateFlow<WaveLinkUiState> = combine(
        coreFlows,
        sessionManager.sessionState,
        sessionManager.metricsState,
        sessionManager.pendingPairing
    ) { core, session, metrics, pairing ->
        WaveLinkUiState(
            localDeviceName = localIdentity.deviceName,
            localFingerprint = localIdentity.fingerprint,
            scanning = core.scanning,
            networkStatus = core.network,
            discoveredDevices = core.devices,
            trustedDevices = core.trusted,
            session = session,
            metrics = metrics,
            pendingPairing = pairing,
            settings = core.settings
        )
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), WaveLinkUiState())

    init {
        discoveryService.start()
    }

    override fun onCleared() {
        discoveryService.stop()
        super.onCleared()
    }

    fun refreshDiscovery() = discoveryService.forceRefresh()
    fun connectToDevice(device: DiscoveredDevice) = sessionManager.connect(device)
    fun submitPairingCode(code: String?) = sessionManager.submitPairingCode(code)
    fun startStreaming(mode: StreamMode, config: AudioConfig, projection: MediaProjection? = null) {
        viewModelScope.launch { preferencesRepository.setPreferredMode(mode) }
        sessionManager.startStreaming(mode, config, projection)
    }
    fun stopStreaming() = sessionManager.stopStreaming()
    fun disconnect() = sessionManager.disconnect()
    fun setVolume(volume: Float) = sessionManager.setVolume(volume)
    fun setGainDb(gainDb: Float) = sessionManager.setGainDb(gainDb)
    fun toggleMute() = sessionManager.toggleMute()
    fun toggleMicMute() = sessionManager.toggleMicMute()
    fun clearError() = sessionManager.clearError()

    fun updateAudioConfig(config: AudioConfig) = sessionManager.applyAudioConfig(config)

    fun setDarkTheme(enabled: Boolean) = viewModelScope.launch {
        preferencesRepository.setDarkTheme(enabled)
    }

    fun setLanguage(lang: String) = viewModelScope.launch {
        preferencesRepository.setLanguage(lang)
    }

    fun setAutoReconnect(enabled: Boolean) = viewModelScope.launch {
        preferencesRepository.setAutoReconnect(enabled)
    }

    fun setUdpFallback(enabled: Boolean) = viewModelScope.launch {
        preferencesRepository.setUdpFallback(enabled)
    }

    fun renameTrustedDevice(deviceId: String, alias: String) = viewModelScope.launch {
        trustedDeviceDao.rename(deviceId, alias.trim().ifBlank { null })
    }

    fun setTrustedAutoConnect(deviceId: String, enabled: Boolean) = viewModelScope.launch {
        trustedDeviceDao.setAutoConnect(deviceId, enabled)
    }

    fun revokeTrustedDevice(deviceId: String) = viewModelScope.launch {
        trustedDeviceDao.revoke(deviceId)
    }

    fun removeTrustedDevice(deviceId: String) = viewModelScope.launch {
        trustedDeviceDao.delete(deviceId)
    }
}
