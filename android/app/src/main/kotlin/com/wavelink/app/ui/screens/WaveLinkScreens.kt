package com.wavelink.app.ui.screens

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.VolumeOff
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Analytics
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Devices
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.LinkOff
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.MicOff
import androidx.compose.material.icons.filled.NetworkCheck
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Smartphone
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Wifi
import androidx.compose.material.icons.filled.WifiOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import com.wavelink.app.session.ConnectionPhase
import com.wavelink.app.ui.WaveLinkUiState
import com.wavelink.app.ui.WaveLinkViewModel
import com.wavelink.app.ui.theme.AmberStatus
import com.wavelink.app.ui.theme.EmeraldStatus
import com.wavelink.app.ui.theme.RoseError
import com.wavelink.app.ui.theme.WavePurple400
import com.wavelink.app.ui.theme.WavePurple600
import com.wavelink.core.discovery.DiscoveredDevice
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.DeviceAvailability
import com.wavelink.core.protocol.LatencyPreset
import com.wavelink.core.protocol.Platform
import com.wavelink.core.protocol.ProtocolConstants
import com.wavelink.core.protocol.StreamMode
import java.util.Locale

object Routes {
    const val HOME = "home"
    const val NEARBY_DEVICES = "nearby_devices"
    const val CONNECTED_DEVICE = "connected_device"
    const val SETTINGS_HUB = "settings_hub"
    const val AUDIO_SETTINGS = "audio_settings"
    const val NETWORK_SETTINGS = "network_settings"
    const val TRUSTED_DEVICES = "trusted_devices"
    const val PERMISSIONS = "permissions"
    const val DIAGNOSTICS = "diagnostics"
    const val ABOUT = "about"
}

