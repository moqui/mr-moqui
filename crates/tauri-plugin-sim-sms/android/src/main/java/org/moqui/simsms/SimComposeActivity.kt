// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * A compose from another app or the library's notification (plans/Comms-Messaging2.md §2, *Links*), a translucent
 * trampoline: `SENDTO` (and `VIEW`) of an `sms:`, `smsto:`, `mms:` or `mmsto:` link by its scheme, `SEND` and
 * `SEND_MULTIPLE` by their MIME type (their text, and their pictures and videos, `EXTRA_STREAM`, copied here and kept by
 * Rust as shared files the page sends as an MMS), and the library's own `OPEN` of a thread. Its numbers, text and files
 * are kept with Rust under a nonce, and `MainActivity` (by class name: the library names no class of the app's) is
 * started with `org.moqui.mobile:/sim?nonce=`, so a link sent to this activity alone opens nothing more than the
 * compose. With no numbers and no files the app opens as it is; files with no numbers go to the thread the user opens.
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
        var files = JSONArray()
        val (numbers, text) = when (intent.action) {
            Intent.ACTION_SENDTO, Intent.ACTION_VIEW -> Pair(
                SimRespondService.numbersOf(intent.data),
                intent.getStringExtra(Intent.EXTRA_TEXT)
                    ?: intent.getStringExtra("sms_body")
                    ?: bodyOf(intent.data)
                    ?: "",
            )
            Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE -> {
                files = shared(intent)
                Pair(
                    (intent.getStringExtra("address") ?: "").split(',', ';').map { it.trim() }.filter { it.isNotEmpty() },
                    intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() ?: intent.getStringExtra("sms_body") ?: "",
                )
            }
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
        val nonce = if ((numbers.isNotEmpty() || files.length() > 0) && SimSmsNative.ensure(this)) {
            // each number as the threads' keys have it (E.164 with the SIM's country), so Chat opens the thread the
            // number has (a link's 6505551212 is the thread +16505551212), not an empty new one
            val list = JSONArray()
            numbers.take(20).forEach { number ->
                val addr = SimProvider.addr(this, number, null)
                list.put(if (addr.isNull("e164")) number else addr.getString("e164"))
            }
            SimSmsNative.compose(JSONObject().put("numbers", list).put("text", text.take(4000)).put("files", files).toString())
        } else {
            null
        }
        // the copies Rust did not take (a compose it refused) go
        if (nonce == null) {
            for (at in 0 until files.length()) File(files.getJSONObject(at).optString("path")).delete()
        }
        val open = if (nonce != null) {
            Intent(Intent.ACTION_VIEW, Uri.parse("org.moqui.mobile:/sim?nonce=$nonce"))
                .setClassName(this, "org.moqui.mobile.MainActivity")
        } else {
            packageManager.getLaunchIntentForPackage(packageName) ?: return
        }
        startActivity(open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }

    /**
     * A `SEND`'s pictures and videos (`EXTRA_STREAM`, at most [FILES_MAX], each at most [FILE_MAX] bytes) copied into the
     * cache for Rust to keep: `[{path, name, contentType}]`. Only `content:` addresses of other apps are read: a
     * `file:` address, or one of this app's own providers, could name the app's own private files.
     */
    private fun shared(intent: Intent): JSONArray {
        val out = JSONArray()
        val uris: List<Uri> = try {
            if (intent.action == Intent.ACTION_SEND_MULTIPLE) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java) ?: emptyList()
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM) ?: emptyList()
                }
            } else {
                listOfNotNull(
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                    } else {
                        @Suppress("DEPRECATION")
                        intent.getParcelableExtra(Intent.EXTRA_STREAM)
                    },
                )
            }
        } catch (err: Exception) {
            emptyList()
        }
        val dir = File(cacheDir, "sim-sms-shared").apply { mkdirs() }
        for (uri in uris.take(FILES_MAX)) {
            if (uri.scheme != "content" || (uri.authority ?: "").startsWith(packageName)) continue
            val type = (contentResolver.getType(uri) ?: "").lowercase()
            if (!type.startsWith("image/") && !type.startsWith("video/")) continue
            val name = (
                try {
                    contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                        if (it.moveToFirst()) it.getString(0) else null
                    }
                } catch (err: Exception) {
                    null
                }
                ) ?: "file"
            val file = File(dir, "${System.nanoTime()}-${out.length()}")
            val kept = try {
                contentResolver.openInputStream(uri)?.use { input ->
                    file.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        var total = 0L
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            total += read
                            if (total > FILE_MAX) return@use false
                            output.write(buffer, 0, read)
                        }
                        true
                    }
                } ?: false
            } catch (err: Exception) {
                Log.w(SimSmsNative.TAG, "A shared file was not read", err)
                false
            }
            if (!kept) {
                file.delete()
                continue
            }
            out.put(JSONObject().put("path", file.absolutePath).put("name", name.take(100)).put("contentType", type))
        }
        return out
    }

    /** The `body` of a link's query (`sms:+1555?body=Hi`), when it has one. */
    private fun bodyOf(uri: Uri?): String? {
        val query = uri?.schemeSpecificPart?.substringAfter('?', "") ?: return null
        return query.split('&').firstOrNull { it.startsWith("body=") }?.let { Uri.decode(it.removePrefix("body=")) }
    }

    private companion object {
        /** The most files of a share, and the largest (the server's `chat@attachment-max-bytes` default). */
        const val FILES_MAX = 10
        const val FILE_MAX = 25L * 1024 * 1024
    }
}
