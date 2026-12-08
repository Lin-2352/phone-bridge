package dev.phonebridge.app

import android.app.NotificationManager
import android.os.Bundle
import android.util.Log
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.withStarted
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.gated
import kotlinx.coroutines.launch

private const val TAG = "PhoneBridge"

/**
 * Accept on a file offer's notification while "Ask to unlock before accepting a file" is on. It has no screen of its
 * own: it shows the unlock prompt, answers the offer only once that passes, and closes either way. A refused or
 * cancelled unlock leaves the offer waiting for its own timeout, as if Accept had not been tapped.
 */
class OfferAcceptActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val offer = intent.getLongExtra("offer", -1)
        val nid = intent.getIntExtra("nid", 0)
        val name = intent.getStringExtra("name").orEmpty().ifBlank { "this file" }
        if (offer < 0) return finish()
        // The prompt needs a started window: asked from onCreate itself, the gate refused every time.
        lifecycleScope.launch {
            lifecycle.withStarted {
                gated(Guarded.AcceptFile, "Accept $name", onDenied = { finish() }) {
                    Bridge.node?.answerOffer(offer.toULong(), true)
                    PbService.instance?.askAnswered(offer.toULong())
                    getSystemService(NotificationManager::class.java).cancel(nid)
                    Log.i(TAG, "OFFER $offer answered accept=true after the unlock")
                    finish()
                }
            }
        }
    }
}
