package org.lyris.client

import android.net.NetworkCapabilities
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29, 37])
class VpnConflictTest {
    @Test fun detectVpnWithoutTrustOrRestrictionFilters() {
        val request = vpnConflictRequest()
        assertTrue(request.hasTransport(NetworkCapabilities.TRANSPORT_VPN))
        assertFalse(request.hasTransport(NetworkCapabilities.TRANSPORT_WIFI))
        assertFalse(request.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR))
        assertFalse(request.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN))
        assertFalse(request.hasCapability(NetworkCapabilities.NET_CAPABILITY_TRUSTED))
        assertFalse(request.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED))
    }
}