@Composable
fun WaveLinkAppRoot(
    uiState: WaveLinkUiState,
    viewModel: WaveLinkViewModel,
    onRequestMicPermission: () -> Unit,
    onRequestNotificationPermission: () -> Unit,
    onRequestNearbyWifiPermission: () -> Unit,
    onRequestMediaProjectionForModeC: (AudioConfig) -> Unit
) {
    val layoutDir = when (uiState.settings.language) {
        "ar" -> LayoutDirection.Rtl
        "en" -> LayoutDirection.Ltr
        else -> if (Locale.getDefault().language == "ar") LayoutDirection.Rtl else LayoutDirection.Ltr
    }

    CompositionLocalProvider(LocalLayoutDirection provides layoutDir) {
        val navController = rememberNavController()
        val backStack by navController.currentBackStackEntryAsState()
        val currentRoute = backStack?.destination?.route ?: Routes.HOME

        val bottomTabs = listOf(
            Triple(Routes.HOME, "Home", Icons.Default.Home),
            Triple(Routes.NEARBY_DEVICES, "Devices", Icons.Default.Devices),
            Triple(Routes.CONNECTED_DEVICE, "Session", Icons.Default.GraphicEq),
            Triple(Routes.SETTINGS_HUB, "Settings", Icons.Default.Settings)
        )

        Scaffold(
            bottomBar = {
                if (currentRoute in bottomTabs.map { it.first }) {
                    NavigationBar(containerColor = MaterialTheme.colorScheme.surface) {
                        bottomTabs.forEach { (route, label, icon) ->
                            NavigationBarItem(
                                selected = currentRoute == route,
                                onClick = {
                                    navController.navigate(route) {
                                        popUpTo(Routes.HOME) { saveState = true }
                                        launchSingleTop = true
                                        restoreState = true
                                    }
                                },
                                icon = { Icon(icon, contentDescription = label) },
                                label = { Text(label) }
                            )
                        }
                    }
                }
            }
        ) { innerPadding ->
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
            ) {
                NavHost(navController = navController, startDestination = Routes.HOME) {
                    composable(Routes.HOME) {
                        HomeScreen(
                            state = uiState,
                            onRefresh = viewModel::refreshDiscovery,
                            onConnect = viewModel::connectToDevice,
                            onDisconnect = viewModel::disconnect,
                            onVolumeChange = viewModel::setVolume,
                            onToggleMute = viewModel::toggleMute,
                            onOpenSettings = { navController.navigate(Routes.SETTINGS_HUB) },
                            onOpenSession = { navController.navigate(Routes.CONNECTED_DEVICE) },
                            onClearError = viewModel::clearError
                        )
                    }
                    composable(Routes.NEARBY_DEVICES) {
                        NearbyDevicesScreen(
                            state = uiState,
                            onRefresh = viewModel::refreshDiscovery,
                            onConnect = viewModel::connectToDevice
                        )
                    }
                    composable(Routes.CONNECTED_DEVICE) {
                        ConnectedDeviceScreen(
                            state = uiState,
                            onStartMode = { mode ->
                                if (mode == StreamMode.ANDROID_AUDIO_TO_DESKTOP) {
                                    onRequestMediaProjectionForModeC(uiState.settings.audioConfig)
                                } else {
                                    if (mode == StreamMode.ANDROID_MIC_TO_DESKTOP || mode == StreamMode.TWO_WAY) {
                                        onRequestMicPermission()
                                    }
                                    viewModel.startStreaming(mode, uiState.settings.audioConfig)
                                }
                            },
                            onStopStream = viewModel::stopStreaming,
                            onDisconnect = viewModel::disconnect,
                            onVolumeChange = viewModel::setVolume,
                            onGainChange = viewModel::setGainDb,
                            onToggleMute = viewModel::toggleMute,
                            onToggleMicMute = viewModel::toggleMicMute,
                            onOpenDiagnostics = { navController.navigate(Routes.DIAGNOSTICS) }
                        )
                    }
                    composable(Routes.SETTINGS_HUB) {
                        SettingsHubScreen(
                            state = uiState,
                            onNavigate = { navController.navigate(it) },
                            onToggleDarkTheme = viewModel::setDarkTheme,
                            onSelectLanguage = viewModel::setLanguage
                        )
                    }
                    composable(Routes.AUDIO_SETTINGS) {
                        AudioSettingsScreen(
                            config = uiState.settings.audioConfig,
                            onBack = { navController.popBackStack() },
                            onSave = viewModel::updateAudioConfig
                        )
                    }
                    composable(Routes.NETWORK_SETTINGS) {
                        NetworkSettingsScreen(
                            state = uiState,
                            onBack = { navController.popBackStack() },
                            onToggleAutoReconnect = viewModel::setAutoReconnect,
                            onToggleUdpFallback = viewModel::setUdpFallback
                        )
                    }
                    composable(Routes.TRUSTED_DEVICES) {
                        TrustedDevicesScreen(
                            state = uiState,
                            onBack = { navController.popBackStack() },
                            onRename = viewModel::renameTrustedDevice,
                            onSetAutoConnect = viewModel::setTrustedAutoConnect,
                            onRevoke = viewModel::revokeTrustedDevice,
                            onRemove = viewModel::removeTrustedDevice
                        )
                    }
                    composable(Routes.PERMISSIONS) {
                        PermissionsScreen(
                            onBack = { navController.popBackStack() },
                            onRequestMic = onRequestMicPermission,
                            onRequestNotif = onRequestNotificationPermission,
                            onRequestNearbyWifi = onRequestNearbyWifiPermission
                        )
                    }
                    composable(Routes.DIAGNOSTICS) {
                        DiagnosticsScreen(
                            state = uiState,
                            onBack = { navController.popBackStack() }
                        )
                    }
                    composable(Routes.ABOUT) {
                        AboutScreen(
                            state = uiState,
                            onBack = { navController.popBackStack() }
                        )
                    }
                }
            }
        }

        // 6-digit Pairing Verification Dialog
        uiState.pendingPairing?.let { pairing ->
            var codeInput by remember(pairing.peerName) { mutableStateOf("") }
            AlertDialog(
                onDismissRequest = { viewModel.submitPairingCode(null) },
                icon = { Icon(Icons.Default.VerifiedUser, contentDescription = null, tint = WavePurple400) },
                title = { Text("Pair with ${pairing.peerName}") },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(
                            "Enter the 6-digit pairing code shown on ${pairing.peerName} and confirm the security code matches.",
                            style = MaterialTheme.typography.bodySmall
                        )
                        Text(
                            "Security Verification (SAS): ${pairing.sasCode}",
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.SemiBold,
                            color = WavePurple400
                        )
                        OutlinedTextField(
                            value = codeInput,
                            onValueChange = { if (it.length <= 6 && it.all(Char::isDigit)) codeInput = it },
                            label = { Text("6-Digit Code") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                },
                confirmButton = {
                    Button(
                        enabled = codeInput.length == 6,
                        onClick = { viewModel.submitPairingCode(codeInput) }
                    ) { Text("Verify & Pair") }
                },
                dismissButton = {
                    TextButton(onClick = { viewModel.submitPairingCode(null) }) { Text("Cancel") }
                }
            )
        }
    }
}

