// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.Typeface
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.graphics.drawable.IconCompat
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import javax.net.ssl.HttpsURLConnection

/**
 * The sender's face on a chat notification (Comms-Messaging2 row 7): the initials of their name on a color of it, drawn
 * here, as the web draws them ([ChatRules.initials], [ChatRules.avatarColor]), so a face always shows, offline too; and,
 * for an outside sender whose push names an avatar link ([ChatRules.avatarUrl]: https to a public host), that image,
 * fetched in the background over https with no cookie and no redirect, at most [MAX_BYTES], within [TIMEOUT_MS], and kept
 * per account for a day ([ChatRules.AVATAR_FRESH_MS]). A push never carries the image (4096 bytes at most): the first
 * notification of a sender shows the initials and is shown again, silently, with the face once it came. Any failure
 * leaves the initials (and is not asked again for an hour). An account's sign-out removes its faces ([forget]).
 */
object Avatars {
    private const val TAG = "moqui-push"
    /** The side of a drawn or fetched face, in pixels. */
    private const val SIZE = 128
    private const val MAX_BYTES = 256 * 1024
    /** The largest image decoded (each side, before it is scaled down): a small file of a huge image is refused. */
    private const val MAX_SIDE = 4096
    private const val TIMEOUT_MS = 5_000

    /** One fetch at a time, never on the main thread or the push opener's. */
    private val fetcher = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())
    private val fetching: MutableSet<String> = ConcurrentHashMap.newKeySet()
    /** The links that did not come, with when they may be asked again. */
    private val failed = ConcurrentHashMap<String, Long>()

    private fun dir(context: Context, account: String) = File(context.cacheDir, "avatars/$account")

    private fun file(context: Context, account: String, url: String) = File(dir(context, account), ChatRules.avatarKey(url) + ".png")

    /** The face of [name], with the avatar fetched from [url] where it is kept and fresh; null for no initials. */
    fun icon(context: Context, account: String, name: String, url: String?): IconCompat? {
        cached(context, account, url)?.let { return IconCompat.createWithBitmap(it) }
        return initials(name)?.let { IconCompat.createWithBitmap(it) }
    }

    /** The same face for a conversation shortcut, which the launcher masks to its own shape. */
    fun shortcutIcon(context: Context, account: String, name: String, url: String?): IconCompat? {
        val bitmap = cached(context, account, url) ?: initials(name) ?: return null
        return IconCompat.createWithAdaptiveBitmap(bitmap)
    }

    /** Whether the avatar of [url] is to be fetched: a link, not kept fresh, not failed lately. */
    fun wanted(context: Context, account: String, url: String?): Boolean {
        if (url == null) return false
        val saved = file(context, account, url).lastModified()
        if (ChatRules.avatarFresh(saved, System.currentTimeMillis())) return false
        return (failed[url] ?: 0L) <= System.currentTimeMillis()
    }

    /** Fetch the avatar of [url] for [account] in the background; [done] runs on the main thread once it is kept. */
    fun fetch(context: Context, account: String, url: String, done: () -> Unit) {
        if (!wanted(context, account, url) || !fetching.add(url)) return
        val app = context.applicationContext
        fetcher.execute {
            try {
                val bitmap = download(url)
                if (bitmap == null) {
                    failed[url] = System.currentTimeMillis() + ChatRules.AVATAR_RETRY_MS
                    return@execute
                }
                // signed out while the picture came: nothing of its chats is kept
                if (account !in Native.accounts(app)) return@execute
                val target = file(app, account, url)
                target.parentFile?.mkdirs()
                val out = ByteArrayOutputStream()
                bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                val partial = File(target.parentFile, target.name + ".part")
                partial.writeBytes(out.toByteArray())
                if (!partial.renameTo(target)) partial.delete()
                if (account !in Native.accounts(app)) {
                    forget(app, account)
                    return@execute
                }
                main.post(done)
            } catch (err: Exception) {
                failed[url] = System.currentTimeMillis() + ChatRules.AVATAR_RETRY_MS
                Log.i(TAG, "A sender's avatar did not come: ${err.message}")
            } finally {
                fetching.remove(url)
            }
        }
    }

    /** The account is signed out: its faces go (SEC-CLI-100: nothing of its chats stays on the phone). */
    fun forget(context: Context, account: String) {
        try {
            dir(context, account).deleteRecursively()
        } catch (err: Exception) {
            Log.w(TAG, "The avatars of a signed-out account were not removed: ${err.message}")
        }
    }

    private fun cached(context: Context, account: String, url: String?): Bitmap? {
        if (url == null) return null
        val kept = file(context, account, url)
        if (!kept.isFile) return null
        return try {
            BitmapFactory.decodeFile(kept.path)
        } catch (err: Exception) {
            null
        }
    }

    /** The initials of [name] on its color, a square [SIZE] pixels wide; null when the name has none. */
    private fun initials(name: String): Bitmap? {
        val letters = ChatRules.initials(name).takeIf { it.isNotEmpty() } ?: return null
        val bitmap = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(ChatRules.avatarColor(name))
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            // within the middle of the square, which a shortcut's mask keeps
            textSize = SIZE * 0.36f
            textAlign = Paint.Align.CENTER
            typeface = Typeface.DEFAULT_BOLD
        }
        canvas.drawText(letters, SIZE / 2f, SIZE / 2f - (paint.descent() + paint.ascent()) / 2, paint)
        return bitmap
    }

    /**
     * The image at [url] (https only: [ChatRules.avatarUrl]), cut to a centered square of [SIZE] pixels; null for any
     * answer but a 200 of an image of at most [MAX_BYTES] and [MAX_SIDE] pixels a side. No redirect is followed (it could
     * lead off https or into the phone's own network), and no cookie or cache is used.
     */
    private fun download(url: String): Bitmap? {
        val connection = URL(url).openConnection() as? HttpsURLConnection ?: return null
        try {
            connection.connectTimeout = TIMEOUT_MS
            connection.readTimeout = TIMEOUT_MS
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.setRequestProperty("Accept", "image/*")
            if (connection.responseCode != 200) return null
            if (connection.contentType?.lowercase()?.startsWith("image/") != true) return null
            if (connection.contentLengthLong > MAX_BYTES) return null
            val bytes = connection.inputStream.use { readAtMost(it, MAX_BYTES + 1) }
            if (bytes.size > MAX_BYTES) return null
            return square(bytes)
        } finally {
            connection.disconnect()
        }
    }

    private fun readAtMost(input: InputStream, max: Int): ByteArray {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        while (out.size() < max) {
            val read = input.read(buffer, 0, minOf(buffer.size, max - out.size()))
            if (read < 0) break
            out.write(buffer, 0, read)
        }
        return out.toByteArray()
    }

    /** An image's centered square, scaled to [SIZE] pixels, decoded at no more than twice that. */
    private fun square(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        val (width, height) = bounds.outWidth to bounds.outHeight
        if (width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE) return null
        var sample = 1
        while (minOf(width, height) / (sample * 2) >= SIZE * 2) sample *= 2
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
            ?: return null
        val side = minOf(decoded.width, decoded.height)
        val from = Rect((decoded.width - side) / 2, (decoded.height - side) / 2, (decoded.width + side) / 2, (decoded.height + side) / 2)
        val out = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
        Canvas(out).drawBitmap(decoded, from, Rect(0, 0, SIZE, SIZE), Paint(Paint.FILTER_BITMAP_FLAG))
        decoded.recycle()
        return out
    }
}
