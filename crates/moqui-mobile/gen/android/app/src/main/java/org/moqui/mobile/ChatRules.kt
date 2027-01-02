// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/**
 * The rules of a chat notification that need no Android (plans/archive/Comms-Messaging.md §7.4), so the JVM tests check them
 * (app/src/test): the channel a push goes to, a room's tag, the room link a tap opens, and a mute's end.
 */
object ChatRules {
    const val MESSAGES = "chat-messages"
    const val MENTIONS = "chat-mentions"
    const val TEXTS = "chat-texts"
    const val MISSED = "calls-missed"
    const val OTHER = "other"

    /** Every channel of the app's own notifications, beside the calls' (`calls-ring`, `calls-ongoing`). */
    val CHANNELS = listOf(MESSAGES, MENTIONS, TEXTS, MISSED, OTHER)

    /** How long Mute 1 hour mutes a room on this phone. */
    const val MUTE_MS = 60 * 60 * 1000L

    private val ID = Regex("^[A-Za-z0-9_-]{1,64}$")
    private val ACCOUNT = Regex("^[A-Za-z0-9][A-Za-z0-9.-]{0,299}$")

    /** The channel of a chat push: a missed call or a voicemail, a mention or a reply, an outside number's text, else a message. */
    fun channel(kind: String?, mention: Boolean, call: String?, external: Boolean): String = when {
        kind == "notification" -> OTHER
        // a test shows as a message does, so it checks the channel that matters
        kind == "test" -> MESSAGES
        call != null -> MISSED
        mention -> MENTIONS
        external -> TEXTS
        else -> MESSAGES
    }

    /**
     * The tag of a room's notification of an account (`chat-<account>/<room>`): another account's room of the same id
     * (another server's) is another notification, and a clear removes only that account's.
     */
    fun tag(account: String, room: String): String = "chat-$account/$room"

    /** The tag of the summary that groups an account's room notifications. */
    fun summaryTag(account: String): String = "chat-summary-$account"

    /** The group of an account's room notifications. */
    fun group(account: String): String = "chat-$account"

    /**
     * The tag of an account's other notification (a test, a reminder; `tag` the push's own), so the same tag of another
     * account is another notification and an account's sign-out finds its own ([ChatNotifications.forgetAccount]).
     */
    fun otherTag(account: String, tag: String): String = "other-$account/$tag"

    /** The id of the conversation shortcut of a room of an account. */
    fun shortcutId(account: String, room: String): String = "chat-$account-$room"

    /** A room id: letters, digits, `-` and `_`, as the server makes them. */
    fun plainId(text: String?): String? = text?.trim()?.takeIf { ID.matches(it) }

    /**
     * An account id as the app makes them (`moqui_client::account::account_id`): a host's letters, digits, `.` and `-`,
     * a `-` and a hex digest (`chat.example.com-0123456789ab`). The native code still looks it up among the accounts.
     */
    fun accountId(text: String?): String? = text?.trim()?.takeIf { ACCOUNT.matches(it) && !it.contains("..") }
    /** Whether a room muted until [untilMs] (0: not muted) is muted at [now]. */
    fun muted(untilMs: Long, now: Long): Boolean = untilMs > now

    /**
     * How long after a room's newest message was taken a push of an earlier one is dropped though Android's list does not
     * show the room's notification (the list lags a post); after it, an earlier message shows unless the notification
     * still shows (see [RoomOrder.take]).
     */
    const val ORDER_WINDOW_MS = 60_000L

    /**
     * The gap between two posts of the room notifications: Android drops a package's notification posts over about five a
     * second ("Package enqueue rate … Shedding"), which ate a burst's last messages. A post with none in this time goes
     * at once (a single message waits for nothing); one after waits for the rest of it, the room's newest only.
     */
    const val POST_DELAY_MS = 400L

    /** The rooms posted at most in one post: the rest wait for the next ([POST_DELAY_MS] later). */
    const val POSTS_PER_BATCH = 4

    /**
     * The order of each room's pushes (by its notification's tag) and how far each room was read, the accounts' sign-outs,
     * and the posts' pace and the summaries' counts, in memory (Android's list of shown notifications lags a post).
     * `clock` is the time in milliseconds; `keep` the rooms kept (a room let go loses its newest and how far it was read).
     */
    class RoomOrder(private val clock: () -> Long, private val keep: Int = 500) {
        private class Taken(val seq: Long, val at: Long)
        private val rooms = LinkedHashMap<String, Taken>()
        private val floors = HashMap<String, Long>()
        private val summaries = HashMap<String, Int>()
        private val signOuts = HashMap<String, Long>()
        private var events = 0L
        private var lastPost = Long.MIN_VALUE / 2

