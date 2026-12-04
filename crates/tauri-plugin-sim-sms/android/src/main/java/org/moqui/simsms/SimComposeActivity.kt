// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject

/**
 * A compose from another app or the library's notification (plans/Comms-Messaging2.md §2, *Links*), a translucent
 * trampoline: `SENDTO` (and `VIEW`) of an `sms:`, `smsto:`, `mms:` or `mmsto:` link by its scheme, `SEND` and
 * `SEND_MULTIPLE` by their MIME type (their text; a file is not carried), and the library's own `OPEN` of a thread. Its
 * numbers and text are kept with Rust under a nonce, and `MainActivity` (by class name: the library names no class of
 * the app's) is started with `org.moqui.mobile:/sim?nonce=`, so a link sent to this activity alone opens nothing
 * more than the compose. With no numbers the app opens as it is.
 */
class SimComposeActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        try {
            hand(intent)
        } catch (err: Exception) {
            Log.w(SimSmsNative.TAG, "A compose was not taken", err)
        }
        finish()
    }

    private fun hand(intent: Intent?) {
        intent ?: return
        val (numbers, text) = when (intent.action) {
            Intent.ACTION_SENDTO, Intent.ACTION_VIEW -> Pair(
                SimRespondService.numbersOf(intent.data),
                intent.getStringExtra(Intent.EXTRA_TEXT)
                    ?: intent.getStringExtra("sms_body")
                    ?: bodyOf(intent.data)
                    ?: "",
            )
            Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE -> Pair(
                (intent.getStringExtra("address") ?: "").split(',', ';').map { it.trim() }.filter { it.isNotEmpty() },
                intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() ?: intent.getStringExtra("sms_body") ?: "",
            )
            SimNotifications.ACTION_OPEN -> {
                // only the library's own notification opens a thread here
                if (intent.getStringExtra("key") != SimNotifications.openKey(this)) return
                val threadId = intent.getLongExtra("threadId", -1L)
                SimProvider.markRead(this, threadId)
                SimNotifications.cancel(this, threadId)
                Pair(SimProvider.recipients(this, threadId), "")
            }
            else -> return
        }
        val nonce = if (numbers.isNotEmpty() && SimSmsNative.ensure(this)) {
            // each number as the threads' keys have it (E.164 with the SIM's country), so Chat opens the thread the
            // number has (a link's 6505551212 is the thread +16505551212), not an empty new one
            val list = JSONArray()
            numbers.take(20).forEach { number ->
                val e164 = SimProvider.addr(this, number, null).optString("e164", "")
                list.put(if (e164.isNotEmpty() && e164 != "null") e164 else number)
            }
            SimSmsNative.compose(JSONObject().put("numbers", list).put("text", text.take(4000)).toString())
        } else {
            null
        }
        val open = if (nonce != null) {
            Intent(Intent.ACTION_VIEW, Uri.parse("org.moqui.mobile:/sim?nonce=$nonce"))
                .setClassName(this, "org.moqui.mobile.MainActivity")
        } else {
            packageManager.getLaunchIntentForPackage(packageName) ?: return
        }
        startActivity(open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }

    /** The `body` of a link's query (`sms:+1555?body=Hi`), when it has one. */
    private fun bodyOf(uri: Uri?): String? {
        val query = uri?.schemeSpecificPart?.substringAfter('?', "") ?: return null
        return query.split('&').firstOrNull { it.startsWith("body=") }?.let { Uri.decode(it.removePrefix("body=")) }
    }
}
