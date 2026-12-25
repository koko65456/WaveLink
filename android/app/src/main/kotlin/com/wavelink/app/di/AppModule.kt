package com.wavelink.app.di

import android.content.Context
import androidx.room.Room
import com.wavelink.core.discovery.AutoDiscoveryService
import com.wavelink.core.discovery.LocalAndroidDiscoveryProfile
import com.wavelink.core.protocol.ProtocolConstants
import com.wavelink.core.security.AndroidIdentityStore
import com.wavelink.core.storage.TrustedDeviceDao
import com.wavelink.core.storage.WaveLinkDatabase
import com.wavelink.core.storage.WaveLinkPreferencesRepository
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton

@Module
@InstallIn(SingletonComponent::class)
object AppModule {

    @Provides
    @Singleton
    fun provideDatabase(@ApplicationContext context: Context): WaveLinkDatabase =
        Room.databaseBuilder(context, WaveLinkDatabase::class.java, "wavelink.db")
            .fallbackToDestructiveMigration(true)
            .build()

    @Provides
    @Singleton
    fun provideTrustedDeviceDao(db: WaveLinkDatabase): TrustedDeviceDao = db.trustedDeviceDao()

    @Provides
    @Singleton
    fun providePreferences(@ApplicationContext context: Context): WaveLinkPreferencesRepository =
        WaveLinkPreferencesRepository(context)

    @Provides
    @Singleton
    fun provideIdentityStore(@ApplicationContext context: Context): AndroidIdentityStore =
        AndroidIdentityStore(context)

    @Provides
    @Singleton
    fun provideDiscoveryService(
        @ApplicationContext context: Context,
        identityStore: AndroidIdentityStore
    ): AutoDiscoveryService = AutoDiscoveryService(context) {
        val id = identityStore.loadOrCreate()
        LocalAndroidDiscoveryProfile(
            deviceId = id.deviceId,
            deviceName = id.deviceName,
            appVersion = "0.1.0",
            controlPort = ProtocolConstants.DEFAULT_CONTROL_PORT,
            identityFingerprint = id.fingerprint
        )
    }
}