        /**
         * Whether a push of message `seq` for the room `tag` shows; when it does it is the room's newest. A message the
         * room was read up to ([read]) never shows again. Pushes come out of order (two of a room sent at once, the push
         * service's own order), and a message's sent date does not order them (a bridged room's is the network's, its seq
         * the arrival's), so only the seq does: while the room's notification shows (`showing`, Android's list, asked only
         * here) an earlier message never takes its place; in [ORDER_WINDOW_MS] after the newest was taken an earlier one
         * is dropped though the list does not show it yet (it lags); after that, with the notification gone (dismissed),
         * an earlier one shows. So a server whose seqs started again (its data loaded again, a development server) shows
         * nothing new of a room until that room's notification is dismissed and, below where the room was read, until the
         * app's process starts again. `shown` is the seq and post time of what the notification shows (its extras), asked
         * only when this process has taken nothing for the room. A push with no seq (0) shows and changes nothing.
         */
        @Synchronized
        fun take(tag: String, seq: Long, shown: () -> Pair<Long, Long>?, showing: () -> Boolean): Boolean {
            if (seq <= 0) return true
            if (seq <= (floors[tag] ?: 0L)) return false
            val now = clock()
            // what the notification shows, read once: kept as the room's newest
            val known = rooms[tag] ?: shown()?.let { Taken(it.first, it.second).also { seen -> remember(tag, seen) } }
            val shows = known == null || seq >= known.seq || (now - known.at >= ORDER_WINDOW_MS && !showing())
            if (shows) {
                remember(tag, Taken(seq, now))
            }
            return shows
        }

        /**
         * The room read up to `upTo` (a server's clear, the page's read, Mark read, a reply), or, with no seq (the room
         * shown in the app, a mute), up to its newest here: no message at or below it shows again. `shows` is the message
         * the room's notification shows (posted here, else its extras in a process that posted none; null: none shows),
         * asked here. `known` is given with a page's read: the newest message the app knows of the room (0: none), and the
         * read is held to it, or to the room's newest here when that is later, so that no page's word keeps away what comes
         * after. Whether the notification goes: it does when what it shows is read; a newer message (one that came
         * after the one read) stays. A process that has taken nothing for the room takes what shows as its newest.
         */
        @Synchronized
        fun read(tag: String, upTo: Long?, known: Long? = null, shows: () -> Long? = { null }): Boolean {
            val shown = shows()?.takeIf { it > 0 }
            if (rooms[tag] == null && shown != null) remember(tag, Taken(shown, clock()))
            val newest = rooms[tag]?.seq
            val read = if (upTo != null && known != null) minOf(upTo, maxOf(known, newest ?: 0L)) else upTo
            val floor = maxOf(floors[tag] ?: 0L, read ?: newest ?: 0L)
            if (floor > 0) floors[tag] = floor
            return shown == null || shown <= floor
        }

        /** The room's newest kept (the latest last), the oldest rooms let go past `keep`, with how far they were read. */
        private fun remember(tag: String, taken: Taken) {
            rooms.remove(tag)
            rooms[tag] = taken
            while (rooms.size > keep) {
                val gone = rooms.keys.first()
                rooms.remove(gone)
                floors.remove(gone)
            }
        }

        /** How far the room was read (0: not known): a message at or below it shows nothing. */
        @Synchronized
        fun readUpTo(tag: String): Long = floors[tag] ?: 0L

        /** The count of events so far, for a push as it is received: a sign-out after it leaves it unshown ([signedOutSince]). */
        @Synchronized
        fun now(): Long = events

        /** `account` signed out (its rooms' tags start with `prefix`): its rooms forgotten, and a sign-out counted. */
        @Synchronized
        fun signedOut(prefix: String, account: String) {
            rooms.keys.removeAll { it.startsWith(prefix) }
            floors.keys.removeAll { it.startsWith(prefix) }
            summaries.remove(account)
            signOuts[account] = ++events
        }

        /** Whether `account` signed out after `stamp` ([now] when its push was received). */
        @Synchronized
        fun signedOutSince(account: String, stamp: Long): Boolean = (signOuts[account] ?: 0L) > stamp

        /** How long the next post waits: none when nothing was posted for [POST_DELAY_MS], else the rest of it. */
        @Synchronized
        fun postDelay(): Long = (lastPost + POST_DELAY_MS - clock()).coerceIn(0L, POST_DELAY_MS)

        /** A post made now. */
        @Synchronized
        fun posted() {
            lastPost = clock()
        }

        /**
         * The count of `account`'s summary to post (the rooms shown, `shown`, and those just posted, `posted`: Android's
         * list lags the posts), or null when it shows already (`summaryShown`, asked only then) with that count: a summary
         * swiped or tapped away is posted again.
         */
        @Synchronized
        fun summaryCount(account: String, shown: Collection<String>, posted: Collection<String>, summaryShown: () -> Boolean): Int? {
            val count = (shown.toSet() + posted.toSet()).size
            if (summaries[account] == count && summaryShown()) return null
            summaries[account] = count
            return count
        }

        /** The summary of `account` is gone (cancelled): the next count posts it again. */
        @Synchronized
        fun summaryGone(account: String) {
            summaries.remove(account)
        }
    }

    /** The text of a room's notification: the snippet, or nothing when there is none (an encrypted room, previews off). */
    fun snippet(text: String?): String? = text?.trim()?.takeIf { it.isNotEmpty() }?.take(500)

