package dev.phonebridge.app.ui

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

class BackPreviewTest {
    @Test fun back_shows_its_preview() {
        val manifest = listOf("src/main", "app/src/main").map { File(it, "AndroidManifest.xml") }.first { it.exists() }
        assertTrue("android:enableOnBackInvokedCallback=\"true\"" in manifest.readText())
    }
}
