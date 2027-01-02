// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.DownloadManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.annotation.RequiresApi
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.FileProvider
import java.io.File
import java.util.Collections

/**
 * The files the pages download, in the phone's Downloads (src/download.rs, through JNI; docs/ui/Mobile-Client.md,
 * Downloads). [start] makes a file for Rust to write, pending in MediaStore: no other app sees it until [done], and
 * [failed] deletes it. Android 8 and 9 have no Downloads an app may write with no permission, so there the file is in
 * the app's own Download folder, under a name of its own until it is whole.
 *
 * The person is told in a message and a notification, whose tap opens the file with an app they choose and whose button
 * shares it, each file's its own ([codes]). Nothing is opened by itself, and a file the phone could install or run is
 * never opened from here: its tap shows the system's Downloads ([DownloadRules.runnable]).
 */
object Downloads {
    private const val TAG = "moqui-mobile"
    private const val CHANNEL = "downloads"
    private const val NOTIFICATION = "download"
    /** A download that takes longer than this is shown under way. */
    private const val SHOW_AFTER_MS = 1_000L
    /** The name of a file not whole yet, in the app's own folder. */
    private const val PART = ".part"

    private val main = Handler(Looper.getMainLooper())
    /** The files being written now: the others that are pending are an ended process's ([sweep]). */
    private val active = Collections.synchronizedSet(HashSet<String>())
    @Volatile private var swept = false

    private val inMediaStore get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q

    /** The app's own Download folder (Android 8 and 9), the FileProvider's `downloads`. */
    private fun ownFolder(context: Context): File =
        (context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: File(context.filesDir, "Download")).apply { mkdirs() }

