// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.text.InputType

/**
 * The autofill service's field rules (plans/archive/Autofill-Tools.md §3.12), apart from Android's views so the JVM tests check
 * them: which kind a field is, by its autofill hints, then a web field's attributes, then its input type; and what a
 * save request holds, its username and password (a new password over the current one, as a change of password form
 * has both).
 */
object AutofillRules {
    const val USERNAME = "username"
    const val PASSWORD = "password"
    const val NEW_PASSWORD = "newPassword"

    /**
     * A field's kind ([USERNAME], [PASSWORD], [NEW_PASSWORD]) or null (a one-time code, anything else): its autofill
     * `hints`, then a web field's `attributes` (names in lower case), then its `inputType`.
     */
    fun kind(hints: List<String>, attributes: Map<String, String>?, inputType: Int): String? {
        val lower = hints.map { it.lowercase() }
        if (lower.any { it.contains("otp") || it.contains("one-time") || it.contains("onetime") }) return null
        if (lower.any { it.contains("password") }) return if (lower.any { it.contains("new") }) NEW_PASSWORD else PASSWORD
        if (lower.any { it == "username" || it == "emailaddress" || it == "email" }) return USERNAME
        attributes?.let { map ->
            val auto = map["autocomplete"]?.lowercase() ?: ""
            val type = map["type"]?.lowercase() ?: ""
            if (auto.contains("one-time-code")) return null
            if (auto.contains("new-password")) return NEW_PASSWORD
            if (type == "password") return PASSWORD
            if (auto.contains("username") || auto.contains("email") || type == "email") return USERNAME
        }
        val variation = inputType and InputType.TYPE_MASK_VARIATION
        if (inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
            if (variation == InputType.TYPE_TEXT_VARIATION_PASSWORD || variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD) {
                return PASSWORD
            }
            if (variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS || variation == InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS) {
                return USERNAME
            }
        }
        return null
    }

    /** A sign-in a save request holds: its username ("" for none) and password, a char array the caller clears. */
    class Picked(val username: String, val password: CharArray)

    /** The most characters of a username and a password a save takes (src/autofill.rs clips and refuses past these). */
    const val USERNAME_MAX = 300
    const val PASSWORD_MAX = 1000

    /**
     * The sign-in of a save request's fields (each a kind and its text, in the order of the screens and their views):
     * the last new password, else the last password; the last username. Null with no password, or one too long.
     */
    fun pick(fields: List<Pair<String, CharSequence?>>): Picked? {
        val filled = fields.filter { !it.second.isNullOrEmpty() }
        val password = filled.lastOrNull { it.first == NEW_PASSWORD }?.second
            ?: filled.lastOrNull { it.first == PASSWORD }?.second
            ?: return null
        if (password.length > PASSWORD_MAX) return null
        val username = filled.lastOrNull { it.first == USERNAME }?.second?.toString()?.trim()?.take(USERNAME_MAX) ?: ""
        return Picked(username, CharArray(password.length) { password[it] })
    }

    /**
     * A password's UTF-8 bytes for `Native.autofillSave`, made with no String of it into a buffer sized once (so no
     * grown copy is left), which is cleared; null when it does not encode (an unpaired surrogate), which the caller
     * says. The caller clears the array it gets.
     */
    fun utf8(password: CharArray): ByteArray? {
        val encoder = Charsets.UTF_8.newEncoder()
            .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
            .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
        val buffer = ByteArray((encoder.maxBytesPerChar() * password.size).toInt().coerceAtLeast(1))
        val out = java.nio.ByteBuffer.wrap(buffer)
        try {
            val encoded = encoder.encode(java.nio.CharBuffer.wrap(password), out, true)
            if (encoded.isError) return null
            if (encoder.flush(out).isError) return null
            return buffer.copyOf(out.position())
        } finally {
            buffer.fill(0)
        }
    }
}
