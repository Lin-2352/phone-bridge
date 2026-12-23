package dev.phonebridge.app

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbLink
import uniffi.pb_ffi.PbLinkState
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** The paired PCs as the screens read them: one state, refreshed when the list, a name or the default changes. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class PcsTest {
    private val ctx: Context = ApplicationProvider.getApplicationContext()
    private val studio = PbPeer("a1", "Studio PC", "4f2a 91c0")
    private val laptop = PbPeer("b2", "Laptop", "b81d 07e3")

    private class Node(var list: List<PbPeer>) : PbNode(NoHandle) {
        override fun peers() = list
        override fun discoveryActive() = true
    }

    private fun paired(vararg pcs: PbPeer) = Node(pcs.toList()).also { Bridge.node = it; Bridge.pcsChanged(ctx) }

    @After
    fun forget() {
        Bridge.node = null
        Bridge.pcsChanged(ctx)
        Bridge.links.value = emptyMap()
    }

    @Test
    fun the_list_the_names_and_the_default_are_read_together() {
        Prefs(ctx).setPcNickname("b2", "Work")
        Prefs(ctx).defaultPc = "b2"
        paired(studio, laptop)
        assertEquals(listOf("a1", "b2"), Bridge.pcs.value.peers.map { it.id })
        assertEquals("b2", Bridge.pcs.value.defaultId)
        assertEquals("Work", Bridge.pcs.value.name("b2"))
        assertEquals("Studio PC", Bridge.pcs.value.name("a1"))
        assertEquals("the surfaces that name the default PC", "Work", Bridge.linked.value)
    }

    @Test
    fun a_new_name_and_a_new_default_are_seen_at_once() {
        paired(studio, laptop)
        assertEquals("a1", Bridge.pcs.value.defaultId)
        Prefs(ctx).setPcNickname("a1", "Desk")
        Bridge.pcsChanged(ctx)
        assertEquals("Desk", Bridge.linked.value)
        Prefs(ctx).defaultPc = "b2"
        Bridge.pcsChanged(ctx)
        assertEquals("Laptop", Bridge.linked.value)
    }

    @Test
    fun two_pcs_with_one_name_are_told_apart() {
        paired(studio, PbPeer("c3", "Studio PC", "77aa 0000"))
        assertEquals("Studio PC (4f2a)", Bridge.pcs.value.name("a1"))
        assertEquals("Studio PC (77aa)", Bridge.pcs.value.name("c3"))
    }

    /** The node lists every paired PC in each links event: a list that changed behind the screens' back is caught there. */
    @Test
    fun a_links_event_with_other_pcs_refreshes_the_list() {
        val node = paired(studio, laptop)
        node.list = listOf(studio)
        val gen = Bridge.resetLinks(ctx, begin = true)
        Bridge.linksChanged(ctx, listOf(PbLink("a1", PbLinkState.CONNECTED, 5uL, false)), gen)
        assertEquals(listOf("a1"), Bridge.pcs.value.peers.map { it.id })
        assertEquals("the default PC's own link", LinkState.Connected, Bridge.defaultLink())
    }

    @Test
    fun with_relay_off_the_paired_pcs_stay_known() {
        paired(studio, laptop)
        Bridge.node = null
        // A new process: nothing in memory.
        Bridge.pcs.value = Pcs()
        Bridge.pcsChanged(ctx)
        assertEquals(listOf(studio, laptop), Bridge.pcs.value.peers)
        assertEquals("none is linked", null, Bridge.linked.value)
        paired()
        Bridge.node = null
        Bridge.pcsChanged(ctx)
        assertEquals("removed is removed", emptyList<PbPeer>(), Bridge.pcs.value.peers)
    }

    @Test
    fun what_arrives_carries_the_name_given_here() {
        val e = uniffi.pb_ffi.PbEvent.FileReceived("Studio PC", "a1", "/x", "x", 1uL).named { id, own -> if (id == "a1") "Desk" else own }
        assertEquals("Desk", (e as uniffi.pb_ffi.PbEvent.FileReceived).peerName)
    }
}
