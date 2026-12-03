// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * The carrier call notification's Decline and End ([SimCallNotifications]), not exported: only the app's own
 * notification reaches it. An emergency callback is never declined ([SimCallStore.decline]).
 */
class SimCallActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            DECLINE -> SimCallStore.decline(null)
            END -> SimCallStore.end()
        }
    }

    companion object {
        const val DECLINE = "org.moqui.simdialer.DECLINE"
        const val END = "org.moqui.simdialer.END"
    }
}
