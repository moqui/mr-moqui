// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import java.io.InputStream
import java.security.MessageDigest

/**
 * The contacts sync's rules ([ContactsSync], plans/archive/Comms-Messaging2.md §4), apart from Android so the JVM tests check
 * them: which data rows go to Rust and which columns come back, the batches of the plan's writes, the photo's hash (the
 * one Rust compares, `moqui_client::carddav::plan::photo_hash`) and when the app's coming to the front syncs.
 */
object ContactsRules {
    /** The most operations of one `applyBatch`. */
    const val BATCH_MAX = 100

    /** Android's least periodic sync, in seconds. */
    const val PERIOD_MIN_S = 900L

    /** The app's coming to the front syncs an account whose last try is older than this. */
    const val FRONT_STALE_MS = 15 * 60_000L

    /** The largest display photo read for an upload; a larger one goes as its thumbnail (Rust's `MAX_PHOTO_BYTES`). */
    const val DISPLAY_PHOTO_MAX = 512 * 1024

    /** The app's own row of a raw contact: the card's UID in `data1` (`moqui_client::carddav::rows::CARD_MIMETYPE`). */
    const val CARD_MIMETYPE = "vnd.android.cursor.item/vnd.org.moqui.card"

    /** A group membership's row: its group by the group's source id (the book's href) in [GROUP_SOURCE_ID]. */
    const val GROUP_MEMBERSHIP = "vnd.android.cursor.item/group_membership"
    const val GROUP_SOURCE_ID = "group_sourceid"

    /** The data rows Rust maps to a card (`rows.rs`); the others (another app's, the photo) stay on the phone. */
    val SENT_MIMETYPES = setOf(
        "vnd.android.cursor.item/name",
        "vnd.android.cursor.item/nickname",
        "vnd.android.cursor.item/phone_v2",
        "vnd.android.cursor.item/email_v2",
        "vnd.android.cursor.item/postal-address_v2",
        "vnd.android.cursor.item/website",
        "vnd.android.cursor.item/organization",
        "vnd.android.cursor.item/note",
        "vnd.android.cursor.item/contact_event",
        GROUP_MEMBERSHIP,
        CARD_MIMETYPE,
    )

    /** The data columns read and written as text: `data1` to `data10` (`data15` is the photo's blob, never one of these). */
    val DATA_COLUMNS = (1..10).map { "data$it" }

    /** The columns of a row of the plan a data row is written with; any other key is left out. */
    val ROW_COLUMNS = setOf("mimetype", "is_primary", GROUP_SOURCE_ID) + DATA_COLUMNS

    /**
     * Whether a unit of [size] operations goes in a new batch after [count] already in the current one: a unit is never
     * split (a new raw contact's rows refer back to its insert), and one larger than [max] goes alone.
     */
    fun startsNewBatch(count: Int, size: Int, max: Int = BATCH_MAX): Boolean = count > 0 && count + size > max

    /** The SHA-256 of a photo's bytes in lower-case hex, as Rust's `plan::photo_hash` (`RawContacts.SYNC4`). */
    fun photoHash(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    /** The periodic sync's interval, in seconds: Rust's (`period` of a sync's answer), at least Android's least. */
    fun period(seconds: Long): Long = maxOf(PERIOD_MIN_S, seconds)

    /** Whether the app's coming to the front syncs: never tried, or last tried over [FRONT_STALE_MS] ago. */
    fun syncOnFront(lastTry: Long, now: Long): Boolean = lastTry <= 0L || now - lastTry > FRONT_STALE_MS || now < lastTry

    /** The image type of a thumbnail's bytes for a data URL: PNG by its signature, else JPEG (Android stores JPEG). */
    fun imageType(bytes: ByteArray): String {
        val png = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47)
        return if (bytes.size >= 4 && bytes.copyOfRange(0, 4).contentEquals(png)) "image/png" else "image/jpeg"
    }

    /** At most [max] bytes of [input]; null when it has more (a photo too large to send as it is). */
    fun readAtMost(input: InputStream, max: Int): ByteArray? {
        val out = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        while (true) {
            val read = input.read(buffer)
            if (read < 0) break
            out.write(buffer, 0, read)
            if (out.size() > max) return null
        }
        return out.toByteArray()
    }

    /**
     * Whether `DIRTY` is cleared after a photo was written as the server's (ContactsSync's writePhoto): the provider's
     * write may mark the raw contact dirty, so it is cleared when the raw contact was clean before and the photo landed;
     * one dirty before (an edit to send) stays dirty, and one whose photo did not land in time is left as it is.
     */
    fun clearDirtyAfterPhoto(wasDirty: Boolean, landed: Boolean, dirtyNow: Boolean): Boolean = !wasDirty && landed && dirtyNow

    /** Row ids as the sync's record keeps them (`1,2,3`), and back; anything that is not an id is left out. */
    fun idsText(ids: Collection<Long>): String = ids.joinToString(",")
    fun idsOf(text: String?): List<Long> = text.orEmpty().split(',').mapNotNull { it.trim().toLongOrNull() }

    /** Deletions sent to the server with no question: when, how many, and of which book (its href). */
    data class Deleted(val at: Long, val count: Int, val book: String)

    private const val DAY_MS = 24 * 3_600_000L

    /** The record of them, a line each (`at count book`), those of the last day alone. */
    fun deletedOf(text: String?, now: Long): List<Deleted> = text.orEmpty().lines().mapNotNull { line ->
        val parts = line.split(' ', limit = 3)
        val at = parts[0].toLongOrNull() ?: return@mapNotNull null
        val count = parts.getOrNull(1)?.toIntOrNull() ?: return@mapNotNull null
        val book = parts.getOrNull(2) ?: return@mapNotNull null
        Deleted(at, count, book).takeIf { at in (now - DAY_MS)..(now + DAY_MS) }
    }

    fun deletedText(list: List<Deleted>): String = list.joinToString("\n") { "${it.at} ${it.count} ${it.book}" }

    /** What the phone check says of a sync that failed, by the error of Rust's answer (`unauthorized`, `off`, other). */
    fun errorOf(error: String): String = when (error) {
        "unauthorized" -> "unauthorized"
        "off" -> "off"
        else -> "failed"
    }
}