@Composable
private fun WaveLinkBadgeLogo() {
    Box(
        modifier = Modifier
            .size(38.dp)
            .clip(RoundedCornerShape(11.dp))
            .background(Brush.linearGradient(listOf(WavePurple400, WavePurple600))),
        contentAlignment = Alignment.Center
    ) {
        Icon(Icons.Default.GraphicEq, contentDescription = "WaveLink", tint = Color.White, modifier = Modifier.size(22.dp))
    }
}

@Composable
private fun HomeScreen(
    state: WaveLinkUiState,
    onRefresh: () -> Unit,
    onConnect: (DiscoveredDevice) -> Unit,
    onDisconnect: () -> Unit,
    onVolumeChange: (Float) -> Unit,
    onToggleMute: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenSession: () -> Unit,
    onClearError: () -> Unit
) {
    LazyColumn(
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        // Header
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    WaveLinkBadgeLogo()
                    Column {
                        Text("WaveLink", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
                        Text(
                            "Your Sound. Everywhere.",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(
                        imageVector = if (state.networkStatus.connected) Icons.Default.Wifi else Icons.Default.WifiOff,
                        contentDescription = "Network",
                        tint = if (state.networkStatus.connected) EmeraldStatus else RoseError,
                        modifier = Modifier.size(20.dp)
                    )
                    Spacer(Modifier.width(4.dp))
                    IconButton(onClick = onOpenSettings) {
                        Icon(Icons.Default.Settings, contentDescription = "Settings")
                    }
                }
            }
        }

        // Network or Error banner
        val warningText = state.session.errorMessage ?: state.networkStatus.warning
        if (warningText != null) {
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = RoseError.copy(alpha = 0.14f)),
                    shape = RoundedCornerShape(14.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(14.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(warningText, color = RoseError, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                        if (state.session.errorMessage != null) {
                            TextButton(onClick = onClearError) { Text("Dismiss") }
                        }
                    }
                }
            }
        }

        // Connected Device Card (when connected/streaming)
        if (state.session.phase != ConnectionPhase.DISCONNECTED && state.session.peerDevice != null) {
            item {
                val peer = state.session.peerDevice
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    shape = RoundedCornerShape(18.dp),
                    modifier = Modifier
                        .fillMaxWidth()
                        .border(1.dp, WavePurple400.copy(alpha = 0.4f), RoundedCornerShape(18.dp))
                        .clickable { onOpenSession() }
                ) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column {
                                Text(peer.deviceName, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                                Text(
                                    "${state.session.phase.name} • ${formatStreamMode(state.session.mode)}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = WavePurple400
                                )
                            }
                            OutlinedButton(
                                onClick = onDisconnect,
                                colors = ButtonDefaults.outlinedButtonColors(contentColor = RoseError)
                            ) {
                                Icon(Icons.Default.LinkOff, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Disconnect")
                            }
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Text(
                                "${state.session.audioConfig.sampleRate / 1000} kHz • ${state.session.audioConfig.bitrateBps / 1000} kbps",
                                style = MaterialTheme.typography.labelMedium,
                                fontFamily = FontFamily.Monospace
                            )
                            Text(
                                if (state.metrics.latencyMs > 0f) "%.1f ms".format(state.metrics.latencyMs) else "Measuring…",
                                style = MaterialTheme.typography.labelMedium,
                                fontFamily = FontFamily.Monospace,
                                color = EmeraldStatus
                            )
                        }

                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(onClick = onToggleMute) {
                                Icon(
                                    if (state.session.muted) Icons.AutoMirrored.Filled.VolumeOff else Icons.AutoMirrored.Filled.VolumeUp,
                                    contentDescription = "Mute",
                                    tint = if (state.session.muted) RoseError else WavePurple400
                                )
                            }
                            Slider(
                                value = state.session.volume,
                                onValueChange = onVolumeChange,
                                valueRange = 0f..2f,
                                modifier = Modifier.weight(1f)
                            )
                            Text("${(state.session.volume * 100).toInt()}%", fontFamily = FontFamily.Monospace, fontSize = 12.sp)
                        }
                    }
                }
            }
        }

        // Nearby Devices Header
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Nearby Devices", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    if (state.scanning) {
                        CircularProgressIndicator(modifier = Modifier.size(14.dp), strokeWidth = 2.dp)
                    }
                }
                IconButton(onClick = onRefresh) {
                    Icon(Icons.Default.Refresh, contentDescription = "Refresh")
                }
            }
        }

        if (state.discoveredDevices.isEmpty()) {
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Icon(Icons.Default.Wifi, contentDescription = null, tint = WavePurple400, modifier = Modifier.size(32.dp))
                        Text("Scanning local network…", fontWeight = FontWeight.Medium)
                        Text(
                            "Open WaveLink Desktop on a computer connected to the same Wi-Fi/LAN network. Devices appear automatically without entering an IP address.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
            }
        } else {
            items(state.discoveredDevices, key = { it.deviceId }) { device ->
                DeviceCard(
                    device = device,
                    isConnected = state.session.peerDevice?.deviceId == device.deviceId,
                    isConnecting = state.session.phase == ConnectionPhase.CONNECTING && state.session.peerDevice?.deviceId == device.deviceId,
                    onConnect = { onConnect(device) }
                )
            }
        }
    }
}

