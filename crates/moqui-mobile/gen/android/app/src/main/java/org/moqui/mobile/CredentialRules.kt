// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/**
 * The Credential Manager provider's rules apart from Android's classes, so the JVM tests check them
 * (plans/archive/Autofill-Tools.md §3.12, §3.13): what an entry's pending intent carries and its request code, an entry's
 * words, the hex of a client data hash, and which WebAuthn error a refusal is.
 * What may be answered to whom is Rust's (src/passkey.rs).
 */
object CredentialRules {
    /** What a pending intent of [CredentialActivity] is for. */
    const val MODE_UNLOCK = "unlock"
    const val MODE_GET = "get"
    const val MODE_CREATE = "create"
    /** The credential kinds of an entry. */
    const val KIND_PASSWORD = "password"
    const val KIND_PASSKEY = "passkey"

    /** The WebAuthn errors Rust answers a refusal with (`domError`). */
    const val SECURITY = "SecurityError"
    const val NOT_ALLOWED = "NotAllowedError"
    const val INVALID_STATE = "InvalidStateError"
    const val NOT_SUPPORTED = "NotSupportedError"

    /**
     * A pending intent's request code, one for each entry of a response (Android keeps one pending intent per code, so
     * two entries with the same code would open the same item).
     */
    fun requestCode(mode: String, kind: String, vaultId: String, itemId: String, option: Int): Int =
        listOf(mode, kind, vaultId, itemId, option.toString()).joinToString("\u0000").hashCode()

    /**
     * A pending intent's identifier (`Intent.setIdentifier`, part of the intent's identity): the whole of what the entry
     * is for, so no two entries share a pending intent.
     */
    fun identifier(mode: String, kind: String, vaultId: String, itemId: String, option: Int): String =
        listOf(mode, kind, vaultId, itemId, option.toString()).joinToString("/") { it.replace("%", "%25").replace("/", "%2F") }

    /**
     * Whether the person is verified before a passkey is used or made, by a site's `userVerification`: always but for
     * `discouraged` (`required` and `preferred`, the default, both).
     */
    fun needsVerification(userVerification: String?): Boolean = userVerification != "discouraged"

    /** The error Rust named, one of the four; any other name is "not allowed". */
    fun domError(name: String?): String = when (name) {
        SECURITY, INVALID_STATE, NOT_SUPPORTED -> name
        else -> NOT_ALLOWED
    }

    /** An entry's first line: the user name, else the item's name. */
    fun entryTitle(name: String, username: String?): String =
        username?.takeIf { it.isNotBlank() && it != "null" } ?: name

    /** Bytes as lower-case hex (a client data hash for Rust). */
    fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }
}
