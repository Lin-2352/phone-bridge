package dev.phonebridge.app

import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** Noting where a share left the volume happens on the main thread and must not wait for the disk. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class VolumeWriteTest {
    private var waits = 0

    private fun counting(real: SharedPreferences.Editor): SharedPreferences.Editor = object : SharedPreferences.Editor by real {
        override fun putInt(key: String, value: Int) = apply { real.putInt(key, value) }
        override fun commit(): Boolean { waits++; return real.commit() }
    }

    private val context = object : ContextWrapper(RuntimeEnvironment.getApplication()) {
        override fun getApplicationContext(): Context = this
        override fun getSharedPreferences(name: String, mode: Int): SharedPreferences {
            val real = super.getSharedPreferences(name, mode)
            return object : SharedPreferences by real {
                override fun edit() = counting(real.edit())
            }
        }
    }

    @Test fun the_last_set_step_does_not_wait_for_the_disk() {
        val prefs = Prefs(context)
        waits = 0
        prefs.setAudioLastSet(false, 3)
        assertEquals(0, waits)
        assertEquals(3, prefs.audioLastSet(false))
    }
}