@Composable
private fun DeviceCard(
    device: DiscoveredDevice,
    isConnected: Boolean,
    isConnecting: Boolean,
    onConnect: () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                modifier = Modifier.weight(1f)
            ) {
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.primaryContainer),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        if (device.platform == Platform.ANDROID) Icons.Default.Smartphone else Icons.Default.Computer,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onPrimaryContainer
                    )
                }
                Column {
                    Text(device.deviceName, fontWeight = FontWeight.SemiBold)
                    Text(
                        "${device.platform.name} • ${device.availability.name} • ${device.discoveredVia.name}",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
            }

            Button(
                onClick = onConnect,
                enabled = !isConnecting && device.availability != DeviceAvailability.BUSY
            ) {
                Text(
                    when {
                        isConnected -> "Connected"
                        isConnecting -> "Connecting…"
                        else -> "Connect"
                    }
                )
            }
        }
    }
}

@Composable
private fun NearbyDevicesScreen(
    state: WaveLinkUiState,
    onRefresh: () -> Unit,
    onConnect: (DiscoveredDevice) -> Unit
) {
    LazyColumn(
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column {
                    Text("Nearby Devices", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
                    Text(
                        if (state.scanning) "AutoDiscoveryService active (mDNS + UDP fallback)" else "Paused",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
                IconButton(onClick = onRefresh) { Icon(Icons.Default.Refresh, contentDescription = "Refresh") }
            }
        }
        items(state.discoveredDevices, key = { it.deviceId }) { dev ->
            DeviceCard(
                device = dev,
                isConnected = state.session.peerDevice?.deviceId == dev.deviceId,
                isConnecting = state.session.phase == ConnectionPhase.CONNECTING && state.session.peerDevice?.deviceId == dev.deviceId,
                onConnect = { onConnect(dev) }
            )
        }
    }
}

@Composable
private fun ConnectedDeviceScreen(
    state: WaveLinkUiState,
    onStartMode: (StreamMode) -> Unit,
    onStopStream: () -> Unit,
    onDisconnect: () -> Unit,
    onVolumeChange: (Float) -> Unit,
    onGainChange: (Float) -> Unit,
    onToggleMute: () -> Unit,
    onToggleMicMute: () -> Unit,
    onOpenDiagnostics: () -> Unit
) {
    var showModeCExplanation by remember { mutableStateOf(false) }

    if (showModeCExplanation) {
        AlertDialog(
            onDismissRequest = { showModeCExplanation = false },
            title = { Text("Android Playback Capture Consent") },
            text = {
                Text(
                    "WaveLink uses Android MediaProjection + AudioPlaybackCapture to stream playback audio to your computer. " +
                        "Android strictly blocks DRM-protected content and apps that disable audio capture; only permitted audio will be captured."
                )
            },
            confirmButton = {
                Button(onClick = {
                    showModeCExplanation = false
                    onStartMode(StreamMode.ANDROID_AUDIO_TO_DESKTOP)
                }) { Text("Continue") }
            },
            dismissButton = {
                TextButton(onClick = { showModeCExplanation = false }) { Text("Cancel") }
            }
        )
    }

    LazyColumn(
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text("Connected Session", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
                IconButton(onClick = onOpenDiagnostics) {
                    Icon(Icons.Default.Analytics, contentDescription = "Diagnostics")
                }
            }
        }

        if (state.session.peerDevice == null) {
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(
                        "No device connected. Select a discovered computer on the Home or Devices tab to start streaming.",
                        modifier = Modifier.padding(20.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
            }
        } else {
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(state.session.peerDevice.deviceName, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
                        Text(
                            "Status: ${state.session.phase.name} • Latency: ${"%.1f".format(state.metrics.latencyMs)} ms • Bitrate: ${state.metrics.currentBitrateBps / 1000} kbps",
                            style = MaterialTheme.typography.bodySmall,
                            fontFamily = FontFamily.Monospace
                        )
                        LinearProgressIndicator(
                            progress = { (state.metrics.outputLevelRms * 1.4f).coerceIn(0f, 1f) },
                            modifier = Modifier.fillMaxWidth().height(8.dp).clip(CircleShape)
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            if (state.session.phase == ConnectionPhase.STREAMING) {
                                Button(onClick = onStopStream, colors = ButtonDefaults.buttonColors(containerColor = AmberStatus)) {
                                    Icon(Icons.Default.Stop, contentDescription = null)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Stop Stream")
                                }
                            } else {
                                Button(onClick = { onStartMode(state.session.mode) }) {
                                    Icon(Icons.Default.PlayArrow, contentDescription = null)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Start Stream")
                                }
                            }
                            OutlinedButton(onClick = onDisconnect) {
                                Text("Disconnect", color = RoseError)
                            }
                        }
                    }
                }
            }

            // Streaming Mode Selector (Modes A–E)
            item {
                Text("Streaming Mode", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(8.dp))
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    StreamMode.entries.forEach { mode ->
                        val selected = state.session.mode == mode
                        Card(
                            colors = CardDefaults.cardColors(
                                containerColor = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface
                            ),
                            shape = RoundedCornerShape(14.dp),
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    if (mode == StreamMode.ANDROID_AUDIO_TO_DESKTOP) {
                                        showModeCExplanation = true
                                    } else {
                                        onStartMode(mode)
                                    }
                                }
                        ) {
                            Text(
                                formatStreamMode(mode),
                                modifier = Modifier.padding(14.dp),
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
                            )
                        }
                    }
                }
            }

            // Playback Volume, Gain & Independent Mic Mute
            item {
                Card(
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(onClick = onToggleMute) {
                                Icon(
                                    if (state.session.muted) Icons.AutoMirrored.Filled.VolumeOff else Icons.AutoMirrored.Filled.VolumeUp,
                                    contentDescription = "Mute"
                                )
                            }
                            Column(modifier = Modifier.weight(1f)) {
                                Text("Playback Volume: ${(state.session.volume * 100).toInt()}%", style = MaterialTheme.typography.labelMedium)
                                Slider(value = state.session.volume, onValueChange = onVolumeChange, valueRange = 0f..2f)
                            }
                        }

                        Column {
                            Text("Gain: ${"%+.1f".format(state.session.gainDb)} dB", style = MaterialTheme.typography.labelMedium)
                            Slider(value = state.session.gainDb, onValueChange = onGainChange, valueRange = -12f..12f)
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Icon(if (state.session.micMuted) Icons.Default.MicOff else Icons.Default.Mic, contentDescription = null)
                                Text("Microphone Mute (Two-Way / Mode B)")
                            }
                            Switch(checked = state.session.micMuted, onCheckedChange = { onToggleMicMute() })
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsHubScreen(
    state: WaveLinkUiState,
    onNavigate: (String) -> Unit,
    onToggleDarkTheme: (Boolean) -> Unit,
    onSelectLanguage: (String) -> Unit
) {
    LazyColumn(
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item {
            Text("Settings", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(6.dp))
        }
        item {
            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text("Dark Mode")
                        Switch(checked = state.settings.darkTheme, onCheckedChange = onToggleDarkTheme)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf("system" to "System", "en" to "English", "ar" to "العربية").forEach { (code, label) ->
                            FilterChip(
                                selected = state.settings.language == code,
                                onClick = { onSelectLanguage(code) },
                                label = { Text(label) }
                            )
                        }
                    }
                }
            }
        }
        val entries = listOf(
            Triple(Routes.AUDIO_SETTINGS, "Audio Settings", Icons.Default.Tune),
            Triple(Routes.NETWORK_SETTINGS, "Network Settings", Icons.Default.NetworkCheck),
            Triple(Routes.TRUSTED_DEVICES, "Trusted Devices", Icons.Default.Shield),
            Triple(Routes.PERMISSIONS, "Permissions", Icons.Default.Security),
            Triple(Routes.DIAGNOSTICS, "Diagnostics", Icons.Default.Analytics),
            Triple(Routes.ABOUT, "About WaveLink", Icons.Default.Info)
        )
        items(entries) { (route, title, icon) ->
            SettingsLinkRow(title = title, icon = icon, onClick = { onNavigate(route) })
        }
    }
}