    /** A text field of a payload as `optString` gives it: null for none, empty, or JSON's null (`"null"`). */
    fun text(value: String?): String? = value?.takeIf { it.isNotEmpty() && it != "null" }

    /**
     * The room a `notification` push (a message reminder) opens at its message on a tap: its `chatRoomId` when it names a
     * room, else null, and the tap opens the app (a notification of no room). Never the server's `link`, a web page: the
     * app opens only room links it signed (`Native.roomLink`).
     */
    fun notificationRoom(chatRoomId: String?): String? = plainId(text(chatRoomId))

    // ---- the sender's face (MG2): drawn initials, or an outside sender's avatar fetched over https ----

    /** The longest avatar link taken from a push (the server sends at most 512 bytes). */
    const val AVATAR_URL_MAX = 512

    /** How long a fetched avatar is used before it is fetched again. */
    const val AVATAR_FRESH_MS = 24 * 60 * 60 * 1000L

    /** How long an avatar that did not come is not asked for again. */
    const val AVATAR_RETRY_MS = 60 * 60 * 1000L

    /** The colors of the initials, the web's (`moqui.avatar.color`, Quasar's brand colors), by a hash of the name. */
    val AVATAR_COLORS = intArrayOf(
        0xFF1976D2.toInt(), 0xFF26A69A.toInt(), 0xFF9C27B0.toInt(), 0xFF21BA45.toInt(), 0xFF31CCEC.toInt(),
        0xFF673AB7.toInt(), 0xFF009688.toInt(), 0xFF3F51B5.toInt(), 0xFF795548.toInt(), 0xFF607D8B.toInt(),
    )

    /**
     * The initials of a name as the web draws them (`moqui.avatar.initials`): the first letter or digit of its first and
     * last words, upper case ("Ada Lovelace" AL; an email address its name, "ada.lovelace@example.com" AL; one word one
     * letter); empty for none.
     */
    fun initials(name: String?): String {
        val text = name?.trim()?.replace(Regex("@.*$"), "") ?: return ""
        if (text.isEmpty()) return ""
        var words = text.split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (words.size == 1) words = words[0].split(Regex("[._-]+")).filter { it.isNotEmpty() }
        val first = firstLetter(words.firstOrNull() ?: "")
        val last = if (words.size > 1) firstLetter(words.last()) else ""
        return (first + last).uppercase(java.util.Locale.ROOT)
    }

    private fun firstLetter(word: String): String {
        var at = 0
        while (at < word.length) {
            val point = word.codePointAt(at)
            if (Character.isLetterOrDigit(point)) return String(Character.toChars(point))
            at += Character.charCount(point)
        }
        return ""
    }

    /** The color of a name's initials, the same each time (the web's hash: `hash * 31 + code point`, 32 bits). */
    fun avatarColor(name: String?): Int {
        var hash = 0L
        val text = name ?: ""
        var at = 0
        while (at < text.length) {
            val point = text.codePointAt(at)
            hash = (hash * 31 + point) and 0xFFFFFFFFL
            at += Character.charCount(point)
        }
        return AVATAR_COLORS[(hash % AVATAR_COLORS.size).toInt()]
    }

    /**
     * A push's `senderAvatarUrl` as the app fetches it: https, on port 443, to a host name with a dot that is not an IP
     * address, `localhost` or `.local` (no fetch into the phone's own network), with no user or password, at most
     * [AVATAR_URL_MAX] characters; else null, and the initials show.
     */
    fun avatarUrl(value: String?): String? {
        val url = text(value)?.trim()?.takeIf { it.length <= AVATAR_URL_MAX } ?: return null
        val uri = try {
            java.net.URI(url)
        } catch (err: Exception) {
            return null
        }
        if (!"https".equals(uri.scheme, ignoreCase = true) || uri.rawUserInfo != null) return null
        if (uri.port != -1 && uri.port != 443) return null
        val host = uri.host?.lowercase(java.util.Locale.ROOT)?.trimEnd('.') ?: return null
        val local = host == "localhost" || host.endsWith(".localhost") || host.endsWith(".local")
        val address = host.startsWith("[") || Regex("^[0-9.]+$").matches(host)
        if (!host.contains('.') || local || address) return null
        return url
    }

    /** The file name of an avatar fetched from [url], kept per account: its SHA-256 in hex. */
    fun avatarKey(url: String): String =
        java.security.MessageDigest.getInstance("SHA-256").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }

    /** Whether an avatar fetched at [savedAt] (0: never) is used at [now] without fetching it again. */
    fun avatarFresh(savedAt: Long, now: Long): Boolean = savedAt > 0 && now - savedAt in 0 until AVATAR_FRESH_MS

    /**
     * The key of a sender as a notification's person: the account's user id when the push names one (the same person
     * under another name), else the name ([senderUserId] null: an outside sender).
     */
    fun personKey(account: String, senderUserId: String?, name: String): String =
        text(senderUserId)?.let { "$account:user:$it" } ?: "$account:$name"
}
