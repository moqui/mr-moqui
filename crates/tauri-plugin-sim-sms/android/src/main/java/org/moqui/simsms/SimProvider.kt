// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.provider.Telephony
import android.telephony.PhoneNumberUtils
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * The store (plans/archive/Comms-Messaging2.md §2): Android's Telephony provider, which the app writes as the default SMS app
 * (a received SMS into the inbox, a sent one into the outbox and then sent or failed, an MMS with its `addr` and `part`
 * rows) and its pages read; the app keeps no copy. The rows go to Rust as JSON (the crate's `phone::Row`): `{kind, id,
 * date (ms), threadId, subId, outgoing, status, sender: {raw, e164}, text, parts: [{partId, contentType, name, size}],
 * read, recipients}`.
 */
object SimProvider {
    private const val TAG = SimSmsNative.TAG

    /** The MMS address types (`X-Mms-*` header codes) and boxes. */
    private const val ADDR_FROM = 137
    private const val ADDR_TO = 151
    private const val ADDR_CC = 130
    private const val M_NOTIFICATION_IND = 130
    private const val M_SEND_REQ = 128
    private const val M_RETRIEVE_CONF = 132

    private val THREADS: Uri = Uri.parse("content://mms-sms/conversations?simple=true")
    private val CANONICAL: Uri = Uri.parse("content://mms-sms/canonical-address")
    private val MMS: Uri = Uri.parse("content://mms")
    private val MMS_PART: Uri = Uri.parse("content://mms/part")

    private inline fun <T> Cursor?.each(work: (Cursor) -> T): List<T> {
        val out = mutableListOf<T>()
        this?.use { cursor -> while (cursor.moveToNext()) out.add(work(cursor)) }
        return out
    }

    private fun Cursor.text(column: String): String? {
        val at = getColumnIndex(column)
        return if (at < 0 || isNull(at)) null else getString(at)
    }

    private fun Cursor.long(column: String): Long? {
        val at = getColumnIndex(column)
        return if (at < 0 || isNull(at)) null else getLong(at)
    }

    /** An address as JSON: as the provider has it, and in E.164 with the SIM's country. */
    fun addr(context: Context, raw: String, subId: Int?): JSONObject {
        val e164 = try {
            PhoneNumberUtils.formatNumberToE164(raw, SimSms.countryOf(context, subId).uppercase())
        } catch (err: Exception) {
            null
        }
        return JSONObject().put("raw", raw).put("e164", e164 ?: JSONObject.NULL)
    }

    /** The addresses of a thread (its `recipient_ids`, each a canonical address). */
    fun recipients(context: Context, threadId: Long): List<String> {
        val ids = context.contentResolver.query(
            THREADS, arrayOf("recipient_ids"), "_id = ?", arrayOf(threadId.toString()), null,
        ).each { it.text("recipient_ids") ?: "" }.firstOrNull() ?: return emptyList()
        return ids.split(' ').filter { it.isNotBlank() }.mapNotNull { id ->
            context.contentResolver.query(
                Uri.withAppendedPath(CANONICAL, id.trim()), arrayOf("address"), null, null, null,
            ).each { it.text("address") }.firstOrNull()
        }
    }

    private fun recipientsJson(context: Context, threadId: Long, subId: Int?): JSONArray {
        val out = JSONArray()
        for (raw in recipients(context, threadId)) out.put(addr(context, raw, subId))
        return out
    }

    /** The threads by their last message, before `before` (ms), at most `limit`: `phone::ThreadInfo`. */
    fun threads(context: Context, before: Long?, limit: Int): JSONArray {
        val out = JSONArray()
        val selection = if (before != null) "date < ?" else null
        val args = if (before != null) arrayOf(before.toString()) else null
        val rows = context.contentResolver.query(
            THREADS, arrayOf("_id", "date", "snippet", "read"), selection, args, "date DESC",
        ).each { Triple(it.long("_id") ?: 0L, it.long("date") ?: 0L, Pair(it.text("snippet") ?: "", it.long("read") ?: 1L)) }
        for ((threadId, date, rest) in rows.take(limit.coerceIn(1, 500))) {
            val last = lastOf(context, threadId)
            val unread = if (rest.second == 0L) unreadOf(context, threadId) else 0
            out.put(
                JSONObject()
                    .put("threadId", threadId)
                    .put("recipients", recipientsJson(context, threadId, last?.second))
                    .put("snippet", rest.first)
                    .put("date", date)
                    .put("unreadCount", unread)
                    .put("subId", last?.second ?: JSONObject.NULL)
                    .put("outgoing", last?.first ?: false),
            )
        }
        return out
    }

    /** Whether a thread's last message is the user's, and its SIM. */
    private fun lastOf(context: Context, threadId: Long): Pair<Boolean, Int?>? {
        val sms = context.contentResolver.query(
            Telephony.Sms.CONTENT_URI, arrayOf("date", "type", "sub_id"), "thread_id = ?", arrayOf(threadId.toString()),
            "date DESC LIMIT 1",
        ).each { Triple(it.long("date") ?: 0L, (it.long("type") ?: 1L) != 1L, it.long("sub_id")?.toInt()) }.firstOrNull()
        val mms = context.contentResolver.query(
            Telephony.Mms.CONTENT_URI, arrayOf("date", "msg_box", "sub_id"), "thread_id = ?",
            arrayOf(threadId.toString()), "date DESC LIMIT 1",
        ).each { Triple((it.long("date") ?: 0L) * 1000, (it.long("msg_box") ?: 1L) != 1L, it.long("sub_id")?.toInt()) }
            .firstOrNull()
        val last = listOfNotNull(sms, mms).maxByOrNull { it.first } ?: return null
        return Pair(last.second, last.third)
    }

    private fun unreadOf(context: Context, threadId: Long): Int {
        val args = arrayOf(threadId.toString())
        val sms = context.contentResolver.query(
            Telephony.Sms.CONTENT_URI, arrayOf("_id"), "thread_id = ? AND read = 0", args, null,
        )?.use { it.count } ?: 0
        val mms = context.contentResolver.query(
            Telephony.Mms.CONTENT_URI, arrayOf("_id"), "thread_id = ? AND read = 0", args, null,
        )?.use { it.count } ?: 0
        return sms + mms
    }

    /** The SMS status of a row's `type` and `status`. */
    private fun smsStatus(type: Long, status: Long?): String = when (type) {
        1L -> "received"
        2L -> if (status == 0L) "delivered" else "sent"
        4L, 6L -> "sending"
        5L -> "failed"
        else -> "draft"
    }

    /** A notification row's `st`: held for the user's Download (on mobile data, by the setting), or being fetched. */
    private const val ST_HELD = 0x80L
    private const val ST_DOWNLOADING = 0x81L

    /** A fetch with no answer this long (seconds) is shown failed, with Retry (its process may have gone). */
    private const val DOWNLOAD_STALE_S = 600L

    private fun mmsStatus(box: Long, mType: Long): String = when {
        mType == M_NOTIFICATION_IND.toLong() -> "downloading"
        box == 1L -> "received"
        box == 2L -> "sent"
        box == 4L -> "sending"
        box == 5L -> "failed"
        else -> "draft"
    }

    private val SMS_COLUMNS = arrayOf("_id", "thread_id", "address", "body", "date", "type", "status", "read", "sub_id")
    private val MMS_COLUMNS = arrayOf("_id", "thread_id", "date", "msg_box", "m_type", "read", "sub_id", "retr_st", "sub", "st", "date_sent")

    /** An SMS row of the cursor as JSON. */
    private fun smsRow(context: Context, cursor: Cursor, recipients: JSONArray?): JSONObject {
        val type = cursor.long("type") ?: 1L
        val subId = cursor.long("sub_id")?.toInt()?.takeIf { it >= 0 }
        val threadId = cursor.long("thread_id") ?: 0L
        val address = cursor.text("address") ?: ""
        return JSONObject()
            .put("kind", "sms")
            .put("id", cursor.long("_id") ?: 0L)
            .put("date", cursor.long("date") ?: 0L)
            .put("threadId", threadId)
            .put("subId", subId ?: JSONObject.NULL)
            .put("outgoing", type != 1L)
            .put("status", smsStatus(type, cursor.long("status")))
            .put("sender", if (type == 1L) addr(context, address, subId) else JSONObject.NULL)
            .put("text", cursor.text("body") ?: "")
            .put("parts", JSONArray())
            .put("read", (cursor.long("read") ?: 0L) != 0L)
            .put("recipients", recipients ?: recipientsJson(context, threadId, subId))
    }

    /** An MMS row of the cursor as JSON: its text joined, its other parts listed, its sender. */
    private fun mmsRow(context: Context, cursor: Cursor, recipients: JSONArray?): JSONObject {
        val id = cursor.long("_id") ?: 0L
        val box = cursor.long("msg_box") ?: 1L
        val mType = cursor.long("m_type") ?: M_RETRIEVE_CONF.toLong()
        val subId = cursor.long("sub_id")?.toInt()?.takeIf { it >= 0 }
        val threadId = cursor.long("thread_id") ?: 0L
        val texts = mutableListOf<String>()
        val parts = JSONArray()
        context.contentResolver.query(
            MMS_PART, arrayOf("_id", "ct", "name", "cl", "text"), "mid = ?", arrayOf(id.toString()), "_id ASC",
        ).each { part ->
            val type = (part.text("ct") ?: "application/octet-stream").lowercase()
            if (type == "text/plain") part.text("text")?.let { if (it.isNotEmpty()) texts.add(it) }
            parts.put(
                JSONObject()
                    .put("partId", part.long("_id") ?: 0L)
                    .put("contentType", type)
                    .put("name", part.text("name") ?: part.text("cl") ?: "")
                    .put("size", -1),
            )
        }
        var text = texts.joinToString("\n")
        var status = mmsStatus(box, mType)
        if (mType == M_NOTIFICATION_IND.toLong()) {
            // not fetched yet: held for the user's Download, being fetched, or failed (or no answer for long) with Retry
            val held = cursor.long("st") == ST_HELD
            // the fetch's start: a notification's date_sent (a fetch by hand sets it), else its date
            val started = maxOf(cursor.long("date") ?: 0L, cursor.long("date_sent") ?: 0L)
            val stale = System.currentTimeMillis() / 1000 - started > DOWNLOAD_STALE_S
            val failed = (cursor.long("retr_st") ?: 0L) >= 192L || (!held && stale)
            status = if (failed) "downloadFailed" else if (held) "notDownloaded" else "downloading"
            text = context.getString(
                if (failed) R.string.sim_sms_mms_failed else if (held) R.string.sim_sms_mms_held else R.string.sim_sms_mms_waiting,
            )
        }
        val sender = if (box == 1L) {
            context.contentResolver.query(
                Uri.parse("content://mms/$id/addr"), arrayOf("address", "type"), "type = $ADDR_FROM", null, null,
            ).each { it.text("address") }.firstOrNull()?.let { addr(context, it, subId) }
        } else {
            null
        }
        return JSONObject()
            .put("kind", "mms")
            .put("id", id)
            .put("date", (cursor.long("date") ?: 0L) * 1000)
            .put("threadId", threadId)
            .put("subId", subId ?: JSONObject.NULL)
            .put("outgoing", box != 1L)
            .put("status", status)
            .put("sender", sender ?: JSONObject.NULL)
            .put("text", text)
            .put("parts", parts)
            .put("read", (cursor.long("read") ?: 0L) != 0L)
            .put("recipients", recipients ?: recipientsJson(context, threadId, subId))
    }

    /** One row as JSON (`kind` sms or mms), or null when it is gone. */
    fun rowJson(context: Context, kind: String, id: Long): JSONObject? {
        return if (kind == "mms") {
            context.contentResolver.query(
                Uri.withAppendedPath(MMS, id.toString()), MMS_COLUMNS, null, null, null,
            ).each { mmsRow(context, it, null) }.firstOrNull()
        } else {
            context.contentResolver.query(
                Uri.withAppendedPath(Telephony.Sms.CONTENT_URI, id.toString()), SMS_COLUMNS, null, null, null,
            ).each { smsRow(context, it, null) }.firstOrNull()
        }
    }

    /** A thread's messages before `before` (ms), the newest `limit`, oldest first (drafts left out). */
    fun messages(context: Context, threadId: Long, before: Long?, limit: Int): JSONArray {
        val count = limit.coerceIn(1, 200)
        val recipients = recipientsJson(context, threadId, null)
        val smsWhere = "thread_id = ? AND type != 3" + if (before != null) " AND date < ?" else ""
        val mmsWhere = "thread_id = ? AND msg_box != 3" + if (before != null) " AND date < ?" else ""
        val smsArgs = listOfNotNull(threadId.toString(), before?.toString()).toTypedArray()
        val mmsArgs = listOfNotNull(threadId.toString(), before?.let { ((it + 999) / 1000).toString() }).toTypedArray()
        val sms = context.contentResolver.query(
            Telephony.Sms.CONTENT_URI, SMS_COLUMNS, smsWhere, smsArgs, "date DESC LIMIT $count",
        ).each { smsRow(context, it, recipients) }
        val mms = context.contentResolver.query(
            Telephony.Mms.CONTENT_URI, MMS_COLUMNS, mmsWhere, mmsArgs, "date DESC LIMIT $count",
        ).each { mmsRow(context, it, recipients) }
        val newest = (sms + mms).sortedByDescending { it.getLong("date") }.take(count).reversed()
        return JSONArray().also { out -> newest.forEach { out.put(it) } }
    }

    /** Every thread's id, the newest first, for the import. */
    fun importThreads(context: Context): JSONArray {
        val out = JSONArray()
        context.contentResolver.query(THREADS, arrayOf("_id"), null, null, "date DESC")
            .each { it.long("_id") ?: 0L }
            .filter { it > 0 }
            .forEach { out.put(it) }
        return out
    }

    /**
     * The next rows of a thread for the import after `after` (`{date, kind, id}`, by date, then kind, `mms` before `sms`,
     * then id), oldest first, received and sent only (no draft, no MMS not fetched): `phone::ImportPage`.
     */
    fun importRows(context: Context, threadId: Long, after: JSONObject?, limit: Int): JSONObject {
        val count = limit.coerceIn(1, 500)
        val date = after?.optLong("date", 0L) ?: 0L
        val kind = after?.optString("kind", "") ?: ""
        val id = after?.optLong("id", 0L) ?: 0L
        val thread = threadId.toString()
        val (smsWhere, smsArgs) = when {
            after == null -> Pair("thread_id = ? AND type IN (1, 2)", arrayOf(thread))
            kind == "sms" -> Pair(
                "thread_id = ? AND type IN (1, 2) AND (date > ? OR (date = ? AND _id > ?))",
                arrayOf(thread, date.toString(), date.toString(), id.toString()),
            )
            else -> Pair("thread_id = ? AND type IN (1, 2) AND date >= ?", arrayOf(thread, date.toString()))
        }
        val (mmsWhere, mmsArgs) = when {
            after == null -> Pair("thread_id = ? AND msg_box IN (1, 2) AND m_type != $M_NOTIFICATION_IND", arrayOf(thread))
            kind == "mms" -> Pair(
                "thread_id = ? AND msg_box IN (1, 2) AND m_type != $M_NOTIFICATION_IND AND " +
                    "(date * 1000 > ? OR (date * 1000 = ? AND _id > ?))",
                arrayOf(thread, date.toString(), date.toString(), id.toString()),
            )
            else -> Pair(
                "thread_id = ? AND msg_box IN (1, 2) AND m_type != $M_NOTIFICATION_IND AND date * 1000 > ?",
                arrayOf(thread, date.toString()),
            )
        }
        val recipients = recipientsJson(context, threadId, null)
        val sms = context.contentResolver.query(
            Telephony.Sms.CONTENT_URI, SMS_COLUMNS, smsWhere, smsArgs, "date ASC, _id ASC LIMIT ${count + 1}",
        ).each { smsRow(context, it, recipients) }
        val mms = context.contentResolver.query(
            Telephony.Mms.CONTENT_URI, MMS_COLUMNS, mmsWhere, mmsArgs, "date ASC, _id ASC LIMIT ${count + 1}",
        ).each { mmsRow(context, it, recipients) }
        val merged = (sms + mms).sortedWith(
            compareBy<JSONObject>({ it.getLong("date") }, { it.getString("kind") }, { it.getLong("id") }),
        )
        val rows = JSONArray()
        merged.take(count).forEach { rows.put(it) }
        return JSONObject().put("recipients", recipients).put("rows", rows).put("done", merged.size <= count)
    }

    /** The bytes of an MMS part, at most `max` (the server's `chat@attachment-max-bytes` default); null when it is gone
     *  or larger. */
    fun partBytes(context: Context, partId: Long, max: Int = 25 * 1024 * 1024): ByteArray? {
        return try {
            context.contentResolver.openInputStream(Uri.withAppendedPath(MMS_PART, partId.toString()))?.use { input ->
                // read at most one byte past the cap, so a larger part is never held whole
                val out = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(64 * 1024)
                while (out.size() <= max) {
                    val read = input.read(buffer, 0, minOf(buffer.size, max + 1 - out.size()))
                    if (read < 0) break
                    out.write(buffer, 0, read)
                }
                if (out.size() > max) null else out.toByteArray()
            }
        } catch (err: Exception) {
            Log.w(TAG, "An MMS part was not read: ${err.message}")
            null
        }
    }

    /** A received SMS written to the inbox (its parts joined): its row id. */
    fun writeReceivedSms(context: Context, from: String, body: String, sentAt: Long, subId: Int?): Long? {
        val values = ContentValues().apply {
            put("address", from)
            put("body", body)
            put("date", System.currentTimeMillis())
            put("date_sent", sentAt)
            put("read", 0)
            put("seen", 0)
            put("type", 1)
            put("thread_id", Telephony.Threads.getOrCreateThreadId(context, from))
            if (subId != null) put("sub_id", subId)
        }
        return context.contentResolver.insert(Telephony.Sms.Inbox.CONTENT_URI, values)?.lastPathSegment?.toLongOrNull()
    }

    /** A text being sent written to the outbox: its row id, date and thread. */
    fun writeOutgoingSms(context: Context, to: String, body: String, subId: Int?): Triple<Long, Long, Long>? {
        val date = System.currentTimeMillis()
        val threadId = Telephony.Threads.getOrCreateThreadId(context, to)
        val values = ContentValues().apply {
            put("address", to)
            put("body", body)
            put("date", date)
            put("read", 1)
            put("seen", 1)
            put("type", 4)
            put("thread_id", threadId)
            if (subId != null) put("sub_id", subId)
        }
        val id = context.contentResolver.insert(Telephony.Sms.Outbox.CONTENT_URI, values)?.lastPathSegment?.toLongOrNull()
            ?: return null
        return Triple(id, date, threadId)
    }

    /** An SMS set sent (2) or failed (5, with Android's code). */
    fun setSmsSent(context: Context, id: Long, ok: Boolean, code: Int) {
        val values = ContentValues().apply {
            put("type", if (ok) 2 else 5)
            if (!ok) put("error_code", code)
        }
        context.contentResolver.update(Uri.withAppendedPath(Telephony.Sms.CONTENT_URI, id.toString()), values, null, null)
    }

    /** An SMS's delivery report: complete (0) or failed (64). */
    fun setSmsDelivered(context: Context, id: Long, ok: Boolean) {
        val values = ContentValues().apply { put("status", if (ok) 0 else 64) }
        context.contentResolver.update(Uri.withAppendedPath(Telephony.Sms.CONTENT_URI, id.toString()), values, null, null)
    }

    /** The thread of a set of numbers, the SIMs' own left out. */
    fun threadOf(context: Context, numbers: Collection<String>): Long {
        val own = SimSms.ownNumbers(context)
        val others = numbers.filter { number -> own.none { PhoneNumberUtils.compare(it, number) } }.toSet()
        return Telephony.Threads.getOrCreateThreadId(context, others.ifEmpty { numbers.toSet() })
    }

    /** An MMS's addresses written. */
    private fun writeAddrs(context: Context, mmsId: Long, from: String?, to: List<String>, cc: List<String>) {
        val uri = Uri.parse("content://mms/$mmsId/addr")
        val rows = mutableListOf<Pair<String, Int>>()
        rows.add(Pair(from ?: "insert-address-token", ADDR_FROM))
        to.forEach { rows.add(Pair(it, ADDR_TO)) }
        cc.forEach { rows.add(Pair(it, ADDR_CC)) }
        for ((address, type) in rows) {
            context.contentResolver.insert(
                uri,
                ContentValues().apply {
                    put("address", address)
                    put("type", type)
                    put("charset", 106)
                },
            )
        }
    }

    /** A part of an MMS written: a text, or a file's bytes (the file then deleted). */
    private fun writePart(context: Context, mmsId: Long, part: JSONObject) {
        val values = ContentValues().apply {
            put("mid", mmsId)
            put("ct", part.optString("contentType", "application/octet-stream"))
            part.optString("name", "").takeIf { it.isNotEmpty() }?.let { put("name", it) }
            part.optString("location", "").takeIf { it.isNotEmpty() }?.let { put("cl", it) }
            part.optString("cid", "").takeIf { it.isNotEmpty() }?.let { put("cid", "<$it>") }
            if (part.has("text")) {
                put("text", part.optString("text"))
                put("chset", 106)
            }
        }
        val uri = context.contentResolver.insert(Uri.parse("content://mms/$mmsId/part"), values) ?: return
        val path = part.optString("file", "")
        if (path.isEmpty()) return
        val file = File(path)
        try {
            context.contentResolver.openOutputStream(uri)?.use { out -> file.inputStream().use { it.copyTo(out) } }
        } catch (err: Exception) {
            Log.w(TAG, "An MMS part was not written: ${err.message}")
        } finally {
            file.delete()
        }
    }

    /** An MMS's notification written as a message not yet fetched: its row id, or null for one already there. */
    fun writeNotification(context: Context, notified: JSONObject, subId: Int?): Long? {
        val location = notified.optString("contentLocation")
        val there = context.contentResolver.query(
            Telephony.Mms.CONTENT_URI, arrayOf("_id"), "ct_l = ?", arrayOf(location), null,
        )?.use { it.count > 0 } ?: false
        if (there) return null
        val from = notified.optString("from", "")
        val values = ContentValues().apply {
            put("m_type", M_NOTIFICATION_IND)
            put("msg_box", 1)
            put("ct_l", location)
            put("tr_id", notified.optString("transactionId"))
            put("date", System.currentTimeMillis() / 1000)
            put("read", 0)
            put("seen", 0)
            put("v", 0x12)
            put("thread_id", threadOf(context, listOf(from).filter { it.isNotEmpty() }.ifEmpty { listOf("unknown") }))
            if (notified.has("size") && !notified.isNull("size")) put("m_size", notified.optLong("size"))
            if (notified.has("expiry") && !notified.isNull("expiry")) put("exp", notified.optLong("expiry"))
            notified.optString("subject", "").takeIf { it.isNotEmpty() && it != "null" }?.let {
                put("sub", it)
                put("sub_cs", 106)
            }
            if (subId != null) put("sub_id", subId)
        }
        val id = context.contentResolver.insert(Telephony.Mms.Inbox.CONTENT_URI, values)?.lastPathSegment?.toLongOrNull()
            ?: return null
        writeAddrs(context, id, from.ifEmpty { null }, emptyList(), emptyList())
        return id
    }

    /** A notification's fetch failed (`X-Mms-Retrieve-Status`, or a transient failure): kept, shown not fetched, Retry. */
    fun setNotificationFailed(context: Context, id: Long, status: Int) {
        context.contentResolver.update(
            Uri.withAppendedPath(MMS, id.toString()),
            ContentValues().apply {
                put("retr_st", status)
                putNull("st")
            },
            null, null,
        )
    }

    /** A notification held on mobile data for the user's Download (the setting off). */
    fun setHeld(context: Context, id: Long) {
        context.contentResolver.update(
            Uri.withAppendedPath(MMS, id.toString()), ContentValues().apply { put("st", ST_HELD) }, null, null,
        )
    }

    /**
     * A notification being fetched (again): its failure and hold cleared, the fetch's start in its `date_sent` (seconds;
     * a notification has none of its own) for the stale check, so its `date`, and its place in the thread, stay.
     */
    fun setDownloading(context: Context, id: Long) {
        context.contentResolver.update(
            Uri.withAppendedPath(MMS, id.toString()),
            ContentValues().apply {
                put("st", ST_DOWNLOADING)
                putNull("retr_st")
                put("date_sent", System.currentTimeMillis() / 1000)
            },
            null, null,
        )
    }

    /**
     * A notification of thread `threadId` not fetched (row `id`), for a fetch by hand: `{contentLocation,
     * transactionId}` and its SIM, or null for a row that is not one.
     */
    fun notificationOf(context: Context, id: Long, threadId: Long): Pair<JSONObject, Int?>? {
        return context.contentResolver.query(
            Uri.withAppendedPath(MMS, id.toString()), arrayOf("thread_id", "m_type", "ct_l", "tr_id", "sub_id"), null, null, null,
        ).each { cursor ->
            if (cursor.long("thread_id") != threadId || cursor.long("m_type") != M_NOTIFICATION_IND.toLong()) return@each null
            Pair(
                JSONObject().put("contentLocation", cursor.text("ct_l") ?: "").put("transactionId", cursor.text("tr_id") ?: ""),
                cursor.long("sub_id")?.toInt()?.takeIf { it >= 0 },
            )
        }.filterNotNull().firstOrNull()
    }

    /**
     * A fetched MMS (`SimSmsNative.mmsDownloaded`'s answer) written to the inbox with its addresses and parts, in
     * place of its notification: its row id. As AOSP does, its `date` is when it came here (written once, so its event
     * id `m:<_id>:<date>` and an import of it again stay the same) and the PDU's Date its `date_sent`: a message sent
     * before a read elsewhere but fetched after it stays unread by that read's cutoff.
     */
    fun writeRetrieved(context: Context, fetched: JSONObject, notificationId: Long, subId: Int?): Long? {
        val from = fetched.optString("from", "").takeIf { it.isNotEmpty() && it != "null" }
        val to = jsonStrings(fetched.optJSONArray("to"))
        val cc = jsonStrings(fetched.optJSONArray("cc"))
        val people = listOfNotNull(from) + to + cc
        val arrived = System.currentTimeMillis()
        val sent = if (fetched.isNull("date")) arrived else fetched.optLong("date")
        val values = ContentValues().apply {
            put("m_type", M_RETRIEVE_CONF)
            put("msg_box", 1)
            put("date", arrived / 1000)
            put("date_sent", sent / 1000)
            put("read", 0)
            put("seen", 0)
            put("v", 0x12)
            put("ct_t", "application/vnd.wap.multipart.related")
            put("thread_id", threadOf(context, people.ifEmpty { listOf("unknown") }))
            fetched.optString("messageId", "").takeIf { it.isNotEmpty() && it != "null" }?.let { put("m_id", it) }
            fetched.optString("transactionId", "").takeIf { it.isNotEmpty() && it != "null" }?.let { put("tr_id", it) }
            fetched.optString("subject", "").takeIf { it.isNotEmpty() && it != "null" }?.let {
                put("sub", it)
                put("sub_cs", 106)
            }
            if (subId != null) put("sub_id", subId)
        }
        val id = context.contentResolver.insert(Telephony.Mms.Inbox.CONTENT_URI, values)?.lastPathSegment?.toLongOrNull()
            ?: return null
        writeAddrs(context, id, from, to, cc)
        val parts = fetched.optJSONArray("parts") ?: JSONArray()
        for (at in 0 until parts.length()) writePart(context, id, parts.getJSONObject(at))
        context.contentResolver.delete(Uri.withAppendedPath(MMS, notificationId.toString()), null, null)
        return id
    }

    /** An MMS being sent written to the outbox with its addresses and parts: its row id, date (ms) and thread. */
    fun writeOutgoingMms(context: Context, send: JSONObject, subId: Int?): Triple<Long, Long, Long>? {
        val numbers = jsonStrings(send.optJSONArray("numbers"))
        val date = System.currentTimeMillis() / 1000
        val threadId = threadOf(context, numbers)
        val values = ContentValues().apply {
            put("m_type", M_SEND_REQ)
            put("msg_box", 4)
            put("date", date)
            put("read", 1)
            put("seen", 1)
            put("v", 0x12)
            put("m_cls", "personal")
            put("d_rpt", 128)
            put("ct_t", "application/vnd.wap.multipart.related")
            put("tr_id", send.optString("transactionId"))
            put("thread_id", threadId)
            if (subId != null) put("sub_id", subId)
        }
        val id = context.contentResolver.insert(Telephony.Mms.Outbox.CONTENT_URI, values)?.lastPathSegment?.toLongOrNull()
            ?: return null
        writeAddrs(context, id, null, numbers, emptyList())
        val text = send.optString("text", "")
        if (text.isNotEmpty()) {
            writePart(
                context, id,
                JSONObject().put("contentType", "text/plain").put("text", text).put("cid", "text_0").put("location", "text_0.txt"),
            )
        }
        val parts = send.optJSONArray("parts") ?: JSONArray()
        for (at in 0 until parts.length()) {
            val part = parts.getJSONObject(at)
            writePart(context, id, JSONObject(part.toString()).put("location", part.optString("name")).put("cid", part.optString("name")))
        }
        return Triple(id, date * 1000, threadId)
    }

    /** An MMS set sent (with its Message-ID) or failed. */
    fun setMmsSent(context: Context, id: Long, ok: Boolean, messageId: String?) {
        val values = ContentValues().apply {
            put("msg_box", if (ok) 2 else 5)
            if (!messageId.isNullOrEmpty()) put("m_id", messageId)
        }
        context.contentResolver.update(Uri.withAppendedPath(MMS, id.toString()), values, null, null)
    }

    /** A thread read and seen. */
    fun markRead(context: Context, threadId: Long) {
        val values = ContentValues().apply {
            put("read", 1)
            put("seen", 1)
        }
        val args = arrayOf(threadId.toString())
        context.contentResolver.update(Telephony.Sms.CONTENT_URI, values, "thread_id = ? AND (read = 0 OR seen = 0)", args)
        context.contentResolver.update(Telephony.Mms.CONTENT_URI, values, "thread_id = ? AND (read = 0 OR seen = 0)", args)
    }

    /**
     * A thread's rows dated up to `until` (epoch ms; an MMS's date is in seconds) read and seen: the server's clear of a
     * read elsewhere, which a newer text must outlast. How many of its rows are unread still.
     */
    fun markReadUntil(context: Context, threadId: Long, until: Long): Int {
        val values = ContentValues().apply {
            put("read", 1)
            put("seen", 1)
        }
        context.contentResolver.update(
            Telephony.Sms.CONTENT_URI, values, "thread_id = ? AND date <= ? AND (read = 0 OR seen = 0)",
            arrayOf(threadId.toString(), until.toString()),
        )
        // an MMS's date is whole seconds: one of the cutoff's second came after it, unless the cutoff is a whole second
        val mmsDate = if (until % 1000 == 0L) "date <= ?" else "date < ?"
        context.contentResolver.update(
            Telephony.Mms.CONTENT_URI, values, "thread_id = ? AND $mmsDate AND (read = 0 OR seen = 0)",
            arrayOf(threadId.toString(), (until / 1000).toString()),
        )
        return unreadOf(context, threadId)
    }

    /** A thread deleted (its texts and pictures). */
    fun deleteThread(context: Context, threadId: Long) {
        context.contentResolver.delete(
            Uri.withAppendedPath(Telephony.Threads.CONTENT_URI, threadId.toString()), null, null,
        )
    }

    /** A thread's last SIM, else null. */
    fun threadSub(context: Context, threadId: Long): Int? = lastOf(context, threadId)?.second

    private fun jsonStrings(array: JSONArray?): List<String> {
        if (array == null) return emptyList()
        return (0 until array.length()).mapNotNull { array.optString(it).takeIf { s -> s.isNotEmpty() && s != "null" } }
    }
}
