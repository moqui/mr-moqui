// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ProviderInfo
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * The files and images another app shares to the app (`SEND`, `SEND_MULTIPLE`, plans/archive/Autofill-Tools.md §3.12): each
 * `content:` address [ShareRules] allows copied to the app's cache (`cache/share`), within its counts and sizes, on a
 * thread of its own (a cloud provider downloads first) while MainActivity stays, whose read grant lasts as long as it
 * does. src/share.rs keeps the copies for the shell's Share to, sends them from there, and deletes them.
 */
object SharedFiles {
    private const val TAG = "moqui-mobile"

    /** The addresses of a share's files: `EXTRA_STREAM`, one or a list. */
    fun streams(intent: Intent): List<Uri> = try {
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
        // a sender's extras that do not unparcel are no share
        emptyList()
    }

    /**
     * The files of `uris` copied, as `[{path, name, contentType}]` for `Native.shared`: at most [ShareRules.FILES_MAX],
     * each refused or too large left out (and counted in the log only by its scheme and authority, never its name).
     * Copies an earlier process left are swept first.
     */
    fun copy(context: Context, uris: List<Uri>): JSONArray {
        val out = JSONArray()
        val dir = File(context.cacheDir, ShareRules.DIR).apply { mkdirs() }
        val old = System.currentTimeMillis() - ShareRules.STALE_MS
        dir.listFiles()?.filter { it.lastModified() < old }?.forEach { it.delete() }
        var total = 0L
        for (uri in uris.take(ShareRules.FILES_MAX)) {
            if (!taken(context, uri)) continue
            val resolver = context.contentResolver
            val type = (resolver.getType(uri) ?: "application/octet-stream").lowercase()
            val name = try {
                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                }
            } catch (err: Exception) {
                null
            }
            val file = File(dir, "${System.nanoTime()}-${out.length()}")
            val size = try {
                resolver.openInputStream(uri)?.use { input ->
                    file.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        var copied = 0L
                        while (true) {
                            val read = input.read(buffer)
                            if (read < 0) break
                            copied += read
                            if (!ShareRules.fits(copied, total)) return@use -1L
                            output.write(buffer, 0, read)
                        }
                        copied
                    }
                } ?: -1L
            } catch (err: Exception) {
                Log.w(TAG, "Share: a shared file was not read: ${err.javaClass.simpleName}")
                -1L
            }
            if (size <= 0) {
                if (size < 0) Log.w(TAG, "Share: a shared file is larger than the app takes")
                file.delete()
                continue
            }
            total += size
            out.put(JSONObject().put("path", file.absolutePath).put("name", ShareRules.name(name)).put("contentType", type))
        }
        return out
    }

    /**
     * Whether an address another app gave, in a share or as the answer of a page's file field, may be read for it
     * ([ShareRules.refused], with [picked] for the latter); a refused one is logged by its scheme and authority only.
     */
    fun taken(context: Context, uri: Uri, picked: Boolean = false): Boolean {
        val authority = uri.authority
        // UserHandle.getUserId, which is not public
        val ownUser = android.os.Process.myUid() / 100_000
        val here = authority?.let { ShareRules.userOf(it) }?.takeIf { (user, _) -> user == null || user == ownUser }?.second
        val info = here?.let {
            try {
                context.packageManager.resolveContentProvider(it, 0)
            } catch (err: Exception) {
                null
            }
        }
        val refused = ShareRules.refused(
            uri.scheme, authority, context.packageName, info?.packageName, holdsReadPermission(context, info, uri), ownUser, picked
        )
        if (refused) Log.w(TAG, "An address another app gave is refused: ${uri.scheme}://$authority")
        return !refused
    }

    /**
     * Whether the app itself holds the read permission of the provider `info` for `uri`: its `readPermission`, or the
     * read permission of a path permission that matches the address's path.
     */
    private fun holdsReadPermission(context: Context, info: ProviderInfo?, uri: Uri): Boolean {
        info ?: return false
        val path = uri.path ?: ""
        val permissions = listOfNotNull(info.readPermission) +
            (info.pathPermissions ?: emptyArray()).filter { it.match(path) }.mapNotNull { it.readPermission }
        return permissions.any { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    }
}