@Composable
private fun SettingsLinkRow(title: String, icon: ImageVector, onClick: () -> Unit) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            Icon(icon, contentDescription = null, tint = WavePurple400)
            Text(title, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SubScreenScaffold(title: String, onBack: () -> Unit, content: @Composable (PaddingValues) -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back")
                    }
                }
            )
        },
        content = content
    )
}

@Composable
private fun AudioSettingsScreen(
    config: AudioConfig,
    onBack: () -> Unit,
    onSave: (AudioConfig) -> Unit
) {
    var draft by remember(config) { mutableStateOf(config) }

    SubScreenScaffold("Audio Settings", onBack) { padding ->
        LazyColumn(
            modifier = Modifier.padding(padding),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            item {
                Text("Latency Preset", fontWeight = FontWeight.SemiBold)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    LatencyPreset.entries.forEach { preset ->
                        FilterChip(
                            selected = draft.preset == preset,
                            onClick = {
                                draft = draft.copy(
                                    preset = preset,
                                    frameDurationMs = if (preset == LatencyPreset.LOW_LATENCY) 10 else 20,
                                    customBufferMs = if (preset == LatencyPreset.CUSTOM) draft.customBufferMs ?: 50 else null
                                )
                            },
                            label = { Text(preset.name.replace('_', ' ')) }
                        )
                    }
                }
                if (draft.preset == LatencyPreset.CUSTOM) {
                    Text("Custom Buffer: ${draft.customBufferMs ?: 50} ms")
                    Slider(
                        value = (draft.customBufferMs ?: 50).toFloat(),
                        onValueChange = { draft = draft.copy(customBufferMs = it.toInt()) },
                        valueRange = 10f..300f
                    )
                }
            }
            item {
                Text("Sample Rate", fontWeight = FontWeight.SemiBold)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ProtocolConstants.SUPPORTED_SAMPLE_RATES.forEach { sr ->
                        FilterChip(
                            selected = draft.sampleRate == sr,
                            onClick = { draft = draft.copy(sampleRate = sr) },
                            label = { Text("${sr / 1000} kHz") }
                        )
                    }
                }
            }
            item {
                Text("Channels", fontWeight = FontWeight.SemiBold)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(selected = draft.channels == 1, onClick = { draft = draft.copy(channels = 1) }, label = { Text("Mono") })
                    FilterChip(selected = draft.channels == 2, onClick = { draft = draft.copy(channels = 2) }, label = { Text("Stereo") })
                }
            }
            item {
                Text("Opus Bitrate", fontWeight = FontWeight.SemiBold)
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    ProtocolConstants.SUPPORTED_BITRATES.chunked(3).forEach { rowRates ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            rowRates.forEach { br ->
                                FilterChip(
                                    selected = draft.bitrateBps == br,
                                    onClick = { draft = draft.copy(bitrateBps = br) },
                                    label = { Text("${br / 1000}k") }
                                )
                            }
                        }
                    }
                }
            }
            item {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("Automatic Bitrate Adjustment")
                    Switch(checked = draft.autoBitrate, onCheckedChange = { draft = draft.copy(autoBitrate = it) })
                }
            }
            item {
                Button(onClick = { onSave(draft) }, modifier = Modifier.fillMaxWidth()) {
                    Text("Apply Audio Settings")
                }
            }
        }
    }
}

