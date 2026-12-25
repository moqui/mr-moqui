// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.telephony.SmsManager
import android.telephony.SmsMessage
import android.util.Log
import androidx.core.app.RemoteInput
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

/**
 * The library's own PendingIntents (not exported): an SMS part sent or delivered, an MMS sent or fetched, the MMSC
 * told, and a notification's Reply, Mark read and Copy code. Each is handed to Rust (which answers the server's
 * delivery, keeps an MMS's Message-ID, and queues the user's own text for the server) and the provider row set; off the
 * main thread.
 */
class SimSentReceiver : BroadcastReceiver() {
    private companion object {
        /** The largest MMS read, as Rust's (src/pdu/mod.rs MAX_PDU): one over it is not taken into memory. */
        const val MAX_PDU = 2L * 1024 * 1024
    }

    override fun onReceive(context: Context, intent: Intent) {
        val code = resultCode
        val app = context.applicationContext
        // Copy code needs no Rust: the code (the data URI's, which a fill-in cannot change) to the clipboard
        if (intent.action == SimNotifications.ACTION_COPY) {
            intent.data?.getQueryParameter(SimNotifications.CODE)?.let { SimNotifications.copyCode(app, it) }
            return
        }
        val pending = goAsync()
        thread(name = "sim-sms-result") {
            try {
                if (SimSmsNative.ensure(app)) handle(app, intent, code)
            } catch (err: Exception) {
                Log.e(SimSmsNative.TAG, "A text's result was not taken (${intent.action})", err)
            } finally {
                pending.finish()
            }
        }
    }

    private fun handle(context: Context, intent: Intent, code: Int) {
        val tag = intent.getStringExtra("tag") ?: ""
        val rowId = intent.getLongExtra("rowId", -1L)
        when (intent.action) {
            SimSms.ACTION_SENT -> {
                val count = intent.getIntExtra("count", 1)
                val answer = JSONObject(SimSmsNative.sent(tag, count, code) ?: "{}")
                if (!answer.optBoolean("done") || rowId < 0) return
                val ok = answer.optBoolean("ok")
                SimProvider.setSmsSent(context, rowId, ok, code)
                if (ok) SimProvider.rowJson(context, "sms", rowId)?.let { SimSmsNative.outgoing(it.toString()) }
            }
            SimSms.ACTION_DELIVERED -> {
                val pdu = intent.getByteArrayExtra("pdu")
                val format = intent.getStringExtra("format")
                val ok = pdu != null && try {
                    // TP-Status: 0x00 to 0x1F is received
                    (SmsMessage.createFromPdu(pdu, format)?.status ?: 0x40) < 0x20
                } catch (err: Exception) {
                    false
                }
                if (rowId >= 0) SimProvider.setSmsDelivered(context, rowId, ok)
                SimSmsNative.delivered(tag, ok)
            }
            SimSms.ACTION_MMS_SENT -> {
                val conf = intent.getByteArrayExtra(SmsManager.EXTRA_MMS_DATA)
                val answer = JSONObject(SimSmsNative.mmsSent(tag, code, conf) ?: "{}")
                intent.getStringExtra("file")?.let { File(it).delete() }
                if (!answer.optBoolean("done") || rowId < 0) return
                val ok = answer.optBoolean("ok")
                val messageId = if (answer.isNull("messageId")) null else answer.optString("messageId")
                SimProvider.setMmsSent(context, rowId, ok, messageId)
                if (ok) SimProvider.rowJson(context, "mms", rowId)?.let { SimSmsNative.outgoing(it.toString()) }
            }
            SimSms.ACTION_MMS_DOWNLOADED -> downloaded(context, intent, code, rowId)
            SimSms.ACTION_MMS_ACKED -> intent.getStringExtra("file")?.let { File(it).delete() }
            SimNotifications.ACTION_REPLY -> {
                // only the RemoteInput's result is taken from the fill-in; the thread and SIM are the data URI's
                // (simsms://<action>/<threadId>/<subId>), which a fill-in cannot change
                val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(SimNotifications.REPLY_KEY)?.toString()
                val segments = intent.data?.pathSegments ?: emptyList()
                val threadId = segments.getOrNull(0)?.toLongOrNull() ?: -1L
                if (text.isNullOrBlank() || threadId < 0) return
                val numbers = JSONArray()
                SimProvider.recipients(context, threadId).forEach { numbers.put(it) }
                val subId = segments.getOrNull(1)?.toIntOrNull() ?: -1
                SimSmsNative.reply(
                    JSONObject().put("threadId", threadId).put("numbers", numbers).put("text", text)
                        .put("subId", if (subId >= 0) subId else JSONObject.NULL).toString(),
                )
                SimProvider.markRead(context, threadId)
                SimNotifications.replied(context, threadId)
            }
            SimNotifications.ACTION_READ -> {
                val threadId = intent.getLongExtra("threadId", -1L)
                if (threadId < 0) return
                SimProvider.markRead(context, threadId)
                SimNotifications.cancel(context, threadId)
            }
        }
    }

