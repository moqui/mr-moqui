// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import org.json.JSONObject

/**
 * The chat notifications, shown by the native code with no WebView (plans/archive/Comms-Messaging.md §7.4): the server pushes
 * each message encrypted to the account's own push keys ([Push.onMessage]: `{kind: chat | clear | test | notification,
 * pushId, enc}` by FCM, or the whole payload by UnifiedPush, [UnifiedPushService]); Rust opens it, and only the account
 * whose keys open it is its (`Native.openPush`, src/push.rs); this shows it: one notification per room of an account
 * ([ChatRules.tag]), in the channel of its kind ([ChatRules.channel]), a `MessagingStyle` with the sender, grouped under a
 * summary per account, with a conversation shortcut, the sender's face on both ([Avatars]: initials, or an outside
 * sender's avatar; an outside number's name and photo from the phone's contacts first, [PhoneBook.lookup]); Reply (inline), Mark read and Mute 1 hour ([ChatActionReceiver]); a tap opens the room at the message
 * (a room link this app signed, `Native.roomLink`, src/lib.rs), as a reminder's does ([showNotification]). An encrypted room's
 * push has the room and the sender only, and its Reply opens the app (the page encrypts). A `clear` (the room read on
 * another device) or a read in the app ([clearRoom]) removes the room's notification, and a room the app shows in front
 * ([roomShown]) shows none. Each push shown is acknowledged (`Native.ackPush`, System, Push Health) and noted for the
 * notification check ([PushCheck]).
 */
object ChatNotifications {
    const val TAG = "moqui-push"
    /** The notification id of every room notification: the tag tells them apart. */
    private const val ROOM_ID = 1
    private const val SUMMARY_ID = 2
    /** A room notification's extra: the event seq of the message it shows. */
    private const val EXTRA_SEQ = "org.moqui.mobile.eventSeq"
    private val main = Handler(Looper.getMainLooper())

    /** Whether the app's activity is in front (MainActivity's onResume and onPause). */
    @Volatile var foreground = false

    /** The room the shell shows now, `<account>/<room>` (the page tells: `chat_room_shown`), or null. */
    @Volatile private var shownRoom: String? = null

