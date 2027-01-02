// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.core.app.RemoteInput
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The chat notifications on a device (plans/archive/Comms-Messaging.md §7.6, Android instrumented tests; run on request on
 * the emulator, as docs/ui/Mobile-Client.md#tests says): an opened push (the payload Rust gives, as a fake FCM message
 * would after `Native.openPush`) shows the room's notification with its actions, Reply hands its text to the outbox,
 * a `clear` removes it, and an account's sign-out removes its notifications and shortcuts.
 */
@RunWith(AndroidJUnit4::class)
class ChatNotificationsTest {
    private lateinit var context: Context
    private val replies = mutableListOf<String>()
    private val reads = mutableListOf<Long>()

    @Before
    fun setUp() {
        context = InstrumentationRegistry.getInstrumentation().targetContext
        if (Build.VERSION.SDK_INT >= 33) {
            InstrumentationRegistry.getInstrumentation().uiAutomation
                .grantRuntimePermission(context.packageName, Manifest.permission.POST_NOTIFICATIONS)
        }
        context.getSharedPreferences("moqui-chat", Context.MODE_PRIVATE).edit().clear().commit()
        ChatActionReceiver.outbox = object : ChatActionReceiver.Outbox {
            override fun reply(context: Context, account: String, room: String, text: String): String? {
                synchronized(replies) { replies.add("$account/$room: $text") }
                return null
            }

            override fun read(context: Context, account: String, room: String, eventSeq: Long): String? {
                synchronized(reads) { reads.add(eventSeq) }
                return null
            }
        }
    }

    @After
    fun tearDown() {
        ChatActionReceiver.outbox = ChatActionReceiver.RustOutbox
        ChatNotifications.foreground = false
        ChatNotifications.roomShown(context, "", "")
        // each room's newest and how far it was read are kept in memory: a sign-out forgets them, so a test starts with none
        ChatNotifications.forgetAccount(context, A)
        ChatNotifications.forgetAccount(context, B)
        Thread.sleep(500) // past ChatRules.POST_DELAY_MS: the next test's first post goes at once
        manager().cancelAll()
        context.getSharedPreferences("moqui-chat", Context.MODE_PRIVATE).edit().clear().commit()
    }

    private fun manager() = context.getSystemService(NotificationManager::class.java)!!

    private fun shownNow(tag: String) = manager().activeNotifications.firstOrNull { it.tag == tag }

    // the notification service posts and cancels on its own thread: wait for it to show (or, gone, to go)
    private fun shown(tag: String) = waitFor { shownNow(tag) != null }.let { shownNow(tag) }

    private fun gone(tag: String) = waitFor { shownNow(tag) == null }.let { shownNow(tag) }

    private fun payload(kind: String = "message", account: String = A) = JSONObject()
        .put("kind", kind).put("account", account).put("chatRoomId", "100").put("eventSeq", 5)
        .put("roomName", "Team").put("senderName", "Ann").put("snippet", "Lunch at noon?").put("count", 1)

    /** An action's intent as the notification makes it: the ids in its data, never its extras. */
    private fun actionIntent(what: String, account: String = A) = Intent(context, ChatActionReceiver::class.java)
        .setAction(what)
        .setData(ChatActionReceiver.actionUri(account, "100", 5L))

    private fun waitFor(what: () -> Boolean) {
        val until = System.currentTimeMillis() + 5_000
        while (!what() && System.currentTimeMillis() < until) Thread.sleep(50)
    }

    @Test
    fun aMessageShowsTheRoomsNotificationAndAClearRemovesIt() {
        ChatNotifications.show(context, payload())
        val room = shown(TAG_A)
        assertNotNull("the room's notification shows", room)
        assertEquals(ChatRules.MESSAGES, room!!.notification.channelId)
        val titles = room.notification.actions.map { it.title.toString() }
        assertEquals(listOf("Reply", "Mark read", "Mute 1 hour"), titles)
        // a real account id (with dots) has its room link and its conversation shortcut
        assertNotNull("a tap opens the room", room.notification.contentIntent)
        assertEquals("chat-$A-100", room.notification.shortcutId)
        ChatNotifications.show(context, JSONObject().put("kind", "clear").put("account", A).put("chatRoomId", "100"))
        assertNull("a clear removes it", gone(TAG_A))
    }

