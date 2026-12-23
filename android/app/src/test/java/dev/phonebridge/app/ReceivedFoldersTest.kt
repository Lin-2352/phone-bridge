package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Bug 16: after a new save folder, files saved in the old one read "moved or deleted": their access had been given back. */
class ReceivedFoldersTest {
    private val old = "content://com.android.externalstorage.documents/tree/primary%3AOld"
    private val now = "content://com.android.externalstorage.documents/tree/primary%3ANew"
    private val file = "$old/document/primary%3AOld%2Fa.pdf"

    @Test
    fun a_folder_with_a_file_in_history_is_kept() = assertEquals(emptyList<String>(), foldersToLetGo(listOf(old, now), now, listOf(file)))

    @Test
    fun a_folder_nothing_needs_is_let_go() = assertEquals(listOf(old), foldersToLetGo(listOf(old, now), now, listOf("content://media/external/downloads/7")))

    @Test
    fun the_one_in_use_always_stays() = assertEquals(emptyList<String>(), foldersToLetGo(listOf(now), now, emptyList()))

    @Test
    fun back_to_downloads_lets_go_of_the_rest() = assertEquals(listOf(now), foldersToLetGo(listOf(old, now), null, listOf(file)))
}
