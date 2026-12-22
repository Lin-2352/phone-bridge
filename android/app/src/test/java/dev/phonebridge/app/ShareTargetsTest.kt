package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 4.1: each paired PC is a direct-share target; the id that comes back from the share sheet is untrusted. */
class ShareTargetsTest {
    private val a = PcRef("aaaa", "Desk")
    private val b = PcRef("bbbb", "Laptop")
    private val c = PcRef("cccc", "Work")

    @Test
    fun a_pc_that_removed_this_phone_says_whether_it_is_gone_here_too() {
        assertEquals("ROG removed this phone" to "It was removed here too. Pair again to use it.", removedThereText("ROG", removed = true))
        assertTrue("still in your list" in removedThereText("ROG", removed = false).second)
    }

    @Test fun every_paired_pc_is_a_share_target() {
        val t = shareTargets(listOf(a, b, c), defaultId = null, maxCount = 10)
        assertEquals(listOf("aaaa", "bbbb", "cccc"), t.map { it.pcId })
        assertEquals(listOf("Desk", "Laptop", "Work"), t.map { it.label })
        assertEquals("ids are stable per PC", t.map { it.id }, shareTargets(listOf(a, b, c), null, 10).map { it.id })
        assertEquals("ids are distinct", 3, t.map { it.id }.toSet().size)
        assertEquals("never more than the platform allows", 2, shareTargets(listOf(a, b, c), null, 2).size)
        assertEquals(emptyList<ShareTarget>(), shareTargets(listOf(a), null, 0))
    }

    @Test fun a_removed_pc_is_no_longer_offered() {
        val before = shareTargets(listOf(a, b), "bbbb", 10)
        val after = shareTargets(listOf(a), "aaaa", 10)
        assertTrue(before.any { it.pcId == "bbbb" })
        assertEquals(listOf("aaaa"), after.map { it.pcId })
        assertEquals(emptyList<ShareTarget>(), shareTargets(emptyList(), "bbbb", 10))
    }

    @Test fun the_default_pc_is_first_and_names_are_clean() {
        assertEquals("bbbb", shareTargets(listOf(a, b, c), "bbbb", 10).first().pcId)
        assertEquals("a default that is not paired changes nothing", listOf("aaaa", "bbbb"), shareTargets(listOf(a, b), "zzzz", 10).map { it.pcId })
        val odd = shareTargets(listOf(PcRef("1", "Tab\tand\nline\u0000end"), PcRef("2", "   "), PcRef("3", "x".repeat(100))), null, 10)
        assertEquals("Tab and line end", odd[0].label)
        assertTrue("never empty: ${odd[1].label}", odd[1].label.isNotBlank())
        assertEquals(40, odd[2].label.length)
        assertTrue(odd.all { t -> t.label.none { it.isISOControl() } })
    }

    @Test fun a_share_extra_naming_an_unpaired_pc_is_ignored() {
        val paired = listOf("aaaa", "bbbb")
        val id = shareTargets(listOf(a), null, 10).single().id
        assertEquals("aaaa", sharedPcFromShortcutId(id, paired))
        assertNull(sharedPcFromShortcutId(shareTargets(listOf(PcRef("zzzz", "Gone")), null, 10).single().id, paired))
        for (junk in listOf(null, "", "aaaa", "share_pc_", "share_pc_ aaaa", "../share_pc_aaaa", "x".repeat(10_000))) {
            assertNull("$junk", sharedPcFromShortcutId(junk, paired))
        }
    }

    @Test fun shortcuts_xml_declares_the_share_target_for_the_activity_and_category() {
        val main = listOf("src/main", "app/src/main").map { java.io.File(it) }.first { it.isDirectory }
        val xml = java.io.File(main, "res/xml/shortcuts.xml").readText()
        val tag = Regex("""<share-target[^>]*android:targetClass="([^"]+)"[\s\S]*?</share-target>""").find(xml)
        assertTrue("share-target present", tag != null)
        assertEquals("dev.phonebridge.app.ShareActivity", tag!!.groupValues[1])
        assertTrue(tag.value.contains("""<category android:name="$SHARE_PC_CATEGORY" />"""))
        for (m in listOf("text/*", "image/*", "*/*")) assertTrue(m, tag.value.contains("""android:mimeType="$m""""))
    }
}
