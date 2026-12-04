// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.os.Build
import android.os.Handler
import android.telecom.Call
import android.telecom.CallScreeningService
import android.telecom.TelecomManager
import android.util.Log
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The screening of incoming carrier calls (plans/archive/Comms-Messaging2.md §3, Screening and the Blocked list), bound by
 * Telecom for the default dialer (`BIND_SCREENING_SERVICE`). It answers within Telecom's five seconds from the phone's
 * copy of the user's Blocked lists (Rust's `SimHost.screening`, every signed-in account's list, numbers and prefixes
 * ending in `*`), never the server: a number on a list is refused (not rung, not notified, kept in the log as blocked);
 * while an account silences unknown callers, a number in no contact and not in the log of the last 90 days rings
 * silently (Android 10+, `setSilenceCall`). Without the copy, or after [ANSWER_MS], the call rings. Android's own
 * blocked numbers are left alone (Telecom applies them before this).
 *
 * Before anything else, an emergency callback always rings ([emergencyCallback]): Telecom's emergency callback mode,
 * the network's emergency word, or any call within 30 minutes of an emergency call; no list or setting holds it.
 */
class SimScreeningService : CallScreeningService() {
    private val worker = Executors.newSingleThreadExecutor()

    override fun onScreenCall(callDetails: Call.Details) {
        if (emergencyCallback(callDetails)) {
            respond(callDetails, ALLOW)
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && callDetails.callDirection != Call.Details.DIRECTION_INCOMING) {
            respond(callDetails, ALLOW)
            return
        }
        val answered = AtomicBoolean(false)
        val answer = { verdict: Int -> if (answered.compareAndSet(false, true)) respond(callDetails, verdict) }
        // the library may load on a cold start: the call rings if the answer is late
        Handler(mainLooper).postDelayed({ answer(ALLOW) }, ANSWER_MS)
        worker.execute {
            val verdict = try {
                verdictOf(callDetails)
            } catch (err: Throwable) {
                Log.e(TAG, "The screening failed; the call rings", err)
                ALLOW
            }
            answer(verdict)
        }
    }

    /** Whether the call may be the emergency centre's callback: it rings, whatever the lists say. */
    private fun emergencyCallback(details: Call.Details): Boolean {
        if (details.hasProperty(Call.Details.PROPERTY_EMERGENCY_CALLBACK_MODE)) return true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
            details.hasProperty(Call.Details.PROPERTY_NETWORK_IDENTIFIED_EMERGENCY_CALL)
        ) return true
        return SimCalls.inEmergencyWindow(applicationContext)
    }

    private fun verdictOf(details: Call.Details): Int {
        val app = applicationContext
        val handle = details.handle
        val withheld = handle == null || details.handlePresentation != TelecomManager.PRESENTATION_ALLOWED
        val number = if (withheld) "" else SimCalls.e164(app, handle?.schemeSpecificPart.orEmpty())
        return when (SimDialerNative.screenOr(app, number, emergencyCallback(details))) {
            LOOK_BLOCK -> BLOCK
            LOOK_SILENCE -> SILENCE
            LOOK_ASK_KNOWN -> if (known(number)) ALLOW else SILENCE
            else -> ALLOW
        }
    }

    /** Whether the phone knows [number]: a contact, or a call in the last 90 days. One that cannot be read is known. */
    private fun known(number: String): Boolean {
        val app = applicationContext
        if (SimCallStore.lookUp(app, number) != null) return true
        return SimCalls.inLog(app, number, KNOWN_DAYS) ?: true
    }

    private fun respond(details: Call.Details, verdict: Int) {
        val response = CallScreeningService.CallResponse.Builder()
        when (verdict) {
            BLOCK -> response.setDisallowCall(true).setRejectCall(true).setSkipNotification(true).setSkipCallLog(false)
            SILENCE -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) response.setSilenceCall(true)
        }
        try {
            respondToCall(details, response.build())
        } catch (err: Exception) {
            Log.w(TAG, "The screening's answer was not taken: ${err.message}")
        }
    }

    override fun onDestroy() {
        worker.shutdown()
        super.onDestroy()
    }

    companion object {
        private const val TAG = "moqui-phone"

        /** Telecom waits five seconds; the call rings if there is no answer by this. */
        private const val ANSWER_MS = 4_000L

        /** A number called in these days is known. */
        private const val KNOWN_DAYS = 90

        // Rust's first look (src/screen.rs Look::code)
        const val LOOK_ALLOW = 0
        const val LOOK_BLOCK = 1
        const val LOOK_ASK_KNOWN = 2
        const val LOOK_SILENCE = 3

        private const val ALLOW = 0
        private const val BLOCK = 1
        private const val SILENCE = 2
    }
}