    /**
     * An MMS fetched: decoded by Rust, written in place of its notification, the MMSC told (an m-acknowledge-ind for one
     * fetched by hand, `byHand`), then notified. One that failed stays, failed to download, with Retry.
     */
    private fun downloaded(context: Context, intent: Intent, code: Int, rowId: Long) {
        val file = File(intent.getStringExtra("file") ?: return)
        val subId = intent.getIntExtra("subId", -1).takeIf { it >= 0 }
        val byHand = intent.getBooleanExtra("byHand", false)
        // the notification's transaction (an m-notifyresp-ind answers it)
        val notified = intent.getStringExtra("transactionId") ?: ""
        try {
            if (code != Activity.RESULT_OK || !file.exists()) {
                failed(context, rowId, 192, subId, notified, byHand)
                return
            }
            if (file.length() > MAX_PDU) {
                Log.w(SimSmsNative.TAG, "A fetched MMS of ${file.length()} bytes is larger than one is read")
                failed(context, rowId, 224, subId, notified, byHand)
                return
            }
            val fetched = JSONObject(SimSmsNative.mmsDownloaded(file.readBytes()) ?: "{}")
            if (!fetched.optBoolean("ok")) {
                failed(context, rowId, fetched.optInt("status", 224).takeIf { it >= 192 } ?: 224, subId, notified, byHand)
                return
            }
            val id = SimProvider.writeRetrieved(context, fetched, rowId, subId) ?: return
            if (byHand) {
                // a fetch by hand is answered by an m-acknowledge-ind of the M-Retrieve.conf's own Transaction-ID, and
                // none when it has none (as AOSP's RetrieveTransaction)
                val retrieved = if (fetched.isNull("transactionId")) "" else fetched.optString("transactionId")
                SimSms.acknowledge(context, subId, retrieved, byHand = true)
            } else {
                SimSms.acknowledge(context, subId, notified)
            }
            val row = SimProvider.rowJson(context, "mms", id) ?: return
            val answer = SimSmsNative.received(row.toString())
            val notify = answer?.let { JSONObject(it).optBoolean("notify", true) } ?: true
            if (notify) SimNotifications.show(context, row)
        } finally {
            file.delete()
        }
    }

    /**
     * A fetch failed: the row kept failed to download (Retry), and the page told (Rust's received, not notified). An
     * automatic fetch's notification is answered Deferred (as AOSP does), so a later Retry's m-acknowledge-ind answers a
     * deferred transaction.
     */
    private fun failed(context: Context, rowId: Long, status: Int, subId: Int?, transactionId: String, byHand: Boolean) {
        SimProvider.setNotificationFailed(context, rowId, status)
        if (!byHand) SimSms.acknowledge(context, subId, transactionId, deferred = true)
        SimProvider.rowJson(context, "mms", rowId)?.let { SimSmsNative.received(it.toString()) }
    }
}
