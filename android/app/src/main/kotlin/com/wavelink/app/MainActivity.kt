package com.wavelink.app

import android.Manifest
import android.app.Activity
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.wavelink.app.ui.WaveLinkViewModel
import com.wavelink.app.ui.screens.WaveLinkAppRoot
import com.wavelink.app.ui.theme.WaveLinkTheme
import com.wavelink.core.protocol.AudioConfig
import com.wavelink.core.protocol.StreamMode
import dagger.hilt.android.AndroidEntryPoint

@AndroidEntryPoint
class MainActivity : ComponentActivity() {

    private val viewModel: WaveLinkViewModel by viewModels()
    private var pendingModeCConfig: AudioConfig = AudioConfig()

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { /* Permission state is refreshed directly on PermissionsScreen */ }

    private val mediaProjectionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK && result.data != null) {
            val mgr = getSystemService(MediaProjectionManager::class.java)
            val projection = mgr.getMediaProjection(result.resultCode, result.data!!)
            if (projection != null) {
                viewModel.startStreaming(
                    StreamMode.ANDROID_AUDIO_TO_DESKTOP,
                    pendingModeCConfig,
                    projection
                )
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        setContent {
            val uiState by viewModel.uiState.collectAsStateWithLifecycle()
            WaveLinkTheme(darkTheme = uiState.settings.darkTheme) {
                WaveLinkAppRoot(
                    uiState = uiState,
                    viewModel = viewModel,
                    onRequestMicPermission = {
                        permissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                    },
                    onRequestNotificationPermission = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            permissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                        }
                    },
                    onRequestNearbyWifiPermission = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            permissionLauncher.launch(Manifest.permission.NEARBY_WIFI_DEVICES)
                        }
                    },
                    onRequestMediaProjectionForModeC = { cfg ->
                        pendingModeCConfig = cfg
                        val mgr = getSystemService(MediaProjectionManager::class.java)
                        mediaProjectionLauncher.launch(mgr.createScreenCaptureIntent())
                    }
                )
            }
        }
    }
}
