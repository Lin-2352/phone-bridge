package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsGroupsTest {
    /** AND-4: one tap on Disconnect everything ends every connection and every "always allow": it asks first. */
    @Test
    fun disconnect_everything_asks_first() {
        val a = rowAction(RowId.DisconnectEverything)
        assertTrue("$a", a is RowAction.Confirm)
        a as RowAction.Confirm
        assertEquals("Disconnect everything?", a.title)
        assertEquals("Disconnect", a.confirmText)
        assertTrue("it is shown in the error colour", a.destructive)
        assertTrue("one line saying what it does: ${a.body}", a.body.isNotBlank() && '\n' !in a.body && "always allow" in a.body)
    }

    @Test
    fun clear_all_logs_asks_first() {
        val a = rowAction(RowId.ClearAllLogs, logSize = "1.2 MB")
        assertTrue("$a", a is RowAction.Confirm)
        a as RowAction.Confirm
        assertEquals("Clear all logs?", a.title)
        assertEquals("Clear", a.confirmText)
        assertTrue(a.destructive)
        assertTrue(a.body, "1.2 MB" in a.body)
    }

    @Test
    fun export_logs_runs_at_once() {
        assertEquals(RowAction.Run, rowAction(RowId.ExportLogs))
    }

    @Test
    fun groups_are_listed_in_display_order() {
        assertEquals(
            listOf("Paired PCs", "Clipboard", "Files", "Notifications", "Screen and control", "Camera", "Audio", "Appearance", "Security", "Background", "About"),
            Group.entries.map(::groupTitle),
        )
    }
}

class SettingsSearchTest {
    private val index = listOf(
        SettingEntry(Group.Camera, "PCs always allowed to use the camera", "Skip the question"),
        SettingEntry(Group.Files, "Save files to", "Downloads folder"),
        SettingEntry(Group.Clipboard, "Share clipboard", "Share what you copy"),
    )

    @Test
    fun an_empty_or_blank_query_matches_nothing() {
        assertEquals(emptyList<SettingEntry>(), searchSettings("", index))
        assertEquals(emptyList<SettingEntry>(), searchSettings("   ", index))
    }

    @Test
    fun matches_the_title_ignoring_case() {
        assertEquals(listOf(index[1]), searchSettings("SAVE", index))
    }

    @Test
    fun matches_the_subtitle() {
        assertEquals(listOf(index[2]), searchSettings("what you copy", index))
    }

    @Test
    fun no_match_gives_an_empty_list() {
        assertEquals(emptyList<SettingEntry>(), searchSettings("zebra", index))
    }

    @Test
    fun results_keep_index_order() {
        assertEquals(index, searchSettings("a", index))
    }

    @Test
    fun the_real_index_covers_every_group_and_finds_the_clipboard() {
        assertEquals(Group.entries.toSet(), settingEntries.map { it.group }.toSet())
        assertEquals(Group.Clipboard, searchSettings("clipboard").first().group)
    }
}

class SettingsNavTest {
    @Test
    fun opening_a_page_then_back_returns_to_the_list() {
        val n = SettingsNav().open(Group.Camera)
        assertEquals(Group.Camera, n.page)
        assertEquals(SettingsNav(), n.back())
    }

    @Test
    fun back_from_the_list_clears_the_query_before_leaving() {
        val n = SettingsNav(query = "cam")
        assertEquals(SettingsNav(), n.back())
        assertEquals(null, SettingsNav().back())
    }

    @Test
    fun back_from_a_page_opened_by_search_keeps_the_query_on_the_list() {
        val n = SettingsNav(query = "cam").open(Group.Camera)
        assertEquals(SettingsNav(query = "cam"), n.back())
    }

    @Test
    fun a_pcs_page_goes_back_to_where_it_was_opened() {
        for (g in listOf(Group.Connection, Group.Camera)) {
            val n = SettingsNav().open(g).copy(pc = "pc")
            assertEquals(2, n.depth)
            assertEquals(SettingsNav(g), n.back())
        }
    }

    @Test
    fun a_search_hit_opens_the_page_that_shows_its_row() {
        val hit = searchSettings("screenshots").single()
        val n = SettingsNav(query = "screenshots").open(hit.group, hit.title)
        assertEquals("Send new screenshots to PC", n.sought)
        assertEquals("back on the list nothing is sought any more", SettingsNav(query = "screenshots"), n.back())
    }
}

class NotificationsPageTest {
    @Test
    fun notifications_have_their_own_page_that_search_finds() {
        val hit = searchSettings("notifications on pc").single()
        assertEquals(Group.Notifications, hit.group)
    }

    @Test
    fun the_home_warning_shows_only_when_the_switch_is_on_and_access_is_missing() {
        assertEquals(true, notifyAccessMissing(notifyToPc = true, access = false))
        assertEquals(false, notifyAccessMissing(notifyToPc = true, access = true))
        assertEquals(false, notifyAccessMissing(notifyToPc = false, access = false))
    }
}