@Composable
private fun NetworkSettingsScreen(
    state: WaveLinkUiState,
    onBack: () -> Unit,
    onToggleAutoReconnect: (Boolean) -> Unit,
    onToggleUdpFallback: (Boolean) -> Unit
) {
    SubScreenScaffold("Network Settings", onBack) { padding ->
        Column(
            modifier = Modifier.padding(padding).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(16.dp)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Connection: ${if (state.networkStatus.isWifi) "Wi-Fi" else if (state.networkStatus.isEthernet) "Ethernet" else "Disconnected"}", fontWeight = FontWeight.SemiBold)
                    state.networkStatus.linkSpeedMbps?.let { Text("Wi-Fi Link Speed: $it Mbps", fontFamily = FontFamily.Monospace) }
                    state.networkStatus.rssiDbm?.let { Text("Signal Strength: $it dBm", fontFamily = FontFamily.Monospace) }
                    if (state.networkStatus.vpnActive) {
                        Text("VPN Active: Ensure LAN/local network bypass is enabled.", color = AmberStatus)
                    }
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text("Automatic Reconnect")
                Switch(checked = state.settings.autoReconnect, onCheckedChange = onToggleAutoReconnect)
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text("Controlled UDP Fallback Discovery")
                Switch(checked = state.settings.udpFallbackDiscovery, onCheckedChange = onToggleUdpFallback)
            }
        }
    }
}