    /**
     * Pushes out of order: a room's push of an earlier message than its notification shows leaves the newer one (on the
     * emulator, 30 messages sent at once by UnifiedPush ended on the 28th, the 29th and 30th never shown).
     */
    @Test
    fun aRoomsOlderPushLeavesTheNewerMessage() {
        val text = { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        ChatNotifications.show(context, payload().put("eventSeq", 30).put("snippet", "Thirty"))
        shown(TAG_A)
        assertEquals("Thirty", text())
        ChatNotifications.show(context, payload().put("eventSeq", 28).put("snippet", "Twenty-eight"))
        Thread.sleep(500)
        assertEquals("the older push changed nothing", "Thirty", text())
        ChatNotifications.show(context, payload().put("eventSeq", 31).put("snippet", "Thirty-one"))
        waitFor { text() == "Thirty-one" }
        assertEquals("a newer one shows", "Thirty-one", text())
    }

    /**
     * A burst out of order with no wait between pushes (Android's list of shown notifications lags each post, and it
     * drops a package's posts over about five a second): the room's notification ends on the newest message.
     */
    @Test
    fun aBurstOutOfOrderEndsOnTheNewestMessage() {
        val text = { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        val seqs = (1..30).shuffled(java.util.Random(7)).toMutableList()
        seqs.remove(30)
        seqs.add(seqs.size / 2, 30) // the newest in the middle: the rest after it are all older
        for (seq in seqs) ChatNotifications.show(context, payload().put("eventSeq", seq).put("snippet", "Message $seq"))
        waitFor { text() == "Message 30" }
        Thread.sleep(1_500)
        assertEquals("Message 30", text())
    }

    /**
     * A burst in order over two rooms with no wait (each a post, with the account's summary): Android drops a package's
     * posts over about five a second ("Shedding"), so on the emulator the rooms ended on earlier messages; posted newest
     * only, at most one post a room in ChatRules.POST_DELAY_MS, each room ends on its newest.
     */
    @Test
    fun aBurstOverTwoRoomsEndsOnEachRoomsNewest() {
        val tagB = "chat-$A/101"
        val text = { tag: String -> shownNow(tag)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        for (seq in 1..60) {
            val room = if (seq % 2 == 0) "100" else "101"
            ChatNotifications.show(context, payload().put("chatRoomId", room).put("eventSeq", seq).put("snippet", "Message $seq"))
        }
        waitFor { text(TAG_A) == "Message 60" && text(tagB) == "Message 59" }
        Thread.sleep(1_500)
        assertEquals("Message 60", text(TAG_A))
        assertEquals("Message 59", text(tagB))
    }

    /**
     * A read with its seq (the server's clear, `lastReadEventSeq`): the notification of 41 goes, 40's late push shows
     * nothing (read already), and 42, which came after the read, shows.
     */
    @Test
    fun aReadRoomDropsALateOlderPushAndShowsANewerOne() {
        val text = { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        ChatNotifications.show(context, payload().put("eventSeq", 41).put("snippet", "Forty-one"))
        waitFor { text() == "Forty-one" }
        ChatNotifications.show(context, JSONObject().put("kind", "clear").put("account", A).put("chatRoomId", "100").put("lastReadEventSeq", 41))
        assertNull("read up to 41: it goes", gone(TAG_A))
        Thread.sleep(500)
        ChatNotifications.show(context, payload().put("eventSeq", 40).put("snippet", "Forty"))
        Thread.sleep(1_000)
        assertNull("40, read already, shows nothing", shownNow(TAG_A))
        ChatNotifications.show(context, payload().put("eventSeq", 42).put("snippet", "Forty-two"))
        waitFor { text() == "Forty-two" }
        assertEquals("42 came after the read", "Forty-two", text())
        // a read up to 41 again (Mark read on an older notification) leaves 42
        ChatNotifications.clear(context, A, "100", 41)
        Thread.sleep(800)
        assertEquals("a newer message stays", "Forty-two", text())
    }

    /**
     * A room read while another of the account was just posted: Android's list lags that post, so the summary and the
     * other room stay (the rooms posted here count too).
     */
    @Test
    fun aClearOfOneRoomKeepsTheSummaryAndAJustPostedOtherRoom() {
        val tag101 = ChatRules.tag(A, "101")
        val summary = ChatRules.summaryTag(A)
        ChatNotifications.show(context, payload().put("eventSeq", 5))
        shown(TAG_A)
        Thread.sleep(600)
        // 101 posted (with the summary) and, before Android's list shows it, 100 read: cancelling the summary would take 101
        ChatNotifications.show(context, payload().put("chatRoomId", "101").put("eventSeq", 6))
        waitFor { ChatNotifications.posted(tag101) }
        ChatNotifications.clear(context, A, "100")
        Thread.sleep(1_500)
        assertNull("the room read goes", shownNow(TAG_A))
        assertNotNull("the room just posted stays", shownNow(tag101))
        assertNotNull("and the summary", shownNow(summary))
    }

    /**
     * A push received and opened before a sign-out, its show waiting for the main thread (busy until the sign-out is
     * over): nothing of the account shows.
     */
    @Test
    fun aPushOpenedBeforeASignOutAndShownAfterItShowsNothing() {
        val sealed = "sealed".toByteArray()
        val plain = payload().apply { remove("account") }.put("eventSeq", 9).toString().toByteArray()
        val opener: (ByteArray) -> ByteArray? = { bytes -> if (bytes.contentEquals(sealed)) plain else null }
        val main = java.util.concurrent.CountDownLatch(1)
        android.os.Handler(android.os.Looper.getMainLooper()).post { main.await(10, java.util.concurrent.TimeUnit.SECONDS) }
        UnifiedPushService.handle(context, org.unifiedpush.android.connector.data.PushMessage(sealed, false), A, opener)
        Thread.sleep(500) // opened, its show queued behind the busy main thread
        ChatNotifications.forgetAccount(context, A)
        main.countDown()
        Thread.sleep(1_500)
        assertNull("opened before the sign-out: not shown", shownNow(TAG_A))
    }

    /**
     * A push received before a sign-out and opened after it (the opener held until the sign-out is over): stamped when
     * it was received, before it was opened, it shows nothing of the account.
     */
    @Test
    fun aPushReceivedBeforeASignOutShowsNothingAfterIt() {
        val sealed = "sealed".toByteArray()
        val plain = payload().apply { remove("account") }.put("eventSeq", 9).toString().toByteArray()
        // the push is received, then the account signs out while it is being opened: stamped when it came, it shows nothing
        val opening = java.util.concurrent.CountDownLatch(1)
        val opener: (ByteArray) -> ByteArray? = { bytes ->
            opening.await(10, java.util.concurrent.TimeUnit.SECONDS)
            if (bytes.contentEquals(sealed)) plain else null
        }
        UnifiedPushService.handle(context, org.unifiedpush.android.connector.data.PushMessage(sealed, false), A, opener)
        ChatNotifications.forgetAccount(context, A)
        opening.countDown()
        Thread.sleep(1_500)
        assertNull("received before the sign-out: not shown", shownNow(TAG_A))
    }

    /** Review finding: another account's room 100 (another server's) is another notification, cleared on its own. */
    @Test
    fun aRoomOfAnotherAccountIsAnotherNotification() {
        ChatNotifications.show(context, payload())
        ChatNotifications.show(context, payload(account = B))
        assertNotNull(shown(TAG_A))
        assertNotNull(shown(TAG_B))
        // the page read B's room (notify_clear): only B's goes
        ChatNotifications.clearRoom(context, B, "100", 0, 0)
        assertNull(gone(TAG_B))
        assertNotNull(shownNow(TAG_A))
    }

    @Test
    fun aMentionGoesToMentionsAndAnEncryptedRoomShowsNoText() {
        ChatNotifications.show(context, payload().put("mention", true))
        assertEquals(ChatRules.MENTIONS, shown(TAG_A)!!.notification.channelId)
        val encrypted = payload().put("chatRoomId", "101").put("encrypted", true)
        encrypted.remove("snippet")
        ChatNotifications.show(context, encrypted)
        val sealed = shown(ChatRules.tag(A, "101"))!!.notification
        val text = sealed.extras.getCharSequence("android.text").toString()
        assertTrue(text, text.contains("open the app"))
    }

    /**
     * SEC-CLI-115: a text's one-time code is secret on a secure lock screen, with no public version (shown only when the
     * user set the lock screen to hide sensitive content, so the code would show under the default); Copy code is there.
     */
    @Test
    fun aOneTimeCodeIsSecretOnTheLockScreen() {
        ChatNotifications.show(context, payload().put("snippet", "Your code is 123456").put("otp", JSONObject().put("code", "123456")))
        val coded = shown(TAG_A)!!.notification
        assertEquals(Notification.VISIBILITY_SECRET, coded.visibility)
        assertNull("no public version", coded.publicVersion)
        assertTrue(coded.actions.map { it.title.toString() }.contains("Copy code"))
    }

    @Test
    fun replyGoesThroughTheOutbox() {
        ChatNotifications.show(context, payload())
        val intent = actionIntent(ChatActionReceiver.REPLY)
        val input = RemoteInput.Builder(ChatActionReceiver.REPLY_TEXT).build()
        RemoteInput.addResultsToIntent(arrayOf(input), intent, Bundle().apply { putCharSequence(ChatActionReceiver.REPLY_TEXT, "Yes") })
        context.sendBroadcast(intent)
        waitFor { synchronized(replies) { replies.isNotEmpty() } }
        assertEquals(listOf("$A/100: Yes"), synchronized(replies) { replies.toList() })
        assertNull("the room's notification goes after the reply", gone(TAG_A))
        ChatNotifications.show(context, payload())
        context.sendBroadcast(actionIntent(ChatActionReceiver.READ))
        waitFor { synchronized(reads) { reads.isNotEmpty() } }
        assertEquals(listOf(5L), synchronized(reads) { reads.toList() })
    }

    /** Review finding: the ids are the intent's data; extras (which a mutable intent's fill-in could add) are not read. */
    @Test
    fun anActionTakesItsRoomFromItsDataNotItsExtras() {
        val forged = Intent(context, ChatActionReceiver::class.java).setAction(ChatActionReceiver.READ)
            .putExtra("account", A).putExtra("chatRoomId", "100").putExtra("eventSeq", 5L)
        context.sendBroadcast(forged)
        Thread.sleep(500)
        assertTrue(synchronized(reads) { reads.isEmpty() })
    }

    @Test
    fun aReplyNotQueuedSaysSoAndKeepsItsText() {
        ChatActionReceiver.outbox = object : ChatActionReceiver.Outbox {
            override fun reply(context: Context, account: String, room: String, text: String): String? = "not signed in"
            override fun read(context: Context, account: String, room: String, eventSeq: Long): String? = "not signed in"
        }
        ChatNotifications.show(context, payload())
        val intent = actionIntent(ChatActionReceiver.REPLY)
        RemoteInput.addResultsToIntent(arrayOf(RemoteInput.Builder(ChatActionReceiver.REPLY_TEXT).build()), intent,
            Bundle().apply { putCharSequence(ChatActionReceiver.REPLY_TEXT, "Kept") })
        // the notification service sheds a package's updates over about 5 a second (the tests before posted many)
        Thread.sleep(1_500)
        // a newer message of the room came while the reply was being queued: its notification is not posted over
        ChatNotifications.show(context, payload().put("eventSeq", 6).put("snippet", "Newer"))
        waitFor { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() == "Newer" }
        val postedBefore = ChatNotifications.postedAtOf(TAG_A)
        Thread.sleep(50)
        context.sendBroadcast(intent)
        val failedTag = ChatRules.otherTag(A, "reply-failed-100")
        waitFor { shownNow(failedTag) != null }
        // the room's notification posted again (Android spins the reply until then), with its newer message
        waitFor { (ChatNotifications.postedAtOf(TAG_A) ?: 0L) > (postedBefore ?: 0L) }
        assertTrue("the room's notification posted again", (ChatNotifications.postedAtOf(TAG_A) ?: 0L) > (postedBefore ?: 0L))
        val failed = shownNow(failedTag)!!.notification
        assertEquals("Kept", failed.extras.getCharSequence("android.text").toString())
        assertTrue(failed.extras.getCharSequence("android.title").toString().contains("not sent"))
        assertEquals("the room keeps its newer message", "Newer", shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString())
        // a read of the room takes the failure's notice; and a sign-out would too
        ChatNotifications.clear(context, A, "100", 4)
        assertNull("the room read: the notice goes", gone(failedTag))
        ChatNotifications.forgetAccount(context, A)
        assertNull(gone(failedTag))
    }

    /**
     * A reply from the notification of 5 while 6 came: the read is up to 5, so 6's notification stays, and it is posted
     * again (Android spins the reply until it is).
     */
    @Test
    fun aReplyKeepsANewerMessageAndPostsItAgain() {
        val text = { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        ChatNotifications.show(context, payload())
        shown(TAG_A)
        ChatNotifications.show(context, payload().put("eventSeq", 6).put("snippet", "Six"))
        waitFor { text() == "Six" }
        val postedBefore = ChatNotifications.postedAtOf(TAG_A)
        Thread.sleep(50)
        val intent = actionIntent(ChatActionReceiver.REPLY)
        RemoteInput.addResultsToIntent(arrayOf(RemoteInput.Builder(ChatActionReceiver.REPLY_TEXT).build()), intent,
            Bundle().apply { putCharSequence(ChatActionReceiver.REPLY_TEXT, "Yes") })
        context.sendBroadcast(intent)
        waitFor { synchronized(replies) { replies.isNotEmpty() } }
        waitFor { (ChatNotifications.postedAtOf(TAG_A) ?: 0L) > (postedBefore ?: 0L) }
        assertTrue("posted again", (ChatNotifications.postedAtOf(TAG_A) ?: 0L) > (postedBefore ?: 0L))
        assertEquals("with the newer message", "Six", text())
    }

    /** Mark read on 5 while 6 came: the read is up to 5, so 6's notification stays; a read not queued clears nothing. */
    @Test
    fun markReadKeepsANewerMessageThatCameMeanwhile() {
        val text = { shownNow(TAG_A)?.notification?.extras?.getCharSequence("android.text")?.toString() }
        ChatNotifications.show(context, payload())
        shown(TAG_A)
        ChatNotifications.show(context, payload().put("eventSeq", 6).put("snippet", "Six"))
        waitFor { text() == "Six" }
        context.sendBroadcast(actionIntent(ChatActionReceiver.READ))
        waitFor { synchronized(reads) { reads.isNotEmpty() } }
        Thread.sleep(800)
        assertEquals("6 came after the message marked read", "Six", text())
        ChatActionReceiver.outbox = object : ChatActionReceiver.Outbox {
            override fun reply(context: Context, account: String, room: String, text: String): String? = "not signed in"
            override fun read(context: Context, account: String, room: String, eventSeq: Long): String? = "not signed in"
        }
        context.sendBroadcast(Intent(context, ChatActionReceiver::class.java).setAction(ChatActionReceiver.READ)
            .setData(ChatActionReceiver.actionUri(A, "100", 6L)))
        val notice = ChatRules.otherTag(A, "read-failed-100")
        waitFor { shownNow(notice) != null }
        assertNotNull("a read not queued says so", shownNow(notice))
        assertEquals("a read not queued: the notification stays", "Six", text())
    }

    /** A page's read up to 8 (`clearRoom` with the seq) while the phone shows 12: 12 stays; up to 12, it goes. */
    @Test
    fun aPagesReadUpToAnOlderMessageKeepsTheNewerOne() {
        ChatNotifications.show(context, payload().put("eventSeq", 12).put("snippet", "Twelve"))
        shown(TAG_A)
        ChatNotifications.clearRoom(context, A, "100", 8, 12)
        Thread.sleep(800)
        assertNotNull("read up to 8: 12 stays", shownNow(TAG_A))
        ChatNotifications.clearRoom(context, A, "100", 12, 12)
        assertNull("read up to 12: it goes", gone(TAG_A))
    }

    /**
     * Six rooms at once: at most four are posted in one post (ChatRules.POSTS_PER_BATCH), the rest carried to the next,
     * and every room shows (the walk's notify-rooms-debug counts Android's "Shedding" for the same burst).
     */
    @Test
    fun aBurstOfRoomsShowsEveryRoomThoughPostedFourAtATime() {
        val rooms = (101..106).map { it.toString() }
        Thread.sleep(500)
        for ((i, room) in rooms.withIndex()) ChatNotifications.show(context, payload().put("chatRoomId", room).put("eventSeq", 10 + i))
        waitFor { rooms.all { shownNow(ChatRules.tag(A, it)) != null } }
        assertTrue("the rooms carried to the next post show too", rooms.all { shownNow(ChatRules.tag(A, it)) != null })
    }

    @Test
    fun aMutedRoomShowsNothingForAnHour() {
        ChatNotifications.mute(context, A, "100")
        ChatNotifications.show(context, payload())
        Thread.sleep(300)
        assertNull(shownNow(TAG_A))
    }

    /** The room the app shows in front shows no notification; another room does. */
    @Test
    fun theRoomInViewShowsNoNotification() {
        ChatNotifications.foreground = true
        ChatNotifications.roomShown(context, A, "100")
        ChatNotifications.show(context, payload())
        ChatNotifications.show(context, payload().put("chatRoomId", "101"))
        assertNotNull(shown(ChatRules.tag(A, "101")))
        assertNull(shownNow(TAG_A))
    }

    /**
     * Review findings: a sealed push that opens with no account's keys here is dropped, not shown as a bare "New
     * message"; a sealed ring that does not open shows a missed call rather than nothing.
     */
    @Test
    fun aPushThatDoesNotOpenIsDroppedAndARingOfNoAccountHereToo() {
        Push.onMessage(context, mapOf("kind" to "chat", "pushId" to "100050", "enc" to "bm90IGEgcHVzaA"))
        Push.onMessage(context, mapOf("kind" to "ring", "pushId" to "100050", "enc" to "bm90IGEgcHVzaA"))
        Thread.sleep(1_000)
        // no account here has that push id: no missed call either (one is shown only for a ring of an account here)
        assertNull("a ring of no account here: nothing", shownNow("ring-not-opened"))
        assertNull("a push that does not open: nothing", shownNow("chat-bare"))
    }

    /** Review finding: clearing one of two rooms of an account leaves the other, and its summary, showing. */
    @Test
    fun clearingOneOfTwoRoomsLeavesTheOther() {
        ChatNotifications.show(context, payload())
        Thread.sleep(400)
        ChatNotifications.show(context, payload().put("chatRoomId", "101"))
        val other = ChatRules.tag(A, "101")
        assertNotNull(shown(TAG_A))
        assertNotNull(shown(other))
        waitFor { shownNow(ChatRules.summaryTag(A)) != null }
        ChatNotifications.clear(context, A, "100")
        assertNull(gone(TAG_A))
        Thread.sleep(500)
        assertNotNull("the other room stays", shownNow(other))
        // Mark all read on the phone: every room of the account goes
        ChatNotifications.clearRoom(context, A, "*", 0, 0)
        assertNull(gone(other))
        assertNull(gone(ChatRules.summaryTag(A)))
    }

    /**
     * SEC-CLI-100: an account's sign-out (`MobileHost::account_signed_out`, every sign-out) takes its room notifications,
     * its other ones (a reminder) and its rooms' conversation shortcuts off the phone, and a room of it the shell showed
     * hides its pushes no more; another account's notification and shortcut stay.
     */
    @Test
    fun aSignOutRemovesTheAccountsNotificationsAndShortcutsAndKeepsAnothers() {
        ChatNotifications.show(context, payload())
        ChatNotifications.show(context, payload(account = B))
        val reminder = JSONObject().put("kind", "notification").put("account", A).put("title", "Reminder: Ann in Team")
            .put("tag", "chat-reminder-1")
        ChatNotifications.show(context, reminder)
        assertNotNull(shown(TAG_A))
        assertNotNull(shown(TAG_B))
        assertNotNull(shown(ChatRules.otherTag(A, "chat-reminder-1")))
        waitFor { shortcutIds().containsAll(listOf(SHORTCUT_A, SHORTCUT_B)) }
        assertTrue("A's room has its shortcut", shortcutIds().contains(SHORTCUT_A))
        ChatNotifications.foreground = true
        ChatNotifications.roomShown(context, A, "101")

        ChatNotifications.forgetAccount(context, A)
        assertNull("A's room notification goes", gone(TAG_A))
        assertNull("A's reminder goes", gone(ChatRules.otherTag(A, "chat-reminder-1")))
        assertNotNull("B's stays", shownNow(TAG_B))
        waitFor { !shortcutIds().contains(SHORTCUT_A) }
        assertTrue("A's shortcut goes", !shortcutIds().contains(SHORTCUT_A))
        assertTrue("B's stays", shortcutIds().contains(SHORTCUT_B))
        // the notification service sheds a package's updates over about 5 a second
        Thread.sleep(1_500)
        ChatNotifications.show(context, payload().put("chatRoomId", "101"))
        assertNotNull("the room A's shell showed hides its pushes no more", shown(ChatRules.tag(A, "101")))
        ShortcutManagerCompat.removeLongLivedShortcuts(context, listOf(SHORTCUT_A, SHORTCUT_B, ChatRules.shortcutId(A, "101")))
    }

    /** The conversation shortcuts the app has, dynamic or kept by Android for a notification. */
    private fun shortcutIds(): List<String> = ShortcutManagerCompat.getShortcuts(
        context, ShortcutManagerCompat.FLAG_MATCH_DYNAMIC or ShortcutManagerCompat.FLAG_MATCH_CACHED
    ).map { it.id }

    /**
     * Review finding (HIGH): the connector's receiver opens with its own key manager, which has no keys of the account,
     * so a message comes still sealed; the app opens it with the account's keys and shows it. One the connector says it
     * opened (sealed to the connector's own keys) or that does not open is dropped.
     */
    @Test
    fun aUnifiedPushMessageIsOpenedWithTheAccountsKeys() {
        val sealed = "sealed".toByteArray()
        val plain = payload().apply { remove("account") }.toString().toByteArray()
        val opener: (ByteArray) -> ByteArray? = { bytes -> if (bytes.contentEquals(sealed)) plain else null }
        UnifiedPushService.handle(context, org.unifiedpush.android.connector.data.PushMessage(sealed, false), A, opener)
        assertNotNull("a sealed message opened with the account's keys shows", shown(TAG_A))
        manager().cancelAll()
        Thread.sleep(1_500)
        UnifiedPushService.handle(context, org.unifiedpush.android.connector.data.PushMessage(plain, true), A, opener)
        UnifiedPushService.handle(context, org.unifiedpush.android.connector.data.PushMessage("other".toByteArray(), false), A, opener)
        Thread.sleep(800)
        assertNull("opened by the connector's own keys, or not opening: nothing", shownNow(TAG_A))
    }

    private companion object {
        /** Real account ids: a host with dots, a `-` and a hex digest. */
        const val A = "chat.example.com-0123456789ab"
        const val B = "chat.example.org-ba9876543210"
        val TAG_A = ChatRules.tag(A, "100")
        val TAG_B = ChatRules.tag(B, "100")
        val SHORTCUT_A = ChatRules.shortcutId(A, "100")
        val SHORTCUT_B = ChatRules.shortcutId(B, "100")
    }
}