    /** The message each room notification shows (its tag's), so a face that came later redraws only the newest. */
    private val shownSeq = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** The push each room notification shows (its tag's), to post it again quietly ([repost]). */
    private val shownPayload = java.util.concurrent.ConcurrentHashMap<String, Pair<String, JSONObject>>()

    /**
     * Each room's newest message and how far it was read, the accounts' sign-outs, the posts' pace and the summaries'
     * counts ([ChatRules.RoomOrder]).
     */
    private val order = ChatRules.RoomOrder({ System.currentTimeMillis() })

    /** A push's extra: [ChatRules.RoomOrder.now] when it was received ([stamp]). */
    private const val STAMP = "org.moqui.mobile.received"

    /**
     * A room notification waiting to be posted, the newest of its room, with [ChatRules.RoomOrder.now] when its push was
     * received (`stamp`): a sign-out since posts nothing, and nor does a read up to its message.
     */
    private class Pending(val context: Context, val account: String, val payload: JSONObject, val quiet: Boolean, val stamp: Long)
    /**
     * The room notifications waiting for the next post, by tag, and whether a post is queued. Guarded by `pending`, which
     * a room's post, a summary's post, a clear and a sign-out each hold while they notify or cancel, so a clear waits for
     * a post under way and then cancels it, or comes first and the post makes nothing (the lock order is always
     * `pending`, then `order`).
     */
    private val pending = LinkedHashMap<String, Pending>()
    private var postQueued = false

    /**
     * When each room's notification was last posted here: Android's list lags a post, so a room posted in the last
     * [LIST_LAG_MS] counts as shown though the list does not have it yet (and one swiped away long ago does not).
     */
    private val postedAt = java.util.concurrent.ConcurrentHashMap<String, Long>()
    private const val LIST_LAG_MS = 2_000L

    /** The rooms of `account` shown: Android's list, and the ones posted here in the last [LIST_LAG_MS], but for `except`. */
    private fun shownRooms(context: Context, account: String, except: String? = null): Set<String> {
        val prefix = ChatRules.tag(account, "")
        val since = System.currentTimeMillis() - LIST_LAG_MS
        return roomTags(context, account, except).toSet() + postedAt.filter { it.key.startsWith(prefix) && it.value >= since && it.key != except }.keys
    }

    /** Whether the room's notification was posted here and not cleared since (for the tests: Android's list lags it). */
    internal fun posted(tag: String): Boolean = shownSeq.containsKey(tag)

    /** The other notifications of each account posted here (a test, a reminder: [ChatRules.otherTag]), for its sign-out. */
    private val otherTags = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

    /** [ChatRules.RoomOrder.now], read as a push is received, before it is opened: [stamp] it with this. */
    fun receivedAt(): Long = order.now()

    /**
     * An opened push stamped with `at` ([receivedAt], read before it was opened), before it goes to the main thread: a
     * sign-out that comes before it is shown leaves it unshown.
     */
    fun stamp(payload: JSONObject, at: Long): JSONObject =
        if (payload.optString("kind", "") in setOf("message", "notification", "test")) payload.put(STAMP, at) else payload

    /** When a push was received ([stamp]), else now. */
    private fun stampOf(payload: JSONObject): Long = if (payload.has(STAMP)) payload.optLong(STAMP, 0L) else order.now()

    /** Whether `account` signed out since `stamp`: what was taken before it posts nothing. */
    fun signedOutSince(account: String, stamp: Long): Boolean = order.signedOutSince(account, stamp)

    /** The app's channels, made once (idempotent): Messages, Mentions, Texts, Missed calls, Other. */
    fun ensureChannels(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val made = listOf(
            Triple(ChatRules.MESSAGES, R.string.channel_messages, R.string.channel_messages_about) to NotificationManager.IMPORTANCE_DEFAULT,
            Triple(ChatRules.MENTIONS, R.string.channel_mentions, R.string.channel_mentions_about) to NotificationManager.IMPORTANCE_HIGH,
            Triple(ChatRules.TEXTS, R.string.channel_texts, R.string.channel_texts_about) to NotificationManager.IMPORTANCE_HIGH,
            Triple(ChatRules.MISSED, R.string.channel_missed, R.string.channel_missed_about) to NotificationManager.IMPORTANCE_DEFAULT,
            Triple(ChatRules.OTHER, R.string.channel_other, R.string.channel_other_about) to NotificationManager.IMPORTANCE_LOW,
        )
        for ((names, importance) in made) {
            if (manager.getNotificationChannel(names.first) != null) continue
            manager.createNotificationChannel(
                NotificationChannel(names.first, context.getString(names.second), importance).apply {
                    description = context.getString(names.third)
                }
            )
        }
    }

    /**
     * An FCM push that is not a call's: opened by Rust on the opener's thread, then shown. One with no `enc` (a device
     * registered before it had keys) says only that something came; one whose `enc` does not open with any account's
     * keys here is dropped (logged): it is no account's here, or not this app's.
     */
    fun onPush(context: Context, data: Map<String, String>) {
        val app = context.applicationContext
        val kind = data["kind"] ?: ""
        PushCheck.arrived(app, kind)
        val enc = data["enc"]
        if (enc == null) {
            if (kind == "chat") main.post { showBare(app) }
            else Log.i(TAG, "A push of kind $kind with nothing sealed is not shown")
            return
        }
        val received = receivedAt()
        Native.open {
            if (!Native.ensure(app)) {
                Log.w(TAG, "The app's library is not ready: a push is not shown")
                return@open
            }
            val opened = Native.openPush(Native.dataDir(app), data["pushId"] ?: "", kind, enc)
            val payload = try {
                opened?.let { JSONObject(it) }
            } catch (err: Exception) {
                null
            }
            if (payload == null) {
                Log.w(TAG, "A push of kind $kind that does not open is dropped")
                return@open
            }
            stamp(payload, received)
            main.post { show(app, payload) }
        }
    }

    /** Show an opened push (its JSON, with the `account` whose keys opened it), on the main thread. */
    fun show(context: Context, payload: JSONObject) {
        ensureChannels(context)
        val account = ChatRules.accountId(payload.optString("account", "")) ?: run {
            Log.w(TAG, "A push of no account is not shown")
            return
        }
        val kind = payload.optString("kind", "")
        when (kind) {
            // read up to its seq on another device (lastReadEventSeq), or with none up to what shows
            "clear" -> clear(context, account, payload.optString("chatRoomId", ""),
                payload.optLong("lastReadEventSeq", 0L).takeIf { it > 0 })
            "test" -> showOther(context, account, payload, context.getString(R.string.push_test_title),
                context.getString(R.string.push_test_body), ChatRules.channel(kind, false, null, false))
            "notification" -> showNotification(context, account, payload)
            "message" -> showRoom(context, account, payload)
            else -> Log.i(TAG, "A push of kind $kind is not shown")
        }
        if (kind != "clear") {
            val ackId = payload.optString("ackId", "")
            PushCheck.received(context, kind, ackId)
            if (ackId.isNotEmpty()) {
                val app = context.applicationContext
                Native.work { Native.ackPush(Native.dataDir(app), account, ackId) }
            }
        }
    }

    /**
     * A ring whose sealed call does not open: a missed-call notification that says a call came, rather than nothing
     * (the call itself is not shown, as its caller and id could not be read).
     */
    fun ringNotOpened(context: Context) {
        ensureChannels(context)
        if (!allowed(context)) return
        val builder = NotificationCompat.Builder(context, ChatRules.MISSED)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.chat_missed_call))
            .setContentText(context.getString(R.string.ring_not_opened))
            .setCategory(NotificationCompat.CATEGORY_MISSED_CALL)
            .setContentIntent(openApp(context, null))
            .setAutoCancel(true)
        notify(context, "ring-not-opened", ROOM_ID, builder)
    }

    /** A ring of `account` that came once it was over: a missed call of `caller`, one notice for the call. */
    fun missedRing(context: Context, account: String, callSessionId: String, caller: String) {
        ensureChannels(context)
        val payload = JSONObject().put("tag", "missed-ring-$callSessionId")
        showOther(context, account, payload, context.getString(R.string.chat_missed_call), caller, ChatRules.MISSED, once = true)
    }

    private fun manager(context: Context) = NotificationManagerCompat.from(context)

    private fun allowed(context: Context): Boolean = manager(context).areNotificationsEnabled()

    private fun showBare(context: Context) {
        ensureChannels(context)
        if (!allowed(context)) return
        val builder = NotificationCompat.Builder(context, ChatRules.MESSAGES)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.chat_new_message))
            .setContentIntent(openApp(context, null))
            .setAutoCancel(true)
        notify(context, "chat-bare", ROOM_ID, builder)
    }

    /**
     * A `notification` push (a message reminder, topic `ChatReminder`): its title and body (the message's start in a plain
     * room, else the server's words), and a tap that opens the room at the message when it names one
     * ([ChatRules.notificationRoom]: a link this app signs, never the server's web `link`), else the app.
     */
    private fun showNotification(context: Context, account: String, payload: JSONObject) {
        val title = ChatRules.text(payload.optString("title", ""))?.take(200) ?: context.getString(R.string.chat_new_message)
        val body = ChatRules.snippet(ChatRules.text(payload.optString("body", "")))
        val link = ChatRules.notificationRoom(payload.optString("chatRoomId", ""))
            ?.let { roomLink(context, account, it, payload.optLong("eventSeq", 0L)) }
        showOther(context, account, payload, title, body, ChatRules.OTHER, link)
    }

    /**
     * A test or a reminder of `account`, tagged by the account ([ChatRules.otherTag]) so its sign-out finds it; a tap opens
     * `link` (a room link this app signed), else the app. `once`: shown again for the same thing it makes no sound.
     */
    private fun showOther(
        context: Context, account: String, payload: JSONObject, title: String, body: String?, channel: String,
        link: String? = null, once: Boolean = false,
    ) {
        if (!allowed(context)) return
        val builder = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentIntent(openApp(context, link))
            .setAutoCancel(true)
            .setOnlyAlertOnce(once)
        if (body != null) builder.setContentText(body).setStyle(NotificationCompat.BigTextStyle().bigText(body))
        val tag = ChatRules.otherTag(account, payload.optString("tag", "moqui-other").ifEmpty { "moqui-other" })
        val stamp = stampOf(payload)
        synchronized(pending) {
            // signed out since it was received: nothing of the account is posted again
            if (order.signedOutSince(account, stamp)) return
            notify(context, tag, ROOM_ID, builder)
            otherTags.add(tag)
        }
    }

    /**
     * A message's room notification; `quiet`: shown again with the sender's face that came after it ([Avatars.fetch]),
     * with no sound, and only while it shows that message.
     */
    private fun showRoom(context: Context, account: String, payload: JSONObject, quiet: Boolean = false, taken: Long? = null) {
        val room = ChatRules.plainId(payload.optString("chatRoomId", "")) ?: return
        val eventSeq = payload.optLong("eventSeq", 0L)
        val tag = ChatRules.tag(account, room)
        if (quiet && (shownSeq[tag] != eventSeq || tag !in roomTags(context, account))) return
        // a push of a message read already, or of an earlier one than the room's newest (they came out of order), changes
        // nothing (RoomOrder.take); the newest is kept here, as Android's list of the notifications that show lags a post,
        // and read from that list when a process started for this push has taken none
        if (!quiet && !order.take(tag, eventSeq, { shownOf(context, tag) }, { isShown(context, tag, ROOM_ID) })) {
            Log.i(TAG, "A push of the room $room read already or older than its newest message: not shown")
            return
        }
        if (foreground && shownRoom == "$account/$room") {
            Log.i(TAG, "The room $room shows in the app: its push is not shown")
            return
        }
        val prefs = context.getSharedPreferences("moqui-chat", Context.MODE_PRIVATE)
        if (ChatRules.muted(prefs.getLong("mute.$account.$room", 0L), System.currentTimeMillis())) {
            Log.i(TAG, "The room $room is muted on this phone: its push is not shown")
            return
        }
        if (!allowed(context)) return
        // posted at once when nothing was posted a moment ago, else a moment later, the room's newest only: a burst is a few
        // posts, under Android's rate (POST_DELAY_MS)
        val delay = synchronized(pending) {
            // a face's silent redraw never takes the place of a newer message waiting for its post
            if (quiet && pending[tag]?.quiet == false) return
            // when the push was received (or the face's message taken), else now
            pending[tag] = Pending(context.applicationContext, account, payload, quiet, taken ?: stampOf(payload))
            if (postQueued) return
            postQueued = true
            order.postDelay()
        }
        main.postDelayed({ postPending() }, delay)
    }

    /**
     * The room notifications that waited, each room's newest, at most [ChatRules.POSTS_PER_BATCH] (the rest at the next
     * post), then each account's summary once, when its count changed.
     */
    private fun postPending() {
        val (batch, more) = synchronized(pending) {
            val list = pending.entries.take(ChatRules.POSTS_PER_BATCH).map { it.key to it.value }
            for ((tag, _) in list) pending.remove(tag)
            val left = pending.isNotEmpty()
            postQueued = left
            Pair(list.map { it.second }, left)
        }
        if (batch.isEmpty()) return
        order.posted()
        if (more) main.postDelayed({ postPending() }, ChatRules.POST_DELAY_MS)
        val posted = batch.filter { postRoom(it) }
        for ((account, rooms) in posted.groupBy { it.account }) {
            val tags = rooms.mapNotNull { ChatRules.plainId(it.payload.optString("chatRoomId", "")) }.map { ChatRules.tag(account, it) }
            synchronized(pending) {
                // no summary for an account signed out since its rooms' pushes came
                if (rooms.any { order.signedOutSince(account, it.stamp) }) return@synchronized
                summary(rooms.first().context, account, tags)
            }
        }
    }

    /** A room's notification that waited, posted unless its message was read or its account signed out since: whether it was. */
    private fun postRoom(one: Pending): Boolean {
        val context = one.context
        val account = one.account
        val payload = one.payload
        val quiet = one.quiet
        val room = ChatRules.plainId(payload.optString("chatRoomId", "")) ?: return false
        val eventSeq = payload.optLong("eventSeq", 0L)
        val encrypted = payload.optBoolean("encrypted", false)
        val call = payload.optString("call", "").takeIf { it.isNotEmpty() && it != "null" }
        val mention = payload.optBoolean("mention", false)
        val channel = ChatRules.channel("message", mention, call, payload.optBoolean("external", false))
        val roomName = payload.optString("roomName", "").takeIf { it.isNotEmpty() && it != "null" }
        // an outside sender's number (`senderAddress`, sealed: a text's sender on an SMS or RCS bridge): their name and
        // photo from the phone's contacts, the synced ones too (plans/archive/Comms-Messaging2.md §4), before the server's
        val contact = PhoneBook.lookup(context, ChatRules.text(payload.optString("senderAddress", "")))
        // no sender (a push of an encrypted room may name none): the room, else the app
        val sender = contact?.name ?: payload.optString("senderName", "").takeIf { it.isNotEmpty() && it != "null" }
            ?: roomName ?: context.applicationInfo.loadLabel(context.packageManager).toString()
        val direct = payload.optBoolean("direct", false)
        val count = payload.optInt("count", 1)
        val text = when (call) {
            "missed" -> context.getString(R.string.chat_missed_call)
            "voicemail" -> context.getString(R.string.chat_voicemail)
            else -> ChatRules.snippet(payload.optString("snippet", "").takeIf { it != "null" })
                ?: context.getString(if (encrypted) R.string.chat_open_to_read else R.string.chat_new_message)
        }
        val shown = if (count > 1) "$text (${context.getString(R.string.chat_new_messages, count)})" else text
        val me = Person.Builder().setName(context.getString(R.string.chat_you)).setKey("me").build()
        // the sender's face: an outside sender's avatar kept here, else their initials; a push that names no sender has none
        val named = contact != null || ChatRules.text(payload.optString("senderName", "")) != null
        val contactPhoto = PhoneBook.bitmap(context, contact)
        val avatarUrl = if (named && contactPhoto == null) ChatRules.avatarUrl(payload.optString("senderAvatarUrl", "")) else null
        val face = contactPhoto?.let { IconCompat.createWithBitmap(it) } ?: if (named) Avatars.icon(context, account, sender, avatarUrl) else null
        val from = Person.Builder().setName(sender)
            .setKey(ChatRules.personKey(account, payload.optString("senderUserId", ""), sender))
            .apply { if (face != null) setIcon(face) }
            .build()
        val style = NotificationCompat.MessagingStyle(me)
            .setConversationTitle(if (direct) null else roomName)
            .setGroupConversation(!direct)
            .addMessage(shown, payload.optLong("sentDate", System.currentTimeMillis()), from)
        val link = roomLink(context, account, room, eventSeq)
        val shortcutId = ChatRules.shortcutId(account, room)
        // a direct room's shortcut has the person's face, another room's its name's initials
        val shortcutIcon = if (direct && contactPhoto != null) {
            IconCompat.createWithAdaptiveBitmap(contactPhoto)
        } else if (direct && named) {
            Avatars.shortcutIcon(context, account, sender, avatarUrl)
        } else {
            Avatars.shortcutIcon(context, account, roomName ?: sender, null)
        }
        val builder = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setStyle(style)
            .setContentTitle(roomName ?: sender)
            .setContentText(shown)
            .setNumber(count)
            .setCategory(if (call != null) NotificationCompat.CATEGORY_MISSED_CALL else NotificationCompat.CATEGORY_MESSAGE)
            .setShortcutId(shortcutId)
            .setGroup(ChatRules.group(account))
            .setContentIntent(openApp(context, link))
            .setAutoCancel(true)
            .setOnlyAlertOnce(quiet)
            .addExtras(android.os.Bundle().apply { putLong(EXTRA_SEQ, eventSeq) })
        val room0 = RoomAction(account, room, eventSeq)
        if (encrypted) {
            // the page encrypts: Reply opens the room
            builder.addAction(0, context.getString(R.string.chat_reply), openApp(context, link))
        } else {
            val input = RemoteInput.Builder(ChatActionReceiver.REPLY_TEXT).setLabel(context.getString(R.string.chat_reply_hint)).build()
            val reply = NotificationCompat.Action.Builder(0, context.getString(R.string.chat_reply), action(context, ChatActionReceiver.REPLY, room0, true))
                .addRemoteInput(input)
                .setAllowGeneratedReplies(true)
                .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
                .build()
            builder.addAction(reply)
        }
        builder.addAction(
            NotificationCompat.Action.Builder(0, context.getString(R.string.chat_mark_read), action(context, ChatActionReceiver.READ, room0, false))
                .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_MARK_AS_READ)
                .setShowsUserInterface(false)
                .build()
        )
        builder.addAction(0, context.getString(R.string.chat_mute_hour), action(context, ChatActionReceiver.MUTE, room0, false))
        // a text's one-time code (plans/archive/Comms-Messaging.md §18.3 phase 21): Copy code, and secret on a secure lock screen
        // (SEC-CLI-115), which shows nothing of it, so Copy code needs the phone unlocked. Not VISIBILITY_PRIVATE with a
        // public version: Android shows that version only when the user set the lock screen to hide sensitive content,
        // so under its default, all content, the code would show.
        val code = payload.optJSONObject("otp")?.optString("code", "")?.takeIf { ChatActionReceiver.isCode(it) }
        if (code != null) {
            builder.addAction(0, context.getString(R.string.chat_copy_code), copyAction(context, room0, code))
            builder.setVisibility(NotificationCompat.VISIBILITY_SECRET)
        }
        val tag = ChatRules.tag(account, room)
        synchronized(pending) {
            // read up to its message, or signed out, since it was taken: nothing is posted, the shortcut not made again
            if (order.signedOutSince(account, one.stamp) || (eventSeq > 0 && eventSeq <= order.readUpTo(tag))) return false
            if (quiet && shownSeq[tag] != eventSeq) return false
            pushShortcut(context, shortcutId, roomName ?: sender, link, shortcutIcon)
            notify(context, tag, ROOM_ID, builder)
            shownSeq[tag] = eventSeq
            shownPayload[tag] = Pair(account, payload)
            postedAt[tag] = System.currentTimeMillis()
        }
        // the face comes later: the notification is shown again with it, silently, if it still shows this message
        if (!quiet && avatarUrl != null && Avatars.wanted(context, account, avatarUrl)) {
            val app = context.applicationContext
            // with the clears this message was taken with: a read or sign-out since leaves the face unposted
            Avatars.fetch(app, account, avatarUrl) { showRoom(app, account, payload, quiet = true, taken = one.stamp) }
        }
        return true
    }

    /**
     * The summary of an account's room notifications, which groups them: its count the rooms shown and those just posted
     * (`posted`, which Android's list may not show yet), posted again only when that count changed.
     */
    private fun summary(context: Context, account: String, posted: List<String>) {
        val rooms = order.summaryCount(account, roomTags(context, account), posted, { isShown(context, ChatRules.summaryTag(account), SUMMARY_ID) }) ?: return
        if (rooms < 2) return
        val builder = NotificationCompat.Builder(context, ChatRules.MESSAGES)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.chat_summary, rooms))
            .setGroup(ChatRules.group(account))
            .setGroupSummary(true)
            .setContentIntent(openApp(context, null))
            .setAutoCancel(true)
            .setSilent(true)
        notify(context, ChatRules.summaryTag(account), SUMMARY_ID, builder)
    }

    /**
     * The message the room's notification `tag` shows and when it was posted (its seq kept in its extras), for a process
     * started for a later push, which has no newest of its own; null when none shows.
     */
    private fun shownOf(context: Context, tag: String): Pair<Long, Long>? {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return null
        val shown = manager.activeNotifications.firstOrNull { it.id == ROOM_ID && it.tag == tag } ?: return null
        val seq = shown.notification.extras.getLong(EXTRA_SEQ, -1L).takeIf { it >= 0 } ?: return null
        return Pair(seq, shown.postTime)
    }

    /** Whether the notification `tag` (of `id`) shows, by Android's list (which lags a post). */
    private fun isShown(context: Context, tag: String, id: Int): Boolean {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        return manager.activeNotifications.any { it.id == id && it.tag == tag }
    }

    /** The room notifications of `account` that show, but for the one of `except` (a tag). */
    private fun roomTags(context: Context, account: String, except: String? = null): List<String> =
        shownTags(context, ChatRules.tag(account, ""), except)

    /** The tags of the notifications that show whose tag starts with `prefix`, but for `except`. */
    private fun shownTags(context: Context, prefix: String, except: String? = null): List<String> {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return emptyList()
        return manager.activeNotifications
            .filter { it.id == ROOM_ID && it.tag?.startsWith(prefix) == true && it.tag != except }
            .mapNotNull { it.tag }
    }

    /**
     * A room of `account` read here or on another device, up to `upTo` (the server's clear's `lastReadEventSeq`, Mark read's
     * or a reply's message), or with none (the room shown in the app, the page's read, a mute) up to its newest here: no
     * message at or below that shows again, and its notification goes when what it shows is read, a newer message staying
     * ([ChatRules.RoomOrder.read]). The summary goes only when no other room of the account shows, by Android's list and
     * the rooms posted here (the list lags a post), read in the lock with the cancels. After a Reply from the shade it
     * comes through [afterReply], since Android 15 and later drop a cancel during the reply. `known` holds a page's read.
     */
    fun clear(context: Context, account: String, room: String, upTo: Long? = null, known: Long? = null): Boolean {
        val plain = ChatRules.plainId(room) ?: return true
        val tag = ChatRules.tag(account, plain)
        synchronized(pending) {
            // a failed reply's or read's notice of the room goes with any read of it
            for (notice in listOf(failedTag(account, plain, "reply"), failedTag(account, plain, "read"))) {
                manager(context).cancel(notice, ROOM_ID)
                otherTags.remove(notice)
            }
            // what the notification shows: the message posted here, else its extras (a process that posted none)
            val goes = order.read(tag, upTo, known) { shownSeq[tag] ?: shownOf(context, tag)?.first }
            val floor = order.readUpTo(tag)
            pending[tag]?.let { waiting -> if (waiting.payload.optLong("eventSeq", 0L) in 1..floor) pending.remove(tag) }
            if (!goes) return false
            manager(context).cancel(tag, ROOM_ID)
            shownSeq.remove(tag)
            shownPayload.remove(tag)
            postedAt.remove(tag)
            val prefix = ChatRules.tag(account, "")
            val others = shownRooms(context, account, tag) + pending.keys.filter { it.startsWith(prefix) && it != tag }
            if (others.isEmpty()) {
                manager(context).cancel(ChatRules.summaryTag(account), SUMMARY_ID)
                order.summaryGone(account)
            }
        }
        return true
    }

    /** `Notification.FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY` (Android 15), which a post again must not carry. */
    private const val LIFETIME_EXTENDED = 0x10000

    /** How long a cancel after a post again waits for Android to have posted it. */
    private const val REPOST_MS = 1000L

    /** Where [afterReply]'s work waits out [REPOST_MS], so no thread of the app's (Native.work's) is held for it. */
    private val later by lazy {
        java.util.concurrent.Executors.newSingleThreadScheduledExecutor { run -> Thread(run, "moqui-reply").apply { isDaemon = true } }
    }

    /**
     * What follows a Reply from the room's notification in the shade, `work` (its [clear] or [repost], the failed reply's
     * notice, then the receiver's `finish`): on Android 15 and later, which keep the notification while a direct reply is
     * under way and drop the app's cancel, the notification is posted again without that hold first ([endReply]) and
     * `work` runs [REPOST_MS] later on a thread of its own, holding none of the app's; else at once. [repost]'s cancel
     * of a room with nothing posted here holds then too.
     */
    fun afterReply(context: Context, account: String, room: String, work: () -> Unit) {
        val tag = ChatRules.plainId(room)?.let { ChatRules.tag(account, it) }
        val reposted = tag != null && synchronized(pending) { endReply(context, tag) }
        if (reposted) {
            try {
                // an error of the work is logged (a scheduled task's is otherwise kept in its future, unseen); the work's
                // own finally still finishes the receiver
                val logged = Runnable {
                    try {
                        work()
                    } catch (err: Throwable) {
                        Log.e(TAG, "The reply's clear failed", err)
                    }
                }
                later.schedule(logged, REPOST_MS, java.util.concurrent.TimeUnit.MILLISECONDS)
                return
            } catch (err: java.util.concurrent.RejectedExecutionException) {
                Log.w(TAG, "The reply's clear was not put off: ${err.message}")
            }
        }
        work()
    }

    /**
     * The room's notification `tag` posted again as it shows, quietly and without [LIFETIME_EXTENDED], after a Reply from
     * it in the shade: while a direct reply is under way Android 15 and later keep the notification and drop the app's
     * cancel, until the app posts it again. Whether it was posted: a cancel then waits [REPOST_MS], since Android posts an
     * update a moment after it is asked and cancels at once. Called in the lock of `pending`.
     */
    private fun endReply(context: Context, tag: String): Boolean {
        // below Android 15 a cancel during a reply holds
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) return false
        val manager = context.getSystemService(NotificationManager::class.java) ?: return false
        val shown = try {
            manager.activeNotifications.firstOrNull { it.id == ROOM_ID && it.tag == tag }
        } catch (err: Exception) {
            null
        } ?: return false
        val again = shown.notification
        again.flags = (again.flags or Notification.FLAG_ONLY_ALERT_ONCE) and LIFETIME_EXTENDED.inv()
        return try {
            manager.notify(tag, ROOM_ID, again)
            true
        } catch (err: SecurityException) {
            // notifications turned off meanwhile
            false
        }
    }

    /** The tag of a room's notice that a reply (`what` reply) or a read (read) from a notification failed. */
    private fun failedTag(account: String, room: String, what: String) = ChatRules.otherTag(account, "$what-failed-$room")

    /**
     * The room's notification posted again as it was, quietly, after a reply from it in the shade: Android shows the
     * reply's spinner until the app posts or cancels that notification. With nothing posted here to post again (a
     * process started for the reply), it goes.
     */
    fun repost(context: Context, account: String, room: String) {
        val plain = ChatRules.plainId(room) ?: return
        val tag = ChatRules.tag(account, plain)
        val shown = shownPayload[tag]
        if (shown == null) {
            synchronized(pending) { manager(context).cancel(tag, ROOM_ID) }
            return
        }
        postRoom(Pending(context.applicationContext, shown.first, shown.second, true, order.now()))
    }

    /** When the room's notification was last posted here (for the tests), or null. */
    internal fun postedAtOf(tag: String): Long? = postedAt[tag]

    /**
     * Every room of `account` read (the page's Mark all read), each up to its newest here: their notifications and the
     * summary go, and what waits to be posted.
     */
    fun clearAll(context: Context, account: String) {
        val prefix = ChatRules.tag(account, "")
        synchronized(pending) {
            val tags = roomTags(context, account).toSet() + shownSeq.keys.filter { it.startsWith(prefix) } + pending.keys.filter { it.startsWith(prefix) }
            pending.keys.removeAll { it.startsWith(prefix) }
            for (tag in tags) {
                order.read(tag, null) { shownSeq[tag] ?: shownOf(context, tag)?.first }
                manager(context).cancel(tag, ROOM_ID)
            }
            manager(context).cancel(ChatRules.summaryTag(account), SUMMARY_ID)
            order.summaryGone(account)
            shownSeq.keys.removeAll { it.startsWith(prefix) }
            shownPayload.keys.removeAll { it.startsWith(prefix) }
            postedAt.keys.removeAll { it.startsWith(prefix) }
        }
    }

    /**
     * `account` signed out: a sign-out counted ([ChatRules.RoomOrder.signedOut]), what waits dropped, and every room and
     * other notification of the account posted here or in Android's list cancelled, in the lock: what was received before
     * it and is shown after posts nothing.
     */
    private fun signOut(context: Context, account: String) {
        val prefix = ChatRules.tag(account, "")
        val others = ChatRules.otherTag(account, "")
        synchronized(pending) {
            order.signedOut(prefix, account)
            val tags = roomTags(context, account).toSet() + shownSeq.keys.filter { it.startsWith(prefix) } + pending.keys.filter { it.startsWith(prefix) }
            pending.keys.removeAll { it.startsWith(prefix) }
            for (tag in tags) manager(context).cancel(tag, ROOM_ID)
            manager(context).cancel(ChatRules.summaryTag(account), SUMMARY_ID)
            shownSeq.keys.removeAll { it.startsWith(prefix) }
            shownPayload.keys.removeAll { it.startsWith(prefix) }
            postedAt.keys.removeAll { it.startsWith(prefix) }
            for (tag in shownTags(context, others).toSet() + otherTags.filter { it.startsWith(others) }) manager(context).cancel(tag, ROOM_ID)
            otherTags.removeAll { it.startsWith(others) }
        }
    }

    /**
     * `account` is signed out here (`MobileHost::account_signed_out`, src/host.rs: every sign-out, one its server did not
     * hear included): its room notifications and their summary go ([clearAll]), and its other ones (a test, a reminder);
     * its conversation shortcuts ([ChatRules.shortcutId], long-lived, so kept by Android past the dynamic list) are
     * removed; and a room of it the shell showed is shown no more. Nothing of its chats (a sender, a snippet, a room's
     * name) stays for the next person to use the phone (SEC-CLI-100).
     */
    @JvmStatic
    fun forgetAccount(context: Context, account: String) {
        val plainAccount = ChatRules.accountId(account) ?: return
        val app = context.applicationContext
        signOut(app, plainAccount)
        Avatars.forget(app, plainAccount)
        if (shownRoom?.startsWith("$plainAccount/") == true) shownRoom = null
        try {
            val prefix = ChatRules.shortcutId(plainAccount, "")
            val ids = ShortcutManagerCompat.getShortcuts(
                app, ShortcutManagerCompat.FLAG_MATCH_DYNAMIC or ShortcutManagerCompat.FLAG_MATCH_CACHED
            ).map { it.id }.filter { it.startsWith(prefix) }
            // another account whose id starts with this one's and a `-` loses a shortcut too, made again by its next push
            if (ids.isNotEmpty()) ShortcutManagerCompat.removeLongLivedShortcuts(app, ids)
        } catch (err: Exception) {
            Log.w(TAG, "The conversation shortcuts of a signed-out account were not removed: ${err.message}")
        }
    }

    /**
     * The page read a room of `account` up to `upTo` (`notify_clear`, src/commands.rs; 0: not known, up to its newest
     * here), here or on another device; `*`: every room. Its notification goes unless it shows a newer message. `known` is
     * the newest message of the room the account's store has (0: none), past which the page's word does not count.
     */
    @JvmStatic
    fun clearRoom(context: Context, account: String, room: String, upTo: Long, known: Long) {
        val plainAccount = ChatRules.accountId(account) ?: return
        if (room == "*") clearAll(context.applicationContext, plainAccount)
        else clear(context.applicationContext, plainAccount, room, upTo.takeIf { it > 0 }, known)
    }

    /**
     * The room of `account` the shell shows now (empty: none; `chat_room_shown`, src/commands.rs): its pushes show no
     * notification while the app is in front, and the one it had goes.
     */
    @JvmStatic
    fun roomShown(context: Context, account: String, room: String) {
        val plainAccount = ChatRules.accountId(account)
        val plainRoom = ChatRules.plainId(room)
        if (plainAccount == null || plainRoom == null) {
            shownRoom = null
            return
        }
        shownRoom = "$plainAccount/$plainRoom"
        clear(context.applicationContext, plainAccount, plainRoom)
    }

    /** Mute the room on this phone for an hour ([ChatRules.MUTE_MS]). */
    fun mute(context: Context, account: String, room: String) {
        context.getSharedPreferences("moqui-chat", Context.MODE_PRIVATE).edit()
            .putLong("mute.$account.$room", System.currentTimeMillis() + ChatRules.MUTE_MS)
            .apply()
        clear(context, account, room)
    }

    /**
     * A reply that could not be queued: a notification of its own says so and keeps its text (the room's keeps its message,
     * a newer one too), and a tap opens the room; it goes with the account's sign-out.
     */
    fun replyFailed(context: Context, account: String, room: String, text: String, stamp: Long) {
        val plain = ChatRules.plainId(room) ?: return
        if (!allowed(context)) return
        val builder = NotificationCompat.Builder(context, ChatRules.MESSAGES)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.chat_reply_failed))
            .setContentText(text)
            .setContentIntent(openApp(context, roomLink(context, account, plain, 0L)))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
        synchronized(pending) {
            // signed out since the reply was taken: the text is not shown again
            if (order.signedOutSince(account, stamp)) return
            val tag = failedTag(account, plain, "reply")
            notify(context, tag, ROOM_ID, builder)
            otherTags.add(tag)
        }
    }

    /**
     * A Mark read that could not be queued: a short notice of its own says so (the room's notification stays, to mark
     * read again or open), and a tap opens the room; it goes with a read of the room or the account's sign-out.
     */
    fun readFailed(context: Context, account: String, room: String, stamp: Long) {
        val plain = ChatRules.plainId(room) ?: return
        if (!allowed(context)) return
        val builder = NotificationCompat.Builder(context, ChatRules.MESSAGES)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(context.getString(R.string.chat_read_failed))
            .setContentIntent(openApp(context, roomLink(context, account, plain, 0L)))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setTimeoutAfter(60_000)
        synchronized(pending) {
            if (order.signedOutSince(account, stamp)) return
            val tag = failedTag(account, plain, "read")
            notify(context, tag, ROOM_ID, builder)
            otherTags.add(tag)
        }
    }

    /** A room's tap link, signed by Rust so no other app can send one (`Native.roomLink`); null without the library. */
    private fun roomLink(context: Context, account: String, room: String, eventSeq: Long): String? {
        if (!Native.ensure(context)) return null
        return Native.roomLink(Native.dataDir(context), account, room, eventSeq)
    }

    private fun notify(context: Context, tag: String, id: Int, builder: NotificationCompat.Builder) {
        try {
            manager(context).notify(tag, id, builder.build())
        } catch (err: SecurityException) {
            Log.w(TAG, "Notifications are not allowed: ${err.message}")
        }
    }

    /** The conversation shortcut of a room, so Android shows its notification as a conversation; `icon` null: the app's. */
    private fun pushShortcut(context: Context, id: String, name: String, link: String?, icon: IconCompat?) {
        val intent = if (link != null) {
            Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(context.packageName)
        } else {
            context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return
        }
        try {
            val shortcut = ShortcutInfoCompat.Builder(context, id)
                .setShortLabel(name.take(40))
                .setLongLived(true)
                .setIcon(icon ?: IconCompat.createWithResource(context, R.mipmap.ic_launcher))
                .setIntent(intent)
                .build()
            ShortcutManagerCompat.pushDynamicShortcut(context, shortcut)
        } catch (err: Exception) {
            Log.w(TAG, "No conversation shortcut for the room: ${err.message}")
        }
    }

    /** What a tap opens: the room at the message (a link the app signed and takes, src/lib.rs), or the app. */
    private fun openApp(context: Context, link: String?): PendingIntent {
        val intent = if (link != null) {
            Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(context.packageName)
        } else {
            context.packageManager.getLaunchIntentForPackage(context.packageName) ?: Intent()
        }
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(context, (link ?: "app").hashCode(), intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /**
     * A room's action, to [ChatActionReceiver]. The account, room and message are in the intent's data
     * ([ChatActionReceiver.actionUri]), which a mutable PendingIntent's fill-in cannot change (no `FILL_IN_DATA`); a
     * Reply's intent is mutable only for the text Android fills in.
     */
    private fun action(context: Context, what: String, room: RoomAction, mutable: Boolean): PendingIntent {
        val intent = Intent(context, ChatActionReceiver::class.java)
            .setAction(what)
            .setData(ChatActionReceiver.actionUri(room.account, room.room, room.eventSeq))
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or when {
            !mutable -> PendingIntent.FLAG_IMMUTABLE
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> PendingIntent.FLAG_MUTABLE
            else -> 0
        }
        return PendingIntent.getBroadcast(context, 0, intent, flags)
    }

    /** Copy code: the code in the action's data (never its extras), to the receiver that puts it on the clipboard. */
    private fun copyAction(context: Context, room: RoomAction, code: String): PendingIntent {
        val intent = Intent(context, ChatActionReceiver::class.java)
            .setAction(ChatActionReceiver.COPY)
            .setData(ChatActionReceiver.actionUri(room.account, room.room, room.eventSeq).buildUpon()
                .appendQueryParameter(ChatActionReceiver.CODE, code).build())
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private data class RoomAction(val account: String, val room: String, val eventSeq: Long)
}