    /**
     * A new file for [given], a plain name (Rust cleaned it), of the server's [type]: `"<descriptor>\n<id>"`, the
     * descriptor Rust's to write and close, the id the one [done] and [failed] take. Throws when the phone has no place.
     */
    @JvmStatic
    fun start(context: Context, given: String, type: String): String {
        val app = context.applicationContext
        val name = whole(given, type)
        sweep(app)
        val opened: ParcelFileDescriptor
        val id: String
        if (inMediaStore) {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, name)
                put(MediaStore.Downloads.MIME_TYPE, typeOf(name, type))
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val uri = app.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                ?: throw IllegalStateException("MediaStore made no file")
            id = uri.toString()
            active.add(id)
            opened = try {
                app.contentResolver.openFileDescriptor(uri, "w") ?: throw IllegalStateException("MediaStore opened no file")
            } catch (err: Exception) {
                active.remove(id)
                app.contentResolver.delete(uri, null, null)
                throw err
            }
        } else {
            val folder = ownFolder(app)
            val file = File(folder, DownloadRules.free(name) { File(folder, it).exists() || File(folder, it + PART).exists() } + PART)
            opened = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_CREATE)
            id = file.path
            active.add(id)
        }
        main.postDelayed({ if (id in active) underWay(app, id, name) }, SHOW_AFTER_MS)
        return "${opened.detachFd()}\n$id"
    }

    /** The file [id] is whole: shown to the phone's other apps, and the person told. Throws when it could not be. */
    @JvmStatic
    fun done(context: Context, id: String, given: String, type: String) {
        val app = context.applicationContext
        val name = whole(given, type)
        val uri: Uri
        var shown = name
        if (inMediaStore) {
            uri = Uri.parse(id)
            // MediaStore numbers a name it has already, but only to 31: then the file takes another name, by the time
            DownloadRules.keep(name, java.time.LocalDateTime.now()) { other ->
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.IS_PENDING, 0)
                    if (other != null) put(MediaStore.Downloads.DISPLAY_NAME, other)
                }
                check(app.contentResolver.update(uri, values, null, null) == 1) { "MediaStore no longer has the file" }
            }
            app.contentResolver.query(uri, arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) shown = it.getString(0) ?: name
            }
        } else {
            val part = File(id)
            val file = File(part.parentFile, part.name.removeSuffix(PART))
            check(part.renameTo(file)) { "The file was not renamed" }
            shown = file.name
            uri = FileProvider.getUriForFile(app, "${app.packageName}.fileprovider", file)
        }
        active.remove(id)
        saved(app, id, uri, shown, typeOf(shown, type))
    }

    /** The file [id] (empty: none was started) of [name] goes, and the person is told why ([DownloadRules.reason]). */
    @JvmStatic
    fun failed(context: Context, id: String, name: String, why: String) {
        val app = context.applicationContext
        active.remove(id)
        if (id.isNotEmpty()) delete(app, id)
        val (reason, status) = DownloadRules.reason(why)
        val text = when (reason) {
            DownloadRules.Reason.SPACE -> app.getString(R.string.download_no_space, name)
            DownloadRules.Reason.CUT -> app.getString(R.string.download_cut, name)
            DownloadRules.Reason.REFUSED -> app.getString(R.string.download_refused, name, status)
            DownloadRules.Reason.MANY -> app.getString(R.string.download_many, name)
            DownloadRules.Reason.ACCOUNT -> app.getString(R.string.download_account, name)
            DownloadRules.Reason.OTHER -> app.getString(R.string.download_failed, name)
        }
        tell(app, id.ifEmpty { name }, text, builder(app).setContentTitle(name).setContentText(text).setStyle(NotificationCompat.BigTextStyle().bigText(text)))
    }

    private fun delete(app: Context, id: String) {
        try {
            if (inMediaStore) app.contentResolver.delete(Uri.parse(id), null, null) else File(id).delete()
        } catch (err: Exception) {
            Log.e(TAG, "Downloads: a file not whole was not deleted", err)
        }
    }

    /** The files an ended process left not whole go, once in each process: at the app's start, or before the first new one. */
    @JvmStatic
    fun sweep(context: Context) {
        synchronized(this) {
            if (swept) return
            swept = true
        }
        try {
            val left = if (inMediaStore) pending(context) else {
                ownFolder(context).listFiles()?.filter { it.name.endsWith(PART) }?.map { it.path } ?: emptyList()
            }
            for (id in left) if (id !in active) {
                delete(context, id)
                NotificationManagerCompat.from(context).cancel(NOTIFICATION, id.hashCode())
            }
            if (left.isNotEmpty()) Log.i(TAG, "Downloads: ${left.size} files an ended process left not whole are deleted")
        } catch (err: Exception) {
            Log.w(TAG, "Downloads: the files left not whole were not looked for", err)
        }
    }

    /** The app's own files pending in MediaStore. */
    @RequiresApi(Build.VERSION_CODES.Q)
    private fun pending(context: Context): List<String> {
        val collection = MediaStore.Downloads.EXTERNAL_CONTENT_URI
        val where = "${MediaStore.Downloads.IS_PENDING} = 1 AND ${MediaStore.Downloads.OWNER_PACKAGE_NAME} = ?"
        val mine = arrayOf(context.packageName)
        val columns = arrayOf(MediaStore.Downloads._ID)
        val rows = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val query = android.os.Bundle().apply {
                putString(android.content.ContentResolver.QUERY_ARG_SQL_SELECTION, where)
                putStringArray(android.content.ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, mine)
                putInt(MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.MATCH_INCLUDE)
            }
            context.contentResolver.query(collection, columns, query, null)
        } else {
            @Suppress("DEPRECATION")
            context.contentResolver.query(MediaStore.setIncludePending(collection), columns, where, mine, null)
        }
        return rows?.use { row ->
            generateSequence { if (row.moveToNext()) ContentUris.withAppendedId(collection, row.getLong(0)).toString() else null }.toList()
        } ?: emptyList()
    }

    /** [DownloadRules.whole]: the name a file is saved under, and asked about. */
    internal fun whole(name: String, type: String): String =
        DownloadRules.whole(name, type) { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }

    private fun typeOf(name: String, type: String): String =
        DownloadRules.type(name, type) { MimeTypeMap.getSingleton().getMimeTypeFromExtension(it) }

    private fun builder(app: Context): NotificationCompat.Builder {
        val manager = app.getSystemService(NotificationManager::class.java)
        if (manager != null && manager.getNotificationChannel(CHANNEL) == null) {
            // in the shade with no sound: the message on the screen says it too
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, app.getString(R.string.channel_downloads), NotificationManager.IMPORTANCE_LOW)
            )
        }
        return NotificationCompat.Builder(app, CHANNEL).setSmallIcon(R.mipmap.ic_launcher).setAutoCancel(true)
    }

    private fun notify(app: Context, id: String, builder: NotificationCompat.Builder) {
        try {
            NotificationManagerCompat.from(app).notify(NOTIFICATION, id.hashCode(), builder.build())
        } catch (denied: SecurityException) {
            // no notifications for this app: the message says it alone
        }
    }

    private fun underWay(app: Context, id: String, name: String) {
        notify(app, id, builder(app).setContentTitle(name).setContentText(app.getString(R.string.download_under_way)).setOngoing(true).setProgress(0, 0, true))
        // one that ended meanwhile was told before this
        if (id !in active) NotificationManagerCompat.from(app).cancel(NOTIFICATION, id.hashCode())
    }

    /** [text] on the screen, and the notification. On the main thread, after an [underWay] posted before it. */
    private fun tell(app: Context, id: String, text: String, builder: NotificationCompat.Builder) {
        main.post {
            notify(app, id, builder)
            Toast.makeText(app, text, Toast.LENGTH_LONG).show()
        }
    }

    /**
     * The request codes of a file's Open and Share. Both are Android's chooser with the file in its extras, by which
     * Android does not tell two PendingIntents apart: with a code of another file's one would open that file. Counted in
     * the preferences, as a notification outlives the process.
     */
    @Synchronized
    private fun codes(app: Context): Pair<Int, Int> {
        val prefs = app.getSharedPreferences("moqui-downloads", Context.MODE_PRIVATE)
        val (codes, next) = DownloadRules.codes(prefs.getInt("nextCode", 0))
        prefs.edit().putInt("nextCode", next).commit()
        return codes
    }

    private fun saved(app: Context, id: String, uri: Uri, name: String, type: String) {
        val text = app.getString(if (inMediaStore) R.string.download_saved else R.string.download_saved_app, name)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val read = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK
        val open = if (DownloadRules.runnable(name, type)) {
            Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        } else {
            Intent.createChooser(Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(read), name).addFlags(read)
        }
        val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri).addFlags(read)
        send.clipData = ClipData.newRawUri(name, uri)
        val share = Intent.createChooser(send, name).addFlags(read)
        val (openCode, shareCode) = codes(app)
        tell(
            app, id, text,
            builder(app).setContentTitle(name).setContentText(text)
                .setContentIntent(PendingIntent.getActivity(app, openCode, open, flags))
                .addAction(0, app.getString(R.string.download_share), PendingIntent.getActivity(app, shareCode, share, flags)),
        )
    }
}

