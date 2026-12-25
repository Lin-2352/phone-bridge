package dev.phonebridge.app

import dev.phonebridge.app.ui.components.RelayTonalButton
import dev.phonebridge.app.ui.components.RelayTextField
import dev.phonebridge.app.ui.components.RelayTextButton
import dev.phonebridge.app.ui.components.RelayButton
import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.FlashOff
import androidx.compose.material.icons.filled.FlashOn
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import dev.phonebridge.app.ui.RelayPage
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.pairing.DenialAction
import dev.phonebridge.app.ui.pairing.NotRelayTracker
import dev.phonebridge.app.ui.pairing.PairingFlow
import dev.phonebridge.app.ui.pairing.denialAction
import dev.phonebridge.app.ui.pairing.looksLikePairingCode
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "PhoneBridge"

/**
 * Scans the pairing QR shown by the PC. Frames are decoded on-device with
 * ZXing (no network, no Play Services); only codes starting with `pb1:` are
 * accepted. The camera is used only while this screen is open. Without camera
 * access the page explains why, offers Android's settings page when the system
 * will not ask again, and takes a pasted code instead.
 */
class ScanActivity : ComponentActivity() {
    private val executor = Executors.newSingleThreadExecutor()
    private val done = AtomicBoolean(false)
    private lateinit var preview: PreviewView
    private var mode by mutableStateOf(ScanMode.Explain)
    private var denial by mutableStateOf(DenialAction.TryAgain)
    private var cameraStarted = false
    private var notRelay by mutableStateOf(false)
    private val tracker = NotRelayTracker()
    private var provider: ProcessCameraProvider? = null
    private var camera: Camera? = null
    /** The phone has a light, once the camera runs. */
    private var hasLight by mutableStateOf(false)
    private var lightOn by mutableStateOf(false)

