package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Long-pressing the app icon: every shortcut opens an activity the app already declares, and its labels are string resources. */
class LauncherShortcutsTest {
    private val main: File = listOf("src/main", "app/src/main").map(::File).first { it.isDirectory }

    @Test
    fun every_launcher_shortcut_opens_an_existing_activity() {
        val manifest = File(main, "AndroidManifest.xml").readText()
        val xml = File(main, "res/xml/shortcuts.xml").readText()
        val declared = Regex("""<activity[^>]*?android:name="([^"]+)"""").findAll(manifest).map { it.groupValues[1] }.toSet()
        // The share-target (ShareTargetsTest) names ShareActivity the same way; these are the icon's own shortcuts.
        val targets = Regex("""android:targetClass="([^"]+)"""").findAll(xml.substringBefore("<share-target")).map { it.groupValues[1] }.toList()
        assertEquals(listOf(
            "dev.phonebridge.app.SendClipboardActivity", "dev.phonebridge.app.widget.PickFileActivity",
            "dev.phonebridge.app.TouchpadActivity", "dev.phonebridge.app.ScanActivity",
        ), targets)
        for (t in targets) assertTrue("$t is not declared", declared.contains(t.removePrefix("dev.phonebridge.app")))
        val labels = Regex("""android:shortcut(?:Short|Long)Label="([^"]+)"""").findAll(xml).map { it.groupValues[1] }.toList()
        assertEquals(8, labels.size)
        assertTrue(labels.toString(), labels.all { it.startsWith("@string/") })
        // The launcher reaches only what the app itself declares; none of these may become exported.
        for (t in targets) {
            val tag = Regex("""<activity[^>]*?android:name="${Regex.escape(t.removePrefix("dev.phonebridge.app"))}"[^>]*>""").find(manifest)!!.value
            assertTrue(tag, tag.contains("""android:exported="false""""))
        }
        // Each with an icon of its own, on a ground of its own: a bare glyph vanishes on some launchers.
        val icons = Regex("""android:icon="@drawable/([a-z_]+)"""").findAll(xml).map { it.groupValues[1] }.toList()
        assertEquals(icons.toString(), 4, icons.toSet().size)
        for (i in icons) assertTrue(i, File(main, "res/drawable/$i.xml").readText().contains("<adaptive-icon"))
        assertTrue(manifest.contains("""android.app.shortcuts"""") && manifest.contains("@xml/shortcuts"))
    }
}