/**
 * The app's own question before a page saves a file with no tap of the person's (src/download_ask.rs `Gate`, which asks one
 * at a time; docs/ui/Mobile-Client.md, Downloads): the file's name and the server's, guarded as the vault's question is
 * ([VaultConfirm]). By the same gate the question before a page's link opens another app with no such tap ([askLink]).
 */
object DownloadQuestion {
    /** The longest the question waits: no answer is a no. */
    private const val WAIT_S = 60L

    private val main = Handler(Looper.getMainLooper())
    /** The page shown, by Rust's count. */
    @Volatile private var page = 0L
    /** The question open. */
    private var shown: OpenQuestion? = null

    /**
     * `yes` or `no` for the file [name] of the type [type] of the page numbered [page], from the server [server] (empty:
     * the app's own page), named as it will be saved; or `notAsked` when the app is not in front. Waits for the answer, so
     * never on the main thread.
     */
    @JvmStatic
    fun ask(context: Context, name: String, type: String, server: String, page: Long): String =
        asked(context, R.string.download_ask_title, R.string.download_ask_text, Downloads.whole(name, type), R.string.download_ask_save, R.string.download_ask_no, server, page)

    /** The same for a [link] that another app would open. */
    @JvmStatic
    fun askLink(context: Context, link: String, server: String, page: Long): String =
        asked(context, R.string.link_ask_title, R.string.link_ask_text, link, R.string.link_ask_open, R.string.link_ask_no, server, page)

    /** The answer to the question [title], whose [text] names the server and [what]. */
    private fun asked(context: Context, title: Int, text: Int, what: String, accept: Int, refuse: Int, server: String, page: Long): String {
        val activity = CallManager.appActivity()
        if (activity == null || !LocationShare.foreground) return "notAsked"
        val app = context.applicationContext
        val from = server.ifEmpty { app.getString(R.string.app_name) }
        val said = AppQuestion.ask(
            activity, title, app.getString(text, from, what), accept, refuse, WAIT_S, wanted = { page >= this.page }, opened = { shown = it },
        )
        return when (said) {
            AppQuestion.Said.YES -> "yes"
            AppQuestion.Said.NO, AppQuestion.Said.NONE -> "no"
            AppQuestion.Said.NOT_SHOWN -> "notAsked"
        }
    }

    /** The page numbered [page] is the one shown now: the question of a page before it goes. */
    @JvmStatic
    fun page(page: Long) {
        this.page = page
        main.post { shown?.close() }
    }
}

/**
 * Which touches of the app's window are a tap (MainActivity): one finger down and up again within [slop] pixels, not
 * through another app's window. A scroll, a pinch and a touch taken back are none.
 */
class TapWatch(private val slop: Float) {
    private var down: Pair<Float, Float>? = null

