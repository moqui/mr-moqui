// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

/**
 * The rules of a SIM thread's notification after its Reply ([SimNotifications.replied]), apart from Android so the JVM
 * tests check them.
 */
object SimNotifyRules {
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