    private val askCamera = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            beginScanning()
        } else {
            Log.i(TAG, "SCAN camera permission denied")
            // After "don't ask again" Android shows no prompt, so the only way back is the app's settings page.
            denial = denialAction(shouldShowRequestPermissionRationale(Manifest.permission.CAMERA))
            mode = ScanMode.Denied
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        ThemeChoice.loadFrom(Prefs(this))
        preview = PreviewView(this)
        setContentView(FrameLayout(this).apply {
            addView(preview)
            addView(ComposeView(context).apply {
                setContent { RelayTheme { ScanUi() } }
            })
        })
        if (savedInstanceState?.getBoolean(PASTING) == true) mode = ScanMode.Paste else if (hasCamera()) beginScanning()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(PASTING, mode == ScanMode.Paste)
    }

    override fun onResume() {
        super.onResume()
        // Back from Android's settings page with the camera allowed: carry on without another tap.
        if (mode != ScanMode.Scanning && mode != ScanMode.Paste && hasCamera()) beginScanning()
    }

    private fun hasCamera() = checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    private fun beginScanning() {
        mode = ScanMode.Scanning
        if (!cameraStarted) {
            cameraStarted = true
            startCamera()
        }
    }

    /** The code is typed or pasted instead: the camera rests meanwhile. */
    private fun pasteInstead() {
        mode = ScanMode.Paste
        provider?.unbindAll()
        cameraStarted = false
        hasLight = false
        lightOn = false
        notRelay = false
    }

    private fun openAppSettings() {
        runCatching {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
        }.onFailure {
            Toast.makeText(this, "Open Android Settings, then Apps, then $APP_NAME, then Permissions", Toast.LENGTH_LONG).show()
        }
    }

    /** Pairing starts in-process; MainActivity shows its progress, the code check and any error. */
    private fun handOff(code: String) {
        if (!done.compareAndSet(false, true)) return
        Log.i(TAG, "SCAN got pairing code")
        PairingFlow.start(this, code)
        runOnUiThread {
            startActivity(
                Intent(this, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            )
            finish()
        }
    }

    @Composable
    private fun ScanUi() {
        BackHandler(mode == ScanMode.Paste && hasCamera()) { beginScanning() }
        when (mode) {
            ScanMode.Scanning -> Finder()
            ScanMode.Explain -> CameraPage(
                title = "Scan the code on your PC",
                body = "The camera only reads the code. Nothing is recorded or sent.",
                primary = "Allow camera",
                onPrimary = { askCamera.launch(Manifest.permission.CAMERA) },
            )
            ScanMode.Paste -> CameraPage(
                title = "Paste the code from your PC",
                body = "Read the code on your PC with another app, such as your camera, and paste what it says.",
                primary = "Scan instead",
                onPrimary = { if (hasCamera()) beginScanning() else askCamera.launch(Manifest.permission.CAMERA) },
            )
            ScanMode.Busy -> CameraPage(
                title = "The camera is not available",
                body = "Close other apps that use it, or paste the code instead.",
                primary = "Try again",
                onPrimary = { beginScanning() },
            )
            ScanMode.Denied -> CameraPage(
                title = "Camera access is off",
                body = if (denial == DenialAction.TryAgain) "Allow it to read the code, or paste the code instead."
                else "Android will not ask again. In $APP_NAME's settings choose Permissions, then Camera. Or paste the code instead.",
                primary = if (denial == DenialAction.TryAgain) "Allow camera" else "Open settings",
                onPrimary = { if (denial == DenialAction.TryAgain) askCamera.launch(Manifest.permission.CAMERA) else openAppSettings() },
            )
        }
    }

    /** The camera's picture, darkened but for a window to hold the code in; the ways out and the light stand on the dark. */
    @Composable
    private fun Finder() {
        CompositionLocalProvider(LocalContentColor provides Color.White) {
            Box(Modifier.fillMaxSize().drawWithCache {
                val side = minOf(size.minDimension * 0.7f, 280.dp.toPx())
                val at = Offset((size.width - side) / 2, (size.height - side) / 2)
                val corner = CornerRadius(Radius.hero.toPx())
                val dark = Path().apply {
                    fillType = PathFillType.EvenOdd
                    addRect(Rect(Offset.Zero, size))
                    addRoundRect(RoundRect(Rect(at, Size(side, side)), corner))
                }
                onDrawBehind {
                    drawPath(dark, Color.Black.copy(alpha = 0.6f))
                    drawRoundRect(Color.White, at, Size(side, side), corner, style = Stroke(3.dp.toPx()))
                }
            }.systemBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(Spacing.xs), Arrangement.SpaceBetween) {
                    IconButton(onClick = { finish() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                    if (hasLight) {
                        IconButton(onClick = { lightOn = !lightOn; camera?.cameraControl?.enableTorch(lightOn) }) {
                            Icon(if (lightOn) Icons.Filled.FlashOn else Icons.Filled.FlashOff, if (lightOn) "Turn the light off" else "Turn the light on")
                        }
                    }
                }
                Column(
                    Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(Spacing.xl),
                    Arrangement.spacedBy(Spacing.lg),
                    Alignment.CenterHorizontally,
                ) {
                    Text(
                        if (notRelay) "That is not a $APP_NAME code. Use the one under Pair a phone on your PC." else "On your PC, open $APP_NAME and choose Pair a phone. Then point here.",
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        style = MaterialTheme.typography.bodyLarge,
                        textAlign = TextAlign.Center,
                    )
                    RelayTextButton(onClick = { pasteInstead() }, colors = ButtonDefaults.textButtonColors(contentColor = Color.White)) { Text("Paste the code instead") }
                }
            }
        }
    }

    /** The page before the camera is asked for, after it was refused, and for a pasted code, the way around the camera. */
    @Composable
    private fun CameraPage(title: String, body: String, primary: String, onPrimary: () -> Unit) {
        // A pasted code survives rotation (AND-11); saved state stays with this task and is gone when it ends.
        var code by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf("") }
        val clipboard = LocalClipboardManager.current
        val wrong = code.isNotBlank() && !looksLikePairingCode(code)
        RelayPage {
            Scaffold(
                containerColor = pageColor(),
                topBar = { RelayTopBar("Pair a PC", navigationIcon = { IconButton(onClick = { onBackPressedDispatcher.onBackPressed() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } }) },
            ) { pad ->
                Column(Modifier.padding(pad).consumeWindowInsets(pad).imePadding().verticalScroll(rememberScrollState())) {
                    EmptyState(title, body, icon = Icons.Filled.QrCodeScanner) {
                        if (mode == ScanMode.Paste) RelayTonalButton(onClick = onPrimary) { Text(primary) } else RelayButton(onClick = onPrimary) { Text(primary) }
                    }
                    SectionHeader("Pairing code")
                    RelayCard {
                        Column(Modifier.padding(Spacing.lg), Arrangement.spacedBy(Spacing.md)) {
                            RelayTextField(
                                value = code,
                                onValueChange = { code = it },
                                placeholder = { Text("Starts with pb1:") },
                                supportingText = if (wrong) ({ Text("That does not look like a $APP_NAME pairing code.") }) else null,
                                isError = wrong,
                                maxLines = 3,
                                modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Pairing code" },
                            )
                            Row(horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                                val half = Modifier.weight(1f).heightIn(min = 48.dp)
                                RelayTonalButton(onClick = { clipboard.getText()?.text?.let { code = it } }, modifier = half) { Text("Paste") }
                                RelayButton(onClick = { handOff(code.trim()) }, enabled = looksLikePairingCode(code), modifier = half) { Text("Pair") }
                            }
                        }
                    }
                }
            }
        }
    }

    override fun onDestroy() {
        executor.shutdown()
        super.onDestroy()
    }

    private fun startCamera() {
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            try {
                // Left for the pasted code before the camera came up.
                if (mode != ScanMode.Scanning) { cameraStarted = false; return@addListener }
                val provider = future.get().also { this.provider = it }
                val p = Preview.Builder().build().also { it.surfaceProvider = preview.surfaceProvider }
                val analysis = ImageAnalysis.Builder()
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                val reader = QRCodeReader()
                val hints = mapOf(DecodeHintType.TRY_HARDER to true)
                analysis.setAnalyzer(executor) { img -> analyze(img, reader, hints) }
                provider.unbindAll()
                camera = provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, p, analysis).also { hasLight = it.cameraInfo.hasFlashUnit() }
                Log.i(TAG, "SCAN camera started")
            } catch (t: Throwable) {
                // No back camera, or the camera is busy (Relay's own webcam session): say so instead of crashing.
                Log.e(TAG, "SCAN camera could not start: ${t.javaClass.simpleName}")
                cameraStarted = false
                mode = ScanMode.Busy
            }
        }, mainExecutor)
    }

    private fun analyze(img: ImageProxy, reader: QRCodeReader, hints: Map<DecodeHintType, Any>) {
        img.use {
            if (done.get()) return
            val plane = it.planes[0]
            val buf = plane.buffer
            val data = ByteArray(buf.remaining()).also { b -> buf.get(b) }
            val src = PlanarYUVLuminanceSource(data, plane.rowStride, it.height, 0, 0, it.width, it.height, false)
            val text = try {
                reader.decode(BinaryBitmap(HybridBinarizer(src)), hints).text
            } catch (_: Exception) {
                null
            } finally {
                reader.reset()
            }
            if (text != null && text.startsWith("pb1:")) {
                handOff(text)
            } else {
                // Some other QR: after a second in view, say so instead of ignoring it.
                notRelay = tracker.onDecode(text, SystemClock.elapsedRealtime())
            }
        }
    }
}

private const val PASTING = "pasting"

private enum class ScanMode { Explain, Denied, Busy, Scanning, Paste }