    /** Whether the touch event ([action], as `MotionEvent.getActionMasked`) ends a tap. */
    fun taps(action: Int, x: Float, y: Float, obscured: Boolean): Boolean {
        val from = down
        when (action) {
            MotionEvent.ACTION_DOWN -> down = if (obscured) null else Pair(x, y)
            MotionEvent.ACTION_MOVE -> if (from != null && moved(from, x, y)) down = null
            MotionEvent.ACTION_UP -> {
                down = null
                return from != null && !obscured && !moved(from, x, y)
            }
            else -> down = null
        }
        return false
    }

    private fun moved(from: Pair<Float, Float>, x: Float, y: Float) = Math.hypot((x - from.first).toDouble(), (y - from.second).toDouble()) > slop

    companion object {
        /** Whether a key pressed acts on what has the focus, as a tap does. */
        fun presses(keyCode: Int): Boolean = keyCode in listOf(
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER, KeyEvent.KEYCODE_SPACE, KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_BUTTON_A
        )
    }
}

/** [Downloads]' decisions that need no Android (JVM-tested: DownloadRulesTest). */
object DownloadRules {
    enum class Reason { SPACE, CUT, REFUSED, MANY, ACCOUNT, OTHER }

    /** The request codes of the file numbered [next] (its Open, its Share), no other file's, and the next file's number. */
    fun codes(next: Int): Pair<Pair<Int, Int>, Int> = Pair(Pair(next, next + 1), next + 2)

    /**
     * A file kept by [take], under its own name (null), else under [name] with the time [now] in it: once more, whose
     * failure is the file's.
     */
    fun keep(name: String, now: java.time.LocalDateTime, take: (String?) -> Unit) {
        try {
            take(null)
        } catch (err: IllegalStateException) {
            // MediaStore's word that it numbers this name no further
            val dot = name.lastIndexOf('.').takeIf { it > 0 } ?: name.length
            val time = now.format(java.time.format.DateTimeFormatter.ofPattern("yyyy-MM-dd HHmmss"))
            take("${name.substring(0, dot)} $time${name.substring(dot)}")
        }
    }

    /** Why a file was not saved, as src/download.rs `Why::text` says it, with the server's status when it refused. */
    fun reason(why: String): Pair<Reason, Int> {
        val status = why.substringAfter(' ', "").toIntOrNull() ?: 0
        return when (why.substringBefore(' ')) {
            "space" -> Reason.SPACE
            "cut" -> Reason.CUT
            "refused" -> Reason.REFUSED
            "many" -> Reason.MANY
            "account" -> Reason.ACCOUNT
            else -> Reason.OTHER
        } to status
    }

    private const val ANY = "application/octet-stream"

    private fun extension(name: String): String = name.substringAfterLast('.', "").lowercase()

    /**
     * [name] with the ending of the server's type [given] ([ofType]) when it has none. Given here rather than by
     * MediaStore, so that the person is asked about the file that is saved: an "invoice" may be an app.
     */
    fun whole(name: String, given: String, ofType: (String) -> String?): String {
        if (extension(name).isNotEmpty()) return name
        return plain(given)?.let(ofType)?.takeIf { it.isNotEmpty() }?.let { "$name.$it" } ?: name
    }

    /** The server's type with no parameters, when it is one. */
    private fun plain(given: String): String? =
        given.substringBefore(';').trim().lowercase().takeIf { Regex("^[a-z0-9.+-]+/[a-z0-9.+-]+$").matches(it) }

    /**
     * The type a file is kept with: its extension's ([ofExtension]) when that is known, so MediaStore does not add
     * another extension to the name; the server's ([given]) for a name with none; else none in particular.
     */
    fun type(name: String, given: String, ofExtension: (String) -> String?): String {
        val extension = extension(name)
        if (extension.isNotEmpty()) return ofExtension(extension) ?: ANY
        return plain(given) ?: ANY
    }

    private val RUNS = setOf("apk", "apks", "apkm", "xapk", "aab", "apex", "dex", "jar", "sh", "so")

    /** Whether the phone could install or run a file: it is never opened from its notification. */
    fun runnable(name: String, type: String): Boolean =
        extension(name) in RUNS || type.contains("android.package-archive") || type.contains("java-archive")

    /** [name], or numbered as MediaStore does (`a (1).txt`) when it is [taken]. */
    fun free(name: String, taken: (String) -> Boolean): String {
        if (!taken(name)) return name
        val dot = name.lastIndexOf('.').takeIf { it > 0 } ?: name.length
        return generateSequence(1) { it + 1 }.map { "${name.substring(0, dot)} ($it)${name.substring(dot)}" }.first { !taken(it) }
    }
}