class ClipboardImagesSettingsTest {
    @Test
    fun the_two_image_switches_live_under_clipboard_and_search_finds_them() {
        val copied = searchSettings("copied images").single()
        assertEquals(Group.Clipboard, copied.group)
        val shots = searchSettings("screenshots").single()
        assertEquals(Group.Clipboard, shots.group)
    }
}

class SettingsStatusTest {
    private val base = StatusInput(saveLabel = "Downloads/Relay")

    @Test
    fun connection_names_the_pc() {
        assertEquals("No PC paired", statusLine(Group.Connection, base))
        assertEquals("Paired with DeskTray", statusLine(Group.Connection, base.copy(pairedNames = listOf("DeskTray"))))
        assertEquals("Paired with A and 2 more", statusLine(Group.Connection, base.copy(pairedNames = listOf("A", "B", "C"))))
    }

    @Test
    fun camera_counts_allowed_pcs() {
        assertEquals("Ask each time", statusLine(Group.Camera, base))
        assertEquals("1 PC always allowed", statusLine(Group.Camera, base.copy(cameraAllowedCount = 1)))
        assertEquals("2 PCs always allowed", statusLine(Group.Camera, base.copy(cameraAllowedCount = 2)))
    }

    @Test
    fun screen_reflects_permission_then_choice() {
        assertEquals("Control needs accessibility permission", statusLine(Group.Screen, base.copy(controlAllowed = true)))
        assertEquals("PC control allowed", statusLine(Group.Screen, base.copy(controlServiceOn = true, controlAllowed = true)))
        assertEquals("PC control asks first", statusLine(Group.Screen, base.copy(controlServiceOn = true)))
    }

    @Test
    fun notifications_off_missing_access_and_on() {
        assertEquals("Off", statusLine(Group.Notifications, base))
        assertEquals("On, needs notification access", statusLine(Group.Notifications, base.copy(notifyOn = true)))
        assertEquals("On, showing on your PC", statusLine(Group.Notifications, base.copy(notifyOn = true, notifyAccess = true)))
    }

    @Test
    fun files_and_this_phone() {
        assertEquals("Saving to Downloads/Relay", statusLine(Group.Files, base))
        assertEquals("Dark", statusLine(Group.Appearance, base.copy(themeName = "Dark")))
        assertEquals("Light or dark with the system", statusLine(Group.Appearance, base))
        assertEquals("No unlock asked", statusLine(Group.Security, base))
        assertEquals("Relay is off", statusLine(Group.Background, base.copy(unrestricted = true)))
        assertEquals("Relay is on, but Android may stop it", statusLine(Group.Background, base.copy(running = true)))
        assertEquals("Version 0.3.0", statusLine(Group.About, base.copy(version = "0.3.0")))
    }

    @Test
    fun the_clipboard_is_off_until_a_pc_shares_it() {
        val on = base.copy(clipboardAny = true, clipboardAll = true)
        assertEquals("no PC, so nobody to share with", "Off", statusLine(Group.Clipboard, on))
        assertEquals("Shared with your PC", statusLine(Group.Clipboard, on.copy(pairedNames = listOf("A"))))
        assertEquals("On for some PCs", statusLine(Group.Clipboard, on.copy(pairedNames = listOf("A", "B"), clipboardAll = false)))
    }

    @Test
    fun search_finds_the_per_app_notification_block_list() {
        for (q in listOf("block", "banking", "apps on your pc")) {
            val hits = searchSettings(q)
            assertEquals(q, true, hits.any { it.group == Group.Notifications && it.title == "Apps on your PC" })
        }
    }

    @Test
    fun accessibility_is_reached_through_the_control_row_only() {
        assertEquals(false, settingEntries.any { it.title == "Accessibility permission" })
        assertEquals(listOf("Let my PC control this phone"), searchSettings("accessibility").map { it.title })
    }

    @Test
    fun audio_status_says_relay_not_our() {
        assertEquals("Phone audio starts without $APP_NAME's question", statusLine(Group.Audio, base.copy(audioSkipAsk = true)))
    }

    /** Found on the phone 2026-11-06: none of the audio silence rows could be found by search. */
    @Test
    fun every_audio_switch_can_be_found_by_search() {
        for (q in listOf("Silence", "earphones", "Volume keys", "Relay control")) {
            org.junit.Assert.assertTrue(q, searchSettings(q).any { it.group == Group.Audio })
        }
    }

    @Test
    fun every_appearance_row_can_be_found_by_search() {
        assertEquals(listOf("Look"), searchSettings("wallpaper").map { it.title })
        assertEquals(listOf("Look"), searchSettings("Relay colours").map { it.title })
        assertEquals(listOf("Lite mode"), searchSettings("lite mode").map { it.title })
    }

