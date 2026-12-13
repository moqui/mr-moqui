// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Service
import android.content.Intent
import android.net.Uri
import android.os.IBinder
import android.telephony.TelephonyManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * A quick reply to a call (`RESPOND_VIA_MESSAGE`, which only Android may start, with `SEND_RESPOND_VIA_MESSAGE`): the
 * text goes to the caller's number on the SIM, by Rust as any send of the phone's, and is written to the provider.
 */
class SimRespondService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action != TelephonyManager.ACTION_RESPOND_VIA_MESSAGE) {
            stopSelf(startId)
            return START_NOT_STICKY
        }
        val numbers = numbersOf(intent.data)
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)
            ?: intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
            ?: ""
        val app = applicationContext
        thread(name = "sim-sms-respond") {
            try {
                if (numbers.isNotEmpty() && text.isNotBlank() && SimRole.held(app) && SimSmsNative.ensure(app)) {
                    val list = JSONArray()
                    numbers.forEach { list.put(it) }
                    SimSmsNative.reply(JSONObject().put("numbers", list).put("text", text).toString())
                }
            } catch (err: Exception) {
                Log.e(SimSmsNative.TAG, "A quick reply was not sent", err)
            } finally {
                stopSelf(startId)
            }
        }
        return START_NOT_STICKY
    }

    companion object {
        /** The numbers of an `sms:`, `smsto:`, `mms:` or `mmsto:` URI (several apart by `,` or `;`), its query left off. */
        fun numbersOf(uri: Uri?): List<String> {
            if (uri == null || uri.scheme !in setOf("sms", "smsto", "mms", "mmsto")) return emptyList()
            val part = Uri.decode(uri.schemeSpecificPart ?: "").substringBefore('?')
            return part.split(',', ';').map { it.trim() }.filter { it.isNotEmpty() }.take(20)
        }
    }
}
