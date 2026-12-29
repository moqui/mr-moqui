// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/**
 * What a share to the app may bring ([SharedFiles], plans/archive/Autofill-Tools.md §3.12), apart from Android so the JVM tests
 * check it. The app reads a shared address with its own rights, so it would be a confused deputy for any provider it
 * reads by its own permissions or owns: refused are any scheme but `content:`, an authority with another user's id
 * (`10@<authority>`) unless Android's picker answered with it (its Work tab: Android lets the app read that one file),
 * the app's own providers (by the package Android resolves the authority to, and by its name, with this user's id
 * before it or not), the providers the app reads by its contacts
 * permission (and the phone APK's SMS and call log ones), and any provider whose read permission (or a path permission
 * of the address) the app holds. The counts and sizes are src/share.rs's.
 */
object ShareRules {
    /** The providers the app reads by its own permissions, never for another app. */
    val OWN_PERMISSION_AUTHORITIES = setOf("com.android.contacts", "contacts", "call_log", "mms", "sms", "mms-sms", "icc")

    /** The most files of one share (src/share.rs FILES_MAX). */
    const val FILES_MAX = 10

    /** The largest file: what the server's `capture#File` keeps (src/share.rs FILE_MAX). */
    const val FILE_MAX = 20L * 1024 * 1024

    /** The most bytes of one share's files together, in the app's cache until they are sent. */
    const val TOTAL_MAX = 60L * 1024 * 1024

    /** The folder of the app's cache the copies go to (src/share.rs takes only a file in a folder of this name). */
    const val DIR = "share"

    /** A copy a process left behind (it ended before the share was sent) is deleted once it is this old. */
    const val STALE_MS = 3_600_000L

    /**
     * Whether a shared address of `authority` is refused, for the app `ownPackage`; `providerPackage` the package Android
     * resolves the authority to (null when it resolves none), and `heldPermission` whether the app holds the provider's
     * read permission for the address (its own or a matching path permission): the app would read it by its own right.
     * `ownUser` is the id of the user the app runs for, and `picked` that the address is a file field's answer.
     */
    fun refused(
        scheme: String?, authority: String?, ownPackage: String, providerPackage: String?, heldPermission: Boolean,
        ownUser: Int = 0, picked: Boolean = false,
    ): Boolean {
        if (scheme != "content" || heldPermission) return true
        val given = authority?.trim()?.lowercase() ?: return true
        val (user, name) = userOf(given) ?: return true
        if (name.isEmpty()) return true
        if (user != null && user != ownUser) return !picked
        if (providerPackage == ownPackage) return true
        if (name == ownPackage.lowercase() || name.startsWith(ownPackage.lowercase() + ".")) return true
        return name in OWN_PERMISSION_AUTHORITIES || name.startsWith("telephony")
    }

    /**
     * The user id an authority names (`10@<authority>`, null for none) and the authority alone, as Android reads it;
     * null when what is before the last `@` is no user's id (0 or above).
     */
    fun userOf(authority: String): Pair<Int?, String>? {
        val at = authority.lastIndexOf('@')
        if (at < 0) return Pair(null, authority)
        val user = authority.substring(0, at).toIntOrNull()?.takeIf { it >= 0 } ?: return null
        return Pair(user, authority.substring(at + 1))
    }

    /**
     * Whether `copied` bytes of a file may go on being copied when the share's earlier files took `total`: at most
     * [FILE_MAX] for one file and [TOTAL_MAX] for them all.
     */
    fun fits(copied: Long, total: Long): Boolean = copied <= FILE_MAX && total + copied <= TOTAL_MAX

    /** A shared file's name as the sending app gave it: its last path segment, no control character, at most 120. */
    fun name(given: String?): String {
        val last = (given ?: "").substringAfterLast('/').substringAfterLast('\\')
        val clean = last.filter { !it.isISOControl() }.trim().take(120)
        return clean.ifEmpty { "file" }
    }
}
