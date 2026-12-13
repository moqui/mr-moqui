// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony
import android.telephony.SubscriptionManager
import android.util.Log
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * A text received (`SMS_DELIVER`, which Android sends only to the default SMS app, with `BROADCAST_SMS`): its parts
 * joined and written to the provider's inbox (the app is the store), then handed to Rust, which says whether to notify
 * (not for a sender on a Blocked list) and, with the sync on, queues it for the server. Off the main thread.
 */
class SmsDeliverReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // Android sends SMS_DELIVER only to the default SMS app, and BROADCAST_SMS guards the receiver: no role check
        // here, whose wrong answer would lose the text for good
        if (intent.action != Telephony.Sms.Intents.SMS_DELIVER_ACTION) return
        val messages = Telephony.Sms.Intents.getMessagesFromIntent(intent)
        if (messages.isNullOrEmpty()) return
        val from = messages[0].displayOriginatingAddress ?: messages[0].originatingAddress ?: return
        val body = messages.joinToString("") { it.displayMessageBody ?: it.messageBody ?: "" }
        val sentAt = messages[0].timestampMillis
        val subId = subscriptionOf(intent)
        val app = context.applicationContext
        val pending = goAsync()
        thread(name = "sim-sms-deliver") {
            try {
                val id = SimProvider.writeReceivedSms(app, from, body, sentAt, subId) ?: return@thread
                val row = SimProvider.rowJson(app, "sms", id) ?: return@thread
                val answer = if (SimSmsNative.ensure(app)) SimSmsNative.received(row.toString()) else null
                val notify = answer?.let { JSONObject(it).optBoolean("notify", true) } ?: true
                if (notify) SimNotifications.show(app, row)
            } catch (err: Exception) {
                Log.e(SimSmsNative.TAG, "A received text was not kept", err)
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        /** The SIM a broadcast came on (its subscription extra), else none. */
        fun subscriptionOf(intent: Intent): Int? {
            val sub = intent.getIntExtra(
                SubscriptionManager.EXTRA_SUBSCRIPTION_INDEX,
                intent.getIntExtra("subscription", SubscriptionManager.INVALID_SUBSCRIPTION_ID),
            )
            return sub.takeIf { it != SubscriptionManager.INVALID_SUBSCRIPTION_ID }
        }
    }
}
