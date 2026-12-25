package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalNetworkTest {
    @Test fun noRequestWhileTargeting36() = assertFalse(needsLocalNetworkRequest(sdkInt = 37, targetSdk = 36, granted = false))

    @Test fun requestOn37WhenTargeting37AndNotGranted() {
        assertTrue(needsLocalNetworkRequest(sdkInt = 37, targetSdk = 37, granted = false))
        assertFalse(needsLocalNetworkRequest(sdkInt = 37, targetSdk = 37, granted = true))
        assertFalse(needsLocalNetworkRequest(sdkInt = 36, targetSdk = 37, granted = false))
    }

    /** P14: everything missing is asked in one call, so a second question is never dropped. */
    @Test fun everything_missing_is_asked_together() {
        val both = listOf("android.permission.POST_NOTIFICATIONS", ACCESS_LOCAL_NETWORK)
        assertEquals(both, permissionsToAsk(sdkInt = 37, targetSdk = 37, notifications = false, localNetwork = false))
        assertEquals(both.take(1), permissionsToAsk(sdkInt = 34, targetSdk = 36, notifications = false, localNetwork = false))
        assertEquals(both.drop(1), permissionsToAsk(sdkInt = 37, targetSdk = 37, notifications = true, localNetwork = false))
        assertEquals(emptyList<String>(), permissionsToAsk(sdkInt = 32, targetSdk = 36, notifications = false, localNetwork = false))
    }
}
