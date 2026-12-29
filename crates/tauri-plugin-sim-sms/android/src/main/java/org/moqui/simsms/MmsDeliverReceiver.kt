// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony
import android.util.Log
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * An MMS's WAP push (`WAP_PUSH_DELIVER` of `application/vnd.wap.mms-message`, which Android sends only to the default
 * SMS app, with `BROADCAST_WAP_PUSH`). The PDU is the intent's `data` byte-array extra (not `getData()`), with its
 * `subscription`; Rust decodes it and answers its type. A notification (130) is written as a message not yet fetched and
 * fetched by `downloadMultimediaMessage` ([SimSms.download]; the result comes to [SimSentReceiver]); on mobile data with
 * "Download MMS automatically on mobile data" off (Rust's `mmsMobileData`), it is held for the user's Download instead,
 * notified, and the MMSC told it is deferred; so is one of a sender on a Blocked list, on any network and with no
 * notification. A sent MMS's delivery (134) or read (136) report Rust takes itself.
 */
class MmsDeliverReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        // as SMS_DELIVER: only the default SMS app gets it, guarded by BROADCAST_WAP_PUSH; no role check to lose it by
        if (intent.action != Telephony.Sms.Intents.WAP_PUSH_DELIVER_ACTION) return
        val pdu = intent.getByteArrayExtra("data") ?: return
        val subId = SmsDeliverReceiver.subscriptionOf(intent)
        val app = context.applicationContext
        val pending = goAsync()
        thread(name = "sim-mms-push") {
            try {
                if (!SimSmsNative.ensure(app)) return@thread
                val pushed = JSONObject(SimSmsNative.mmsPush(pdu) ?: "{}")
                when (pushed.optString("type")) {
                    "notification" -> {
                        val rowId = SimProvider.writeNotification(app, pushed, subId) ?: return@thread
                        // Rust says of the row's sender (a number as Android reads it with the SIM's country), as of a text's
                        val from = SimProvider.rowJson(app, "mms", rowId)?.let { SimSmsNative.received(it.toString()) }
                        val blocked = from?.let { JSONObject(it).optBoolean("blocked") } ?: false
                        if (blocked || (!pushed.optBoolean("mmsMobileData", true) && SimSms.onMobileData(app))) {
                            SimProvider.setHeld(app, rowId)
                            SimSms.acknowledge(app, subId, pushed.optString("transactionId"), deferred = true)
                            val row = SimProvider.rowJson(app, "mms", rowId) ?: return@thread
                            val answer = SimSmsNative.received(row.toString())
                            if (answer?.let { JSONObject(it).optBoolean("notify", true) } != false) SimNotifications.show(app, row)
                        } else {
                            SimSms.download(app, subId, pushed, rowId)
                        }
                    }
                    "error" -> Log.w(SimSmsNative.TAG, "An MMS push does not read: ${pushed.optString("reason")}")
                    else -> {}
                }
            } catch (err: Exception) {
                Log.e(SimSmsNative.TAG, "An MMS push was not taken", err)
            } finally {
                pending.finish()
            }
        }
    }
}
