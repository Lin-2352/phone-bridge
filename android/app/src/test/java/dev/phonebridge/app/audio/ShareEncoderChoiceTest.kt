package dev.phonebridge.app.audio

import org.junit.Assert.assertEquals
import org.junit.Test

/** Phone to PC audio: Relay's own Opus encoder by default; Android's only when asked for or when Relay's cannot take the format. */
class ShareEncoderChoiceTest {
    @Test fun relays_own_encoder_by_default() {
        assertEquals(ShareEncoderKind.NATIVE, pickShareEncoder(requested = null, nativeOk = true))
        assertEquals(ShareEncoderKind.NATIVE, pickShareEncoder(requested = "native", nativeOk = true))
        assertEquals(ShareEncoderKind.NATIVE, pickShareEncoder(requested = "something else", nativeOk = true))
    }

    @Test fun androids_encoder_when_a_debug_build_asks_for_it() {
        assertEquals(ShareEncoderKind.MEDIACODEC, pickShareEncoder(requested = "mediacodec", nativeOk = true))
    }

    @Test fun androids_encoder_when_relays_cannot_take_the_format() {
        assertEquals(ShareEncoderKind.MEDIACODEC, pickShareEncoder(requested = null, nativeOk = false))
    }
}
