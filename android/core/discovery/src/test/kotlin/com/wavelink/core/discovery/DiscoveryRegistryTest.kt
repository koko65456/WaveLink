package com.wavelink.core.discovery

import com.wavelink.core.protocol.Capability
import com.wavelink.core.protocol.DeviceAvailability
import com.wavelink.core.protocol.Platform
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DiscoveryRegistryTest {

    private fun dev(id: String, name: String, ts: Long) = DiscoveredDevice(
        deviceId = id,
        deviceName = name,
        platform = Platform.LINUX,
        appVersion = "0.1.0",
        protocolVersion = 1,
        capabilities = listOf(Capability.SYS_CAP, Capability.PLAY),
        address = "192.168.1.13",
        controlPort = 48200,
        identityFingerprint = "0123456789abcdef",
        availability = DeviceAvailability.AVAILABLE,
        discoveredVia = DiscoverySource.MDNS,
        lastSeenMs = ts
    )

    @Test
    fun deduplicatesIgnoresSelfPrunesStaleAndValidatesNonces() {
        val reg = DiscoveryRegistry("android-self")
        assertFalse(reg.upsert(dev("android-self", "Me", 1000L)))
        assertTrue(reg.upsert(dev("fedora-1", "Fedora Studio", 1000L), "fedora-1"))
        assertTrue(reg.upsert(dev("fedora-1", "Fedora Studio Updated", 5000L)))
        assertEquals(1, reg.snapshot().size)
        assertEquals("Fedora Studio Updated", reg.snapshot().first().deviceName)

        assertTrue(reg.upsert(dev("fedora-2", "Fedora Laptop", 1000L)))
        assertEquals(2, reg.snapshot().size)

        // Prune stale (> 10s old) at t = 12_000 -> removes fedora-2 only
        assertEquals(1, reg.pruneStale(10_000L, 12_000L))
        assertEquals(1, reg.snapshot().size)

        // Nonce verification
        reg.registerProbeNonce("nonce-1234567890abcdef", 10_000L)
        assertTrue(reg.validateProbeNonce("nonce-1234567890abcdef", 15_000L))
        assertFalse(reg.validateProbeNonce("nonce-1234567890abcdef", 25_000L))
    }
}
