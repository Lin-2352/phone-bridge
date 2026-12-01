package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

class VolumeRestoreTest {
    /** Android 17 ignores volume calls from an app with no visible window and no foreground service. */
    @Test fun restoreOutsideAServiceIsDeferredOnAndroid17() =
        assertEquals(VolumeAction.Defer, volumeRestoreAction(sdkInt = 37, inForegroundService = false, pending = true))

    @Test fun olderAndroidRestoresAtOnce() =
        assertEquals(VolumeAction.RestoreNow, volumeRestoreAction(sdkInt = 36, inForegroundService = false, pending = true))

    @Test fun pendingRestoreRunsWhenTheServiceStarts() =
        assertEquals(VolumeAction.RestoreNow, volumeRestoreAction(sdkInt = 37, inForegroundService = true, pending = true))

    @Test fun nothingPendingDoesNothing() =
        assertEquals(VolumeAction.Nothing, volumeRestoreAction(sdkInt = 37, inForegroundService = true, pending = false))

    /** Part 5 B1/B2: a Stop pressed on a leftover notification, or a refused service start, restores with no service. */
    @Test fun outsideTheServiceAnOlderAndroidRestoresAtOnceAndANewOneDefers() {
        assertEquals(VolumeAction.RestoreNow, outsideServiceVolumeAction(sdkInt = 33, shareLive = false))
        assertEquals(VolumeAction.Defer, outsideServiceVolumeAction(sdkInt = 37, shareLive = false))
    }

    /** A live share keeps the phone muted on purpose: a restore from the receiver or recovery must never end that. */
    @Test fun outsideTheServiceALiveShareIsLeftAlone() {
        assertEquals(VolumeAction.Nothing, outsideServiceVolumeAction(sdkInt = 33, shareLive = true))
        assertEquals(VolumeAction.Nothing, outsideServiceVolumeAction(sdkInt = 37, shareLive = true))
    }
}
