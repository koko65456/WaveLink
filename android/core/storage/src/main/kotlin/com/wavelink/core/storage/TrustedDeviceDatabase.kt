package com.wavelink.core.storage

import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Query
import androidx.room.RoomDatabase
import kotlinx.coroutines.flow.Flow

@Entity(tableName = "trusted_devices")
data class TrustedDeviceEntity(
    @PrimaryKey val deviceId: String,
    val deviceName: String,
    val customAlias: String?,
    val platform: String,
    val identityPubkeyB64: String,
    val fingerprint: String,
    val trustedAtUnix: Long,
    val lastConnectedUnix: Long?,
    val autoConnect: Boolean,
    val revoked: Boolean
) {
    val displayName: String get() = customAlias?.takeIf { it.isNotBlank() } ?: deviceName
}

@Dao
interface TrustedDeviceDao {
    @Query("SELECT * FROM trusted_devices ORDER BY COALESCE(customAlias, deviceName) ASC")
    fun observeAll(): Flow<List<TrustedDeviceEntity>>

    @Query("SELECT * FROM trusted_devices WHERE deviceId = :deviceId LIMIT 1")
    suspend fun getById(deviceId: String): TrustedDeviceEntity?

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun upsert(device: TrustedDeviceEntity)

    @Query("UPDATE trusted_devices SET customAlias = :alias WHERE deviceId = :deviceId")
    suspend fun rename(deviceId: String, alias: String?)

    @Query("UPDATE trusted_devices SET autoConnect = :enabled WHERE deviceId = :deviceId")
    suspend fun setAutoConnect(deviceId: String, enabled: Boolean)

    @Query("UPDATE trusted_devices SET revoked = 1, autoConnect = 0 WHERE deviceId = :deviceId")
    suspend fun revoke(deviceId: String)

    @Query("UPDATE trusted_devices SET lastConnectedUnix = :ts WHERE deviceId = :deviceId")
    suspend fun markConnected(deviceId: String, ts: Long)

    @Query("DELETE FROM trusted_devices WHERE deviceId = :deviceId")
    suspend fun delete(deviceId: String)
}

@Database(entities = [TrustedDeviceEntity::class], version = 1, exportSchema = false)
abstract class WaveLinkDatabase : RoomDatabase() {
    abstract fun trustedDeviceDao(): TrustedDeviceDao
}
