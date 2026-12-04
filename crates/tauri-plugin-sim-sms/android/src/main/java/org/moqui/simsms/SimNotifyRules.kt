// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

/**
 * The rules of a SIM thread's notification: after its Reply ([SimNotifications.replied]), and a one-time code's Copy
 * code ([codeOf]), apart from Android so the JVM tests check them.
 */
object SimNotifyRules {
    private val CODE_WORDS = Regex("code|otp|verif|passcode|password|pin|login|sign.?in", RegexOption.IGNORE_CASE)
    private val DIGITS = Regex("(?<![0-9])[0-9]{4,8}(?![0-9])")
    private val LETTERS_AND_DIGITS = Regex("(?<![A-Za-z0-9])[A-Z0-9]{6,8}(?![A-Za-z0-9])")

    /** Whether a text carries a one-time code (a word of one and a code's digits or capitals): secret on a lock screen. */
    fun oneTimeCode(text: String): Boolean =
        CODE_WORDS.containsMatchIn(text) && (DIGITS.containsMatchIn(text) || LETTERS_AND_DIGITS.containsMatchIn(text))

    /**
     * The code a text's Copy code copies: its first run of 4 to 8 digits, in a text with a word of a code (as the server's
     * chat pushes carry one, `ChatActionReceiver.isCode`); null for none. A code of letters is not copied.
     */
    fun codeOf(text: String): String? =
        if (CODE_WORDS.containsMatchIn(text)) DIGITS.find(text)?.value else null

    /** Android 15 (API 35): a cancel while a direct reply is under way is dropped until the app posts the notification. */
    const val LIFETIME_EXTENSION_SDK = 35

    /** The notification is posted again before its cancel only where Android keeps it through a direct reply. */
    fun repostFirst(sdk: Int): Boolean = sdk >= LIFETIME_EXTENSION_SDK

    /** The stamp a thread's notification carries in its extras: the message it shows (its row's id, date and text). */
    fun stamp(id: Long, date: Long, text: String): String = "$id:$date:${text.hashCode()}"

    /**
     * Whether the thread's notification is cancelled after the reply: only while it still shows the message replied to
     * ([replied], read before the reply's post again); a newer text posted meanwhile under the same tag and id stays.
     */
    fun cancelAfterReply(replied: String?, showing: String?): Boolean = showing == null || showing == replied
}
