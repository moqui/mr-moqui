// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

/**
 * Which `content:` addresses a `SEND` may share into a SIM compose ([SimComposeActivity]), apart from Android so the JVM
 * tests check them. The app reads a shared address with its own rights, so it would be a confused deputy for any
 * provider it reads by its own permissions or owns: refused are an authority with a user id (`0@<authority>`, which
 * names another user's or the app's own provider past a prefix check), the app's own providers (by the package
 * Android resolves the authority to, and by its name), the providers the app reads only by its SMS, contacts and
 * call log permissions, and any provider whose read permission (or a path permission of the address) the app holds.
 */
object SimShareRules {
    /** The providers the app reads by its own permissions (READ_SMS, READ_CONTACTS, READ_CALL_LOG), never for another. */
    val OWN_PERMISSION_AUTHORITIES = setOf("mms", "sms", "mms-sms", "com.android.contacts", "contacts", "call_log", "icc")

    /** The most files of a share and the most bytes of them all: what an MMS carries, its pictures scaled anyway. */
    const val FILES_MAX = 5
    const val TOTAL_MAX = 10L * 1024 * 1024

    /**
     * Whether a shared address of `authority` is refused, for the app `ownPackage`; `providerPackage` the package Android
     * resolves the authority to (null when it resolves none), and `heldPermission` whether the app holds the provider's
     * read permission for the address (its own or a matching path permission): the app would read it by its own right.
     */
    fun refused(scheme: String?, authority: String?, ownPackage: String, providerPackage: String?, heldPermission: Boolean): Boolean {
        if (scheme != "content" || heldPermission) return true
        val name = authority?.trim()?.lowercase() ?: return true
        if (name.isEmpty() || name.contains('@')) return true
        if (providerPackage == ownPackage) return true
        if (name == ownPackage.lowercase() || name.startsWith(ownPackage.lowercase() + ".")) return true
        return name in OWN_PERMISSION_AUTHORITIES || name.startsWith("telephony")
    }

    /** Whether a shared file of `type` is one the compose takes: a picture or a video. */
    fun takes(type: String): Boolean = type.startsWith("image/") || type.startsWith("video/")
}
