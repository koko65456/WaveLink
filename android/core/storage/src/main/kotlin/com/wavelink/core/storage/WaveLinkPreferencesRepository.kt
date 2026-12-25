package com.wavelink.core.storage

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.LatencyPreset
import com.wavelink.core.protocol.StreamMode
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

private val Context.waveLinkDataStore: DataStore<Preferences> by preferencesDataStore(name = "wavelink_settings")

data class WaveLinkSettings(
    val darkTheme: Boolean = true,
    val language: String = "system", // "system" | "en" | "ar"
    val autoReconnect: Boolean = true,
    val udpFallbackDiscovery: Boolean = true,
    val preferredMode: StreamMode = StreamMode.DESKTOP_TO_ANDROID,
    val audioConfig: AudioConfig = AudioConfig(),
    val verboseDiagnostics: Boolean = false
)

class WaveLinkPreferencesRepository(private val context: Context) {
    private object Keys {
        val DARK_THEME = booleanPreferencesKey("dark_theme")
        val LANGUAGE = stringPreferencesKey("language")
        val AUTO_RECONNECT = booleanPreferencesKey("auto_reconnect")
        val UDP_FALLBACK = booleanPreferencesKey("udp_fallback_discovery")
        val PREFERRED_MODE = stringPreferencesKey("preferred_mode")
        val SAMPLE_RATE = intPreferencesKey("sample_rate")
        val CHANNELS = intPreferencesKey("channels")
        val BITRATE_BPS = intPreferencesKey("bitrate_bps")
        val FRAME_DURATION_MS = intPreferencesKey("frame_duration_ms")
        val LATENCY_PRESET = stringPreferencesKey("latency_preset")
        val CUSTOM_BUFFER_MS = intPreferencesKey("custom_buffer_ms")
        val AUTO_BITRATE = booleanPreferencesKey("auto_bitrate")
        val VERBOSE_DIAGNOSTICS = booleanPreferencesKey("verbose_diagnostics")
    }

    val settingsFlow: Flow<WaveLinkSettings> = context.waveLinkDataStore.data.map { prefs ->
        val preset = runCatching {
            LatencyPreset.valueOf(prefs[Keys.LATENCY_PRESET] ?: LatencyPreset.BALANCED.name)
        }.getOrDefault(LatencyPreset.BALANCED)
        val mode = runCatching {
            StreamMode.valueOf(prefs[Keys.PREFERRED_MODE] ?: StreamMode.DESKTOP_TO_ANDROID.name)
        }.getOrDefault(StreamMode.DESKTOP_TO_ANDROID)
        val customBuf = prefs[Keys.CUSTOM_BUFFER_MS]?.takeIf { it in 10..300 }

        WaveLinkSettings(
            darkTheme = prefs[Keys.DARK_THEME] ?: true,
            language = prefs[Keys.LANGUAGE] ?: "system",
            autoReconnect = prefs[Keys.AUTO_RECONNECT] ?: true,
            udpFallbackDiscovery = prefs[Keys.UDP_FALLBACK] ?: true,
            preferredMode = mode,
            audioConfig = AudioConfig(
                sampleRate = prefs[Keys.SAMPLE_RATE] ?: 48000,
                channels = prefs[Keys.CHANNELS] ?: 2,
                bitrateBps = prefs[Keys.BITRATE_BPS] ?: 128000,
                frameDurationMs = prefs[Keys.FRAME_DURATION_MS] ?: 20,
                preset = preset,
                customBufferMs = if (preset == LatencyPreset.CUSTOM) customBuf ?: 50 else null,
                autoBitrate = prefs[Keys.AUTO_BITRATE] ?: true
            ),
            verboseDiagnostics = prefs[Keys.VERBOSE_DIAGNOSTICS] ?: false
        )
    }

    suspend fun updateAudioConfig(config: AudioConfig) {
        config.validate()
        context.waveLinkDataStore.edit { prefs ->
            prefs[Keys.SAMPLE_RATE] = config.sampleRate
            prefs[Keys.CHANNELS] = config.channels
            prefs[Keys.BITRATE_BPS] = config.bitrateBps
            prefs[Keys.FRAME_DURATION_MS] = config.frameDurationMs
            prefs[Keys.LATENCY_PRESET] = config.preset.name
            if (config.customBufferMs != null) {
                prefs[Keys.CUSTOM_BUFFER_MS] = config.customBufferMs!!
            } else {
                prefs.remove(Keys.CUSTOM_BUFFER_MS)
            }
            prefs[Keys.AUTO_BITRATE] = config.autoBitrate
        }
    }

    suspend fun setPreferredMode(mode: StreamMode) {
        context.waveLinkDataStore.edit { it[Keys.PREFERRED_MODE] = mode.name }
    }

    suspend fun setDarkTheme(enabled: Boolean) {
        context.waveLinkDataStore.edit { it[Keys.DARK_THEME] = enabled }
    }

    suspend fun setLanguage(lang: String) {
        context.waveLinkDataStore.edit { it[Keys.LANGUAGE] = lang }
    }

    suspend fun setAutoReconnect(enabled: Boolean) {
        context.waveLinkDataStore.edit { it[Keys.AUTO_RECONNECT] = enabled }
    }

    suspend fun setUdpFallback(enabled: Boolean) {
        context.waveLinkDataStore.edit { it[Keys.UDP_FALLBACK] = enabled }
    }

    suspend fun setVerboseDiagnostics(enabled: Boolean) {
        context.waveLinkDataStore.edit { it[Keys.VERBOSE_DIAGNOSTICS] = enabled }
    }
}