@Composable
private fun TrustedDevicesScreen(
    state: WaveLinkUiState,
    onBack: () -> Unit,
    onRename: (String, String) -> Unit,
    onSetAutoConnect: (String, Boolean) -> Unit,
    onRevoke: (String) -> Unit,
    onRemove: (String) -> Unit
) {
    var renamingId by remember { mutableStateOf<String?>(null) }
    var aliasDraft by remember { mutableStateOf("") }

    if (renamingId != null) {
        AlertDialog(
            onDismissRequest = { renamingId = null },
            title = { Text("Rename Trusted Device") },
            text = {
                OutlinedTextField(
                    value = aliasDraft,
                    onValueChange = { aliasDraft = it },
                    label = { Text("Custom Name") },
                    singleLine = true
                )
            },
            confirmButton = {
                Button(onClick = {
                    onRename(renamingId!!, aliasDraft)
                    renamingId = null
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { renamingId = null }) { Text("Cancel") } }
        )
    }

    SubScreenScaffold("Trusted Devices", onBack) { padding ->
        if (state.trustedDevices.isEmpty()) {
            Box(modifier = Modifier.fillMaxSize().padding(padding), contentAlignment = Alignment.Center) {
                Text("No trusted devices paired yet.", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        } else {
            LazyColumn(
                modifier = Modifier.padding(padding),
                contentPadding = PaddingValues(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                items(state.trustedDevices, key = { it.deviceId }) { dev ->
                    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(16.dp)) {
                        Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Column {
                                    Text(dev.displayName, fontWeight = FontWeight.SemiBold)
                                    Text("ID: ${dev.fingerprint} • ${dev.platform.uppercase()}", fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                                }
                                if (dev.revoked) Text("REVOKED", color = RoseError, fontWeight = FontWeight.Bold)
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text("Auto-connect", style = MaterialTheme.typography.bodySmall)
                                    Spacer(Modifier.width(8.dp))
                                    Switch(
                                        checked = dev.autoConnect,
                                        enabled = !dev.revoked,
                                        onCheckedChange = { onSetAutoConnect(dev.deviceId, it) }
                                    )
                                }
                                Row {
                                    TextButton(onClick = {
                                        renamingId = dev.deviceId
                                        aliasDraft = dev.displayName
                                    }) { Text("Rename") }
                                    if (!dev.revoked) {
                                        TextButton(onClick = { onRevoke(dev.deviceId) }) { Text("Revoke", color = AmberStatus) }
                                    }
                                    IconButton(onClick = { onRemove(dev.deviceId) }) {
                                        Icon(Icons.Default.Delete, contentDescription = "Remove", tint = RoseError)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PermissionsScreen(
    onBack: () -> Unit,
    onRequestMic: () -> Unit,
    onRequestNotif: () -> Unit,
    onRequestNearbyWifi: () -> Unit
) {
    val context = LocalContext.current
    val hasMic = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    val hasNotif = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
    val hasWifiNearby = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.NEARBY_WIFI_DEVICES) == PackageManager.PERMISSION_GRANTED

    SubScreenScaffold("Permissions", onBack) { padding ->
        Column(
            modifier = Modifier.padding(padding).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            PermissionRow("Microphone (Mode B & Two-Way)", hasMic, onRequestMic)
            PermissionRow("Streaming Notifications (Foreground Service)", hasNotif, onRequestNotif)
            PermissionRow("Nearby Wi-Fi Devices (mDNS / LAN Discovery)", hasWifiNearby, onRequestNearbyWifi)
            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(14.dp)) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Battery Optimization", fontWeight = FontWeight.SemiBold)
                    Text(
                        "Android manufacturers may throttle background audio under aggressive battery policies. Open system battery settings if audio stops when the screen locks.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                    OutlinedButton(onClick = {
                        runCatching {
                            context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                        }
                    }) { Text("Open Battery Settings") }
                }
            }
        }
    }
}

@Composable
private fun PermissionRow(title: String, granted: Boolean, onRequest: () -> Unit) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(14.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontWeight = FontWeight.Medium)
                Text(
                    if (granted) "Granted" else "Not granted",
                    style = MaterialTheme.typography.labelSmall,
                    color = if (granted) EmeraldStatus else AmberStatus
                )
            }
            if (!granted) {
                Button(onClick = onRequest) { Text("Grant") }
            }
        }
    }
}

@Composable
private fun DiagnosticsScreen(state: WaveLinkUiState, onBack: () -> Unit) {
    val m = state.metrics
    SubScreenScaffold("Live Diagnostics", onBack) { padding ->
        LazyColumn(
            modifier = Modifier.padding(padding),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            val rows = listOf(
                "Engine State" to m.engineState.name,
                "Measured Latency" to "%.2f ms".format(m.latencyMs),
                "Interarrival Jitter" to "%.2f ms".format(m.jitterMs),
                "Packet Loss" to "%.2f %%".format(m.packetLossPercent),
                "Measured Bitrate" to "${m.currentBitrateBps / 1000} kbps",
                "Adaptive Buffer Size" to "${m.bufferSizeMs} ms",
                "Audio Underruns" to "${m.audioUnderruns}",
                "Clipping Events" to "${m.clippingEvents}",
                "PLC Frames Generated" to "${m.plcFrames}",
                "Packets (Sent / Recv / Lost)" to "${m.packetsSent} / ${m.packetsReceived} / ${m.packetsLost}",
                "Session Uptime" to "${m.uptimeSecs} s",
                "Diagnostic LAN IPv4" to (state.networkStatus.diagnosticIpv4 ?: "Unavailable")
            )
            items(rows) { (k, v) ->
                Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface), shape = RoundedCornerShape(12.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(14.dp),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text(k, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(v, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }
    }
}

@Composable
private fun AboutScreen(state: WaveLinkUiState, onBack: () -> Unit) {
    SubScreenScaffold("About WaveLink", onBack) { padding ->
        Column(
            modifier = Modifier.padding(padding).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                WaveLinkBadgeLogo()
                Column {
                    Text("WaveLink", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                    Text("Your Sound. Everywhere.", color = WavePurple400)
                }
            }
            Text("Version: 0.1.0 • Wire Protocol: WLKP/1", fontFamily = FontFamily.Monospace)
            Text("Device Name: ${state.localDeviceName}")
            Text("Ed25519 Identity Fingerprint: ${state.localFingerprint}", fontFamily = FontFamily.Monospace)
            Text(
                "100% local-network wireless audio streaming. Uses X25519 key exchange, Ed25519 identity authentication, ChaCha20-Poly1305 AEAD encryption, and Opus low-latency audio.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
    }
}

private fun formatStreamMode(mode: StreamMode): String = when (mode) {
    StreamMode.DESKTOP_TO_ANDROID -> "Desktop Audio → Android"
    StreamMode.ANDROID_MIC_TO_DESKTOP -> "Android Mic → Desktop Virtual Mic"
    StreamMode.ANDROID_AUDIO_TO_DESKTOP -> "Android Audio → Desktop Speakers"
    StreamMode.DESKTOP_MIC_TO_ANDROID -> "Desktop Mic → Android"
    StreamMode.TWO_WAY -> "Two-Way Full Duplex"
}
