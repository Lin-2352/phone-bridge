package dev.phonebridge.app

import android.content.Intent
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Looper
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.AudioDeviceInfoBuilder
import java.time.Duration

/** What a silenced share takes from the phone's volume, it gives back (bugs 21, 26, 27). */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class SpeakerHoldTest {
    private val app = RuntimeEnvironment.getApplication()
    private val am = app.getSystemService(AudioManager::class.java)
    private val shadow = shadowOf(am)
    private val earphones = AudioDeviceInfoBuilder.newBuilder().setType(AudioDeviceInfo.TYPE_WIRED_HEADPHONES).build()

    @Before fun up() {
        // The object outlives a test, its registration is with that test's phone.
        PhoneSpeaker::class.java.getDeclaredField("watchingOutputs").apply { isAccessible = true }.setBoolean(PhoneSpeaker, false)
        PbService.instance = Robolectric.buildService(PbService::class.java).get()
        Prefs(app).audioSilencePhone = true
        volume(6)
    }

    @After fun down() {
        shadow.setOutputDevices(emptyList())
        PhoneSpeaker.restore(app)
        PbService.instance = null
    }

    private fun volume(v: Int) = am.setStreamVolume(AudioManager.STREAM_MUSIC, v, 0)
    private val volume get() = am.getStreamVolume(AudioManager.STREAM_MUSIC)

    /** Android keeps a volume per output; the test's phone has one, so it is set to what the new output has. */
    private fun plug(on: Boolean, itsVolume: Int) {
        volume(itsVolume)
        if (on) shadow.addOutputDevice(earphones, true) else shadow.removeOutputDevice(earphones, true)
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test fun a_share_on_earphones_does_not_forget_the_speakers_volume() {
        PhoneSpeaker.begin(app, 10)
        assertEquals(1, volume)
        plug(true, itsVolume = 1)
        PhoneSpeaker.restore(app)
        assertEquals("the speaker's volume never goes onto earphones, where it could be painfully loud", 1, volume)
        volume(8)
        PhoneSpeaker.begin(app, 10)
        PhoneSpeaker.restore(app)
        assertEquals("the earphones' own", 8, volume)
        plug(false, itsVolume = 1)
        assertEquals("the speaker's own", 6, volume)
    }

    /** With "Silence earphones too", earphones plugged in during a share are walked to the PC's level. */
    @Test fun earphones_plugged_in_during_a_share_get_their_volume_back() {
        PhoneSpeaker.begin(app, 10)
        plug(true, itsVolume = 9)
        // What the share's own walk leaves on them.
        volume(3)
        PhoneSpeaker.restore(app)
        assertEquals("the earphones' own", 9, volume)
        plug(false, itsVolume = 1)
        assertEquals("the speaker's own", 6, volume)
    }

    /** Turning Relay off must not freeze the screen: the effect, the capture and history end behind it. */
    @Test fun turning_relay_off_returns_at_once_and_still_gives_the_volume_back() {
        val svc = PbService.instance!!
        // Once on a service of no consequence, so that loading classes is not timed.
        Robolectric.buildService(PbService::class.java).get().onDestroy()
        assertTrue(dev.phonebridge.app.audio.VolumeJobs.shared.runAndWait(3_000) {})
        PhoneSpeaker.begin(app, 10)
        val released = java.util.concurrent.CountDownLatch(1)
        val slow = object : AudioCapture {
            override fun start() = AudioStartResult(null)
            override fun stop() {
                Thread.sleep(1_000)
                released.countDown()
            }
            override fun takeMaxFrameGapMs() = 0L
        }
        AudioShare::class.java.getDeclaredField("streamer").apply { isAccessible = true }.set(AudioShare, slow)
        AudioShare.sessions.tryBegin(dev.phonebridge.app.audio.AudioDirection.PHONE_TO_PC)
        // The volume work is busy for longer than the screen may wait.
        dev.phonebridge.app.audio.VolumeJobs.shared.submit { Thread.sleep(300) }
        val from = System.nanoTime()
        svc.onDestroy()
        val ms = (System.nanoTime() - from) / 1_000_000
        assertTrue("onDestroy took $ms ms", ms < 100)
        assertTrue("the capture is still released", released.await(3, java.util.concurrent.TimeUnit.SECONDS))
        assertTrue(dev.phonebridge.app.audio.VolumeJobs.shared.runAndWait(3_000) {})
        assertEquals("the volume comes back", 6, volume)
    }

    /** Q3: the effect reports that it lost control while the phone's own bar is in use. */
    @Test fun another_app_taking_the_effect_never_leaves_the_phone_aloud() {
        PhoneSpeaker.begin(app, 10)
        val route = dev.phonebridge.app.audio.SoundRoute(held = 1, maxIndex = 15, startLevel = 8, canCover = true)
        route.onPlayers(setOf(1))
        route.onLook(captured = true, mixAudible = false)
        route.onLook(captured = true, mixAudible = true)
        PhoneSpeaker::class.java.getDeclaredField("route").apply { isAccessible = true }.set(PhoneSpeaker, route)
        shadow.setIsStreamMute(AudioManager.STREAM_MUSIC, false)
        SpeakerSilencer.controlLost()
        assertTrue(dev.phonebridge.app.audio.VolumeJobs.shared.runAndWait(3_000) {})
        assertTrue("muted", am.isStreamMute(AudioManager.STREAM_MUSIC))
    }

    /** The process died between the share and the unplugging: only the saved volume is left. */
    @Test fun the_next_start_gives_the_speaker_its_volume() {
        for ((now, then) in listOf(1 to 6, 4 to 4)) {
            volume(6)
            PhoneSpeaker.begin(app, 10)
            plug(true, itsVolume = 1)
            PhoneSpeaker.restore(app)
            shadow.removeOutputDevice(earphones, false)
            volume(now)
            PhoneSpeaker.restore(app)
            assertEquals("found at $now", then, volume)
        }
    }

    @Test fun a_mute_the_person_ends_during_a_share_is_given_back() {
        shadow.setIsStreamMute(AudioManager.STREAM_MUSIC, true)
        PhoneSpeaker.begin(app, 10)
        shadow.setIsStreamMute(AudioManager.STREAM_MUSIC, false)
        app.sendBroadcast(Intent("android.media.STREAM_MUTE_CHANGED_ACTION"))
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("silent while the share runs", am.isStreamMute(AudioManager.STREAM_MUSIC))
        PhoneSpeaker.restore(app)
        assertFalse("theirs again", am.isStreamMute(AudioManager.STREAM_MUSIC))
        assertEquals(6, volume)
    }

    @Test fun a_look_that_was_waiting_when_the_share_ended_looks_no_more() {
        PhoneSpeaker.begin(app, 10)
        PhoneSpeaker.restore(app)
        val look = PhoneSpeaker::class.java.getDeclaredField("look").apply { isAccessible = true }.get(PhoneSpeaker) as Runnable
        look.run()
        assertEquals(Duration.ZERO, shadowOf(Looper.getMainLooper()).nextScheduledTaskTime)
    }
}
