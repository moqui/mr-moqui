// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Base64
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.concurrent.thread

/**
 * A compose from another app or the library's notification (plans/archive/Comms-Messaging2.md §2, *Links*), a translucent
 * trampoline: `SENDTO` (and `VIEW`) of an `sms:`, `smsto:`, `mms:` or `mmsto:` link by its scheme, `SEND` and
 * `SEND_MULTIPLE` by their MIME type (their text, and their pictures and videos, `EXTRA_STREAM`, copied here and kept by
 * Rust as shared files the page sends as an MMS), and the library's own `OPEN` of a thread. Its numbers, text and files
 * are kept with Rust under a nonce, and `MainActivity` (by class name: the library names no class of the app's) is
 * started with `org.moqui.mobile:/sim?nonce=`, so a link sent to this activity alone opens nothing more than the
 * compose. With no numbers and no files the app opens as it is; files with no numbers go to the thread the user opens.
 *
 * A share's files are copied on a thread of their own (a cloud provider downloads first) while the activity stays (the
 * read grant lasts as long as it does), then the compose goes and the activity finishes. Only what [SimShareRules]
 * allows is read: another app's `content:` address, never one the app reads by its own rights; each picture gets a
 * small preview for the composer.
 */
class SimComposeActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        val given = intent
        val sharing = given != null && (given.action == Intent.ACTION_SEND || given.action == Intent.ACTION_SEND_MULTIPLE) &&
            streams(given).isNotEmpty()
        if (given == null || !sharing) {
            handOff(given, JSONArray())
            finish()
            return
        }
        val app = applicationContext
        // what the copy is doing shows, with Cancel; past SHARE_TIMEOUT_MS it is given up, which is said
        setContentView(progressView())
        main.postDelayed(giveUp, SHARE_TIMEOUT_MS)
        thread(name = "sim-compose-share") {
            val files = try {
                shared(given)
            } catch (err: Exception) {
                Log.w(SimSmsNative.TAG, "A share's files were not read", err)
                JSONArray()
            }
            runOnUiThread {
                main.removeCallbacks(giveUp)
                if (dropped || isFinishing || isDestroyed) {
                    removeCopies(files)
                    return@runOnUiThread
                }
                handOff(given, files)
                if (skipped > 0) say(R.string.sim_sms_share_skipped)
                finish()
            }
            sweepCopies(app)
        }
    }

    private val main = android.os.Handler(android.os.Looper.getMainLooper())

    /** The share given up past [SHARE_TIMEOUT_MS], which is said. */
    private val giveUp = Runnable { drop(R.string.sim_sms_share_timed_out) }

    override fun onDestroy() {
        // gone (the user left it, the system took it): the copy keeps nothing, and the time out says nothing
        dropped = true
        main.removeCallbacks(giveUp)
        super.onDestroy()
    }

    /** The share given up (Cancel, or the time out): the copy stops at its next read and keeps nothing. */
    @Volatile private var dropped = false

    /** How many of a share's files were left out (refused, not a picture or video, past the bytes, not read). */
    @Volatile private var skipped = 0

    private fun drop(message: Int) {
        if (dropped) return
        dropped = true
        say(message)
        finish()
    }

    private fun say(message: Int) {
        android.widget.Toast.makeText(applicationContext, getString(message), android.widget.Toast.LENGTH_LONG).show()
    }

    /** A small card over the app shared from: a spinner, what it does, and Cancel. */
    private fun progressView(): android.view.View {
        val density = resources.displayMetrics.density
        val pad = (16 * density).toInt()
        val card = android.widget.LinearLayout(this).apply {
            orientation = android.widget.LinearLayout.HORIZONTAL
            gravity = android.view.Gravity.CENTER_VERTICAL
            setPadding(pad, pad, pad, pad)
            setBackgroundColor(0xF0303030.toInt())
            addView(android.widget.ProgressBar(context).apply { isIndeterminate = true })
            addView(
                android.widget.TextView(context).apply {
                    text = getString(R.string.sim_sms_share_getting)
                    setTextColor(0xFFFFFFFF.toInt())
                    setPadding(pad, 0, pad, 0)
                },
                android.widget.LinearLayout.LayoutParams(0, android.view.ViewGroup.LayoutParams.WRAP_CONTENT, 1f),
            )
            addView(
                android.widget.Button(context).apply {
                    text = getString(R.string.sim_sms_share_cancel)
                    setOnClickListener { drop(R.string.sim_sms_share_cancelled) }
                },
            )
        }
        return android.widget.FrameLayout(this).apply {
            addView(
                card,
                android.widget.FrameLayout.LayoutParams(
                    android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
                    android.view.Gravity.BOTTOM,
                ),
            )
        }
    }

    private fun handOff(intent: Intent?, files: JSONArray) {
        try {
            hand(intent, files)
        } catch (err: Exception) {
            Log.w(SimSmsNative.TAG, "A compose was not taken", err)
        } finally {
            // the copies Rust did not take (moved into its shared files) go, whatever happened
            removeCopies(files)
        }
    }

    private fun hand(intent: Intent?, files: JSONArray) {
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
        val open = if (nonce != null) {
            Intent(Intent.ACTION_VIEW, Uri.parse("org.moqui.mobile:/sim?nonce=$nonce"))
                .setClassName(this, "org.moqui.mobile.MainActivity")
        } else {
            packageManager.getLaunchIntentForPackage(packageName) ?: return
        }
        startActivity(open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }

    /** A `SEND`'s `EXTRA_STREAM` addresses. */
    private fun streams(intent: Intent): List<Uri> = try {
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

    /**
     * A `SEND`'s pictures and videos (`EXTRA_STREAM`, at most [SimShareRules.FILES_MAX], at most
     * [SimShareRules.TOTAL_MAX] bytes in all) copied into the cache for Rust to keep: `[{path, name, contentType, thumb}]`,
     * `thumb` a picture's small JPEG as a data URL. An address [SimShareRules] refuses is not read.
     */
    private fun shared(intent: Intent): JSONArray {
        val out = JSONArray()
        val dir = File(cacheDir, SHARED_DIR).apply { mkdirs() }
        var total = 0L
        for (uri in streams(intent).take(SimShareRules.FILES_MAX)) {
            val authority = uri.authority
            val info = authority?.takeIf { !it.contains('@') }?.let {
                try {
                    packageManager.resolveContentProvider(it, 0)
                } catch (err: Exception) {
                    null
                }
            }
            val provider = info?.packageName
            if (SimShareRules.refused(uri.scheme, authority, packageName, provider, holdsReadPermission(info, uri))) {
                Log.w(SimSmsNative.TAG, "A shared address is refused: ${uri.scheme}://$authority")
                skipped++
                continue
            }
            if (dropped) break
            val type = (contentResolver.getType(uri) ?: "").lowercase()
            if (!SimShareRules.takes(type)) {
                skipped++
                continue
            }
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
            val size = try {
                contentResolver.openInputStream(uri)?.use { input ->
                    file.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        var copied = 0L
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            copied += read
                            if (dropped || total + copied > SimShareRules.TOTAL_MAX) return@use -1L
                            output.write(buffer, 0, read)
                        }
                        copied
                    }
                } ?: -1L
            } catch (err: Exception) {
                Log.w(SimSmsNative.TAG, "A shared file was not read", err)
                -1L
            }
            if (size < 0) {
                if (!dropped) skipped++
                file.delete()
                continue
            }
            total += size
            out.put(
                JSONObject().put("path", file.absolutePath).put("name", name.take(100)).put("contentType", type)
                    .put("thumb", if (type.startsWith("image/")) thumbOf(file) ?: JSONObject.NULL else JSONObject.NULL),
            )
        }
        return out
    }

    /**
     * Whether the app itself holds the read permission of the provider `info` for `uri`: its `readPermission`, or the
     * read permission of a path permission that matches the address's path.
     */
    private fun holdsReadPermission(info: android.content.pm.ProviderInfo?, uri: Uri): Boolean {
        info ?: return false
        val path = uri.path ?: ""
        val permissions = listOfNotNull(info.readPermission) +
            (info.pathPermissions ?: emptyArray()).filter { it.match(path) }.mapNotNull { it.readPermission }
        return permissions.any { checkSelfPermission(it) == android.content.pm.PackageManager.PERMISSION_GRANTED }
    }

    /** A picture's preview for the composer: a JPEG of at most [THUMB_SIDE] px as a data URL; null when it does not read. */
    private fun thumbOf(file: File): String? = try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.absolutePath, bounds)
        var sample = 1
        while (bounds.outWidth / sample > THUMB_SIDE * 2 || bounds.outHeight / sample > THUMB_SIDE * 2) sample *= 2
        val bitmap = BitmapFactory.decodeFile(file.absolutePath, BitmapFactory.Options().apply { inSampleSize = sample })
        bitmap?.let {
            val scale = minOf(1f, THUMB_SIDE.toFloat() / maxOf(it.width, it.height))
            val small = Bitmap.createScaledBitmap(it, (it.width * scale).toInt().coerceAtLeast(1), (it.height * scale).toInt().coerceAtLeast(1), true)
            val out = ByteArrayOutputStream()
            small.compress(Bitmap.CompressFormat.JPEG, 70, out)
            if (small !== it) small.recycle()
            it.recycle()
            "data:image/jpeg;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        }
    } catch (err: Exception) {
        null
    }

    /** The copies of `files` still here (not moved by Rust) removed. */
    private fun removeCopies(files: JSONArray) {
        for (at in 0 until files.length()) File(files.getJSONObject(at).optString("path")).delete()
    }

    /** Copies left by a share that ended before its compose (the process gone) removed once they are an hour old. */
    private fun sweepCopies(context: android.content.Context) {
        val old = System.currentTimeMillis() - 3_600_000L
        File(context.cacheDir, SHARED_DIR).listFiles()?.filter { it.lastModified() < old }?.forEach { it.delete() }
    }

    /** The `body` of a link's query (`sms:+1555?body=Hi`), when it has one. */
    private fun bodyOf(uri: Uri?): String? {
        val query = uri?.schemeSpecificPart?.substringAfter('?', "") ?: return null
        return query.split('&').firstOrNull { it.startsWith("body=") }?.let { Uri.decode(it.removePrefix("body=")) }
    }

    private companion object {
        const val SHARED_DIR = "sim-sms-shared"
        /** How long a share's copy may take (a cloud provider downloads first) before it is given up. */
        const val SHARE_TIMEOUT_MS = 60_000L
        /** The longest side of a picture's preview. */
        const val THUMB_SIDE = 160
    }
}