    /** C7.5: Android ships no glass, so no setting may promise it; the Look choice picks the colours. */
    @Test
    fun no_setting_promises_glass() {
        assertEquals(emptyList<SettingEntry>(), settingEntries.filter { "glass" in "${it.title} ${it.subtitle}".lowercase() })
        val tab = settingsSources().joinToString("\n") { it.readText() }
        val shown = Regex(""""(?:[^"\\\n]|\\.)*"""").findAll(tab).map { it.value }.filter { "glass" in it.lowercase() }.toList()
        assertEquals("a drawn setting says glass", emptyList<String>(), shown)
    }

    private fun mainRoot() = listOf("src/main/java", "app/src/main/java").map { java.io.File(it) }.first { it.isDirectory }

    /** The files that draw the Settings pages (main source set: what every build draws). */
    private fun settingsSources() = java.io.File(mainRoot(), "dev/phonebridge/app/ui/settings").listFiles()!!.filter { it.extension == "kt" }

    /**
     * The title of every RelayRow drawn on a Settings page: its `title =` argument, or a first positional string.
     * Titles held in a variable (a PC's name, an app's label, the per-PC dialog's rows) are not settings and are left out.
     */
    private fun drawnRowTitles(): Set<String> {
        val lit = Regex(""""((?:[^"\\\n]|\\.)*)"""")
        return settingsSources().flatMap { f ->
            val text = f.readText()
            Regex("""RelayRow\(""").findAll(text).mapNotNull { m ->
                val call = text.substring(m.range.last + 1, minOf(text.length, m.range.last + 800))
                val expr = when {
                    call.trimStart().startsWith("\"") -> lit.find(call)!!.value
                    else -> Regex("""(?m)^\s*title\s*=\s*(.+?),?\s*$""").find(call)?.groupValues?.get(1) ?: return@mapNotNull null
                }
                if (expr.trim() == "APP_NAME") return@mapNotNull listOf(APP_NAME)
                lit.findAll(expr).map { it.groupValues[1].replace("\$APP_NAME", APP_NAME) }.toList().ifEmpty { null }
            }.flatten().toList()
        }.toSet()
    }

    /**
     * C10.3 (AND-15): every row drawn on a Settings page can be found by search. The pages and `settingEntries` are
     * two lists kept by hand; this compares them (ruling 5A-3).
     */
    @Test
    fun every_drawn_row_is_searchable() {
        val drawn = drawnRowTitles()
        assertTrue("found the rows: $drawn", "Keep logs" in drawn && "Let my PC control this phone" in drawn && APP_NAME in drawn)
        // Drawn but not a setting of its own: the fact above the pair row, what Check for updates turns into once a
        // release is found, and a shortcut shown only while "Volume keys in every app" waits for Relay control.
        // A PC's own page is found as "Paired PCs"; its rows act on that PC alone.
        val notSettings = setOf("Make default", "Rename", "Remove", "No PC paired", "Open the release page", "Open $APP_NAME control settings")
        val searchable = settingEntries.map { it.title }.toSet()
        assertEquals("drawn rows search cannot find", emptyList<String>(), drawn.filter { it !in searchable && it !in notSettings }.sorted())
        for (q in listOf("Disconnect everything", "Ask for unlock before sensitive actions")) {
            assertTrue(q, searchSettings(q).any { it.title == q && it.group == Group.Security })
        }
    }

    /** C10.1/C10.3: a row that changes nothing is removed, and search never offers a row that is not drawn. */
    @Test
    fun no_search_entry_for_a_row_that_is_not_drawn() {
        assertEquals(emptyList<SettingEntry>(), searchSettings("transparency"))
        val root = listOf("src/main/java", "app/src/main/java").map { java.io.File(it) }.first { it.isDirectory }
        val drawn = root.walkTopDown().filter { it.isFile && it.extension == "kt" && it.name != "SettingsGroups.kt" }
            .joinToString("\n") { it.readText() }
        assertTrue("no sources under $root", drawn.isNotEmpty())
        // The theme and look are segmented choices with no title of their own; their segments are what is drawn.
        val segmented = mapOf("Theme" to listOf("\"System\", \"Light\", \"Dark\""), "Look" to listOf("\"Wallpaper colours\", \"Relay colours\""))
        val missing = settingEntries.filter { e ->
            val shown = segmented[e.title] ?: if (e.title == APP_NAME) listOf("title = APP_NAME") else listOf("\"${e.title}\"")
            shown.none { it in drawn }
        }.map { it.title }
        assertEquals("search entries for rows that are not drawn", emptyList<String>(), missing)
        // The stored value stays: only the row went.
        val prefs = java.io.File(root, "dev/phonebridge/app/Prefs.kt").readText()
        assertTrue("the pref key is kept", "reduceTransparency" in prefs)
    }
}
