// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The chat notification's rules (plans/archive/Comms-Messaging.md §7.4): channels, tags, links, mutes. */
class ChatRulesTest {
    @Test
    fun aPushGoesToTheChannelOfItsKind() {
        assertEquals(ChatRules.MESSAGES, ChatRules.channel("message", false, null, false))
        assertEquals(ChatRules.MENTIONS, ChatRules.channel("message", true, null, false))
        assertEquals(ChatRules.MISSED, ChatRules.channel("message", true, "missed", false))
        assertEquals(ChatRules.MISSED, ChatRules.channel("message", false, "voicemail", false))
        assertEquals(ChatRules.TEXTS, ChatRules.channel("message", false, null, true))
        assertEquals(ChatRules.MESSAGES, ChatRules.channel("test", false, null, false))
        assertEquals(ChatRules.OTHER, ChatRules.channel("notification", false, null, false))
    }

    /** Review findings: a real account id has dots; a room's tag is per account, so another server's room 100 is another. */
    @Test
    fun aRoomsTagIsPerAccountAndARealAccountIdIsOne() {
        val a = "chat.example.com-0123456789ab"
        val b = "chat.example.org-ba9876543210"
        assertEquals("chat-$a/100", ChatRules.tag(a, "100"))
        assertTrue(ChatRules.tag(a, "100") != ChatRules.tag(b, "100"))
        assertEquals("chat-summary-$a", ChatRules.summaryTag(a))
        assertEquals(a, ChatRules.accountId(" $a "))
        assertNull(ChatRules.accountId("a..b"))
        assertNull(ChatRules.accountId(".a"))
        assertNull(ChatRules.accountId("a/b"))
        assertEquals("100", ChatRules.plainId("100"))
        assertNull(ChatRules.plainId("../x"))
        assertNull("a room id has no dots", ChatRules.plainId(a))
    }

    /** SEC-CLI-100: an account's other notifications and its rooms' shortcuts are named by it, so its sign-out finds them. */
    @Test
    fun anAccountsOtherNotificationsAndShortcutsAreNamedByIt() {
        val a = "chat.example.com-0123456789ab"
        val b = "chat.example.org-ba9876543210"
        assertEquals("other-$a/chat-reminder-1", ChatRules.otherTag(a, "chat-reminder-1"))
        assertTrue(ChatRules.otherTag(a, "x") != ChatRules.otherTag(b, "x"))
        assertTrue(ChatRules.otherTag(a, "x").startsWith(ChatRules.otherTag(a, "")))
        assertEquals("chat-$a-100", ChatRules.shortcutId(a, "100"))
        assertTrue(ChatRules.shortcutId(a, "100").startsWith(ChatRules.shortcutId(a, "")))
        assertFalse(ChatRules.shortcutId(b, "100").startsWith(ChatRules.shortcutId(a, "")))
    }

    @Test
    fun aMuteEndsAfterItsHour() {
        assertTrue(ChatRules.muted(1_000 + ChatRules.MUTE_MS, 1_000))
        assertFalse(ChatRules.muted(1_000, 1_000))
        assertFalse(ChatRules.muted(0, 1_000))
        assertNull(ChatRules.snippet("  "))
        assertEquals("Hi", ChatRules.snippet(" Hi "))
    }

    /** MG2 (row 5): a reminder opens the room it names at its message, never the server's web link; else the app. */
    @Test
    fun aReminderOpensTheRoomItNames() {
        assertEquals("100", ChatRules.notificationRoom("100"))
        assertNull("no room: the app", ChatRules.notificationRoom(null))
        assertNull("JSON's null", ChatRules.notificationRoom("null"))
        assertNull(ChatRules.notificationRoom(""))
        assertNull("a link is no room", ChatRules.notificationRoom("/qapps/BasicComms/Chat?chatRoomId=100"))
        assertNull(ChatRules.text("null"))
        assertEquals("Hi", ChatRules.text("Hi"))
    }

    /** MG2 (row 7): the initials and their color are the web's (moqui.avatar), so a person looks the same everywhere. */
    @Test
    fun theInitialsAndTheirColorAreTheWebs() {
        assertEquals("AL", ChatRules.initials("Ada Lovelace"))
        assertEquals("AL", ChatRules.initials("  ada  byron   lovelace "))
        assertEquals("AL", ChatRules.initials("ada.lovelace@example.com"))
        assertEquals("G", ChatRules.initials("Gina"))
        assertEquals("ÉZ", ChatRules.initials("(émile) zola"))
        assertEquals("", ChatRules.initials(" "))
        assertEquals("", ChatRules.initials(null))
        // the web's index for these names (the hash `hash * 31 + code point`, 32 bits, over ten colors)
        assertEquals(ChatRules.AVATAR_COLORS[3], ChatRules.avatarColor("Ada Lovelace"))
        assertEquals(ChatRules.AVATAR_COLORS[3], ChatRules.avatarColor("Gina"))
        assertEquals(ChatRules.AVATAR_COLORS[2], ChatRules.avatarColor("😀x"))
    }

    /** MG2 (row 7): an avatar is fetched over https from a public host name only, and kept by a digest of its link. */
    @Test
    fun anAvatarIsFetchedOverHttpsFromAPublicHostOnly() {
        val ok = "https://i.example.com/gina.jpeg?size=128"
        assertEquals(ok, ChatRules.avatarUrl(ok))
        assertEquals("https://i.example.com:443/a.png", ChatRules.avatarUrl("https://i.example.com:443/a.png"))
        for (refused in listOf(
            "http://i.example.com/a.png", "https://user:pw@i.example.com/a.png", "https://i.example.com:8443/a.png",
            "https://localhost/a.png", "https://printer.local/a.png", "https://192.168.1.10/a.png", "https://[::1]/a.png",
            "https://intranet/a.png", "mxc://example.org/abc", "null", "", "https://i.example.com/" + "a".repeat(600),
        )) {
            assertNull(refused, ChatRules.avatarUrl(refused))
        }
        assertNull(ChatRules.avatarUrl(null))
        val key = ChatRules.avatarKey(ok)
        assertTrue(Regex("^[0-9a-f]{64}$").matches(key))
        assertTrue(key != ChatRules.avatarKey("https://i.example.com/other.jpeg"))
        assertTrue(ChatRules.avatarFresh(1_000, 1_000 + ChatRules.AVATAR_FRESH_MS - 1))
        assertFalse(ChatRules.avatarFresh(1_000, 1_000 + ChatRules.AVATAR_FRESH_MS))
        assertFalse("never fetched", ChatRules.avatarFresh(0, 1_000))
        assertFalse("a clock gone back", ChatRules.avatarFresh(5_000, 1_000))
    }

    /** MG2 (row 7): a sender with a user id is one person under any name; an outside sender is known by the name. */
    @Test
    fun aSendersPersonKeyIsTheirUserIdWhereThePushNamesOne() {
        val a = "chat.example.com-0123456789ab"
        assertEquals("$a:user:alice", ChatRules.personKey(a, "alice", "Alice"))
        assertEquals("$a:Gina", ChatRules.personKey(a, null, "Gina"))
        assertEquals("$a:Gina", ChatRules.personKey(a, "null", "Gina"))
    }

    private class Clock(var now: Long = 1_000_000L) {
        fun order(keep: Int = 500) = ChatRules.RoomOrder({ now }, keep)
    }

    private val none: () -> Pair<Long, Long>? = { null }
    private val showing = { true }
    private val gone = { false }

    @Test
    fun anEarlierMessageNeverReplacesTheShownNewerOne() {
        val clock = Clock()
        val order = clock.order()
        assertTrue(order.take("r", 30, none, showing))
        // straight after (the newest in memory, not Android's lagging list) and long after, while it shows
        assertFalse(order.take("r", 28, none, showing))
        clock.now += 10 * 60_000
        assertFalse("a push delayed for minutes, the newer one still shown", order.take("r", 28, none, showing))
        assertTrue("the same message (shown again)", order.take("r", 30, none, showing))
        assertTrue(order.take("r", 31, none, showing))
        assertTrue("another room is its own", order.take("other", 5, none, showing))
    }

    @Test
    fun notShownAnEarlierMessageIsDroppedOnlyWhileTheListMayLag() {
        val clock = Clock()
        val order = clock.order()
        assertTrue(order.take("r", 5_000, none, gone))
        assertFalse("in the window Android's list may not show it yet", order.take("r", 3, none, gone))
        clock.now += ChatRules.ORDER_WINDOW_MS
        assertFalse("shown: still dropped", order.take("r", 3, none, showing))
        assertTrue("dismissed: a server whose seqs started again shows", order.take("r", 3, none, gone))
        assertTrue(order.take("r", 4, none, showing))
    }

    @Test
    fun aReadRoomShowsNoMessageAtOrBelowWhereItWasReadAndANewerOneStays() {
        val clock = Clock()
        val order = clock.order()
        assertTrue(order.take("r", 40, none, showing))
        assertTrue(order.take("r", 41, none, showing))
        // read up to 41 on the desktop (the server's clear), or by Mark read on 41: the notification goes
        assertTrue(order.read("r", 41) { 41L })
        assertFalse("40's late push: read already", order.take("r", 40, none, gone))
        clock.now += 10 * ChatRules.ORDER_WINDOW_MS
        assertFalse("long after, the notification gone: still read", order.take("r", 40, none, gone))
        assertTrue("42 came after the read: it shows", order.take("r", 42, none, gone))
        // 43 opened just before a Mark read of 42: the read keeps it
        assertTrue(order.take("r", 43, none, showing))
        assertFalse("the newer message stays", order.read("r", 42) { 43L })
        assertEquals(42L, order.readUpTo("r"))
        assertTrue(order.take("r", 43, none, showing))
    }

    @Test
    fun aReadGoesByWhatTheNotificationShowsAndAFreshProcessReadsIt() {
        val order = Clock().order()
        // a process started for the read: nothing taken, the notification shows 12 (its extras)
        assertFalse("read up to 8 while 12 shows: it stays", order.read("r", 8) { 12L })
        assertFalse("12 is the room's newest now: 11 does not show", order.take("r", 11, none, showing))
        assertTrue("read up to 12: it goes", order.read("r", 12) { 12L })
        // 13 taken but not posted yet, 12 shows: a read up to 12 cancels 12, and 13 (above the floor) is still posted
        assertTrue(order.take("r", 13, none, showing))
        assertTrue(order.read("r", 12) { 12L })
        assertEquals(12L, order.readUpTo("r"))
        assertTrue("nothing shows: goes", order.read("r", 12) { null })
    }

    @Test
    fun aReadWithNoSeqIsUpToTheRoomsNewest() {
        val order = Clock().order()
        assertTrue("nothing taken: goes", order.read("empty", null))
        order.take("r", 30, none, showing)
        assertTrue("the room shown in the app: up to 30", order.read("r", null) { 30L })
        assertFalse(order.take("r", 29, none, gone))
        assertTrue(order.take("r", 31, none, gone))
        assertTrue("a read never lowers the floor", order.read("r", 10).let { order.readUpTo("r") == 30L })
    }

    @Test
    fun aPagesReadIsHeldToTheNewestMessageTheAppKnows() {
        val order = Clock().order()
        assertTrue(order.take("r", 30, none, showing))
        order.read("r", 32, known = 32) { 30L }
        assertEquals("the app has up to 32 in its store", 32L, order.readUpTo("r"))
        order.read("r", 90, known = 32) { null }
        assertEquals(32L, order.readUpTo("r"))
        assertTrue("the next message shows", order.take("r", 33, none, gone))
        order.read("r", 33, known = 0) { 33L }
        assertEquals("no store: the newest pushed here", 33L, order.readUpTo("r"))
        order.read("other", 5, known = 0) { null }
        assertEquals("nothing known of the room", 0L, order.readUpTo("other"))
    }

    @Test
    fun aPushWithNoSeqShowsAndChangesNothing() {
        val order = Clock().order()
        assertTrue(order.take("r", 30, none, showing))
        assertTrue(order.take("r", 0, none, showing))
        assertFalse("the newest is still 30", order.take("r", 29, none, showing))
    }

    @Test
    fun theNotificationShownOrdersAProcessThatTookNone() {
        val clock = Clock()
        val order = clock.order()
        var asked = 0
        val shown: () -> Pair<Long, Long>? = { asked++; Pair(30L, clock.now - 1_000) }
        assertFalse(order.take("r", 28, shown, showing))
        assertTrue(order.take("r", 31, shown, showing))
        assertEquals("read once, then kept", 1, asked)
    }

    @Test
    fun aSignOutGatesWhatWasReceivedBeforeItAndForgetsTheAccountsRooms() {
        val order = Clock().order()
        order.take("chat-a/1", 30, none, showing)
        order.read("chat-a/1", 30)
        order.take("chat-b/1", 30, none, showing)
        val received = order.now()
        assertFalse(order.signedOutSince("a", received))
        order.signedOut("chat-a/", "a")
        assertTrue("received before the sign-out: not shown", order.signedOutSince("a", received))
        assertFalse("another account", order.signedOutSince("b", received))
        assertFalse("received after it", order.signedOutSince("a", order.now()))
        assertTrue("its rooms forgotten (signed in again)", order.take("chat-a/1", 12, none, showing))
        assertFalse("another account's room is kept", order.take("chat-b/1", 12, none, showing))
    }

    @Test
    fun onlyTheRoomsKeptAreRememberedAndWhereTheyWereRead() {
        val order = Clock().order(keep = 2)
        order.take("r1", 30, none, showing)
        order.read("r1", 30)
        order.take("r2", 30, none, showing)
        order.take("r3", 30, none, showing)
        assertEquals("the oldest room went, how far it was read too", 0L, order.readUpTo("r1"))
        assertTrue("and its newest", order.take("r1", 12, none, showing))
        // a fresh process's read keeps what shows as the room's newest, and lets the oldest go as a push does
        val fresh = Clock().order(keep = 1)
        fresh.take("old", 30, none, showing)
        fresh.read("new", 5) { 7L }
        assertTrue("the oldest room let go", fresh.take("old", 12, none, showing))
    }

    @Test
    fun aPostWithNoneForAMomentGoesAtOnceTheNextWaits() {
        val clock = Clock()
        val order = clock.order()
        assertEquals(0L, order.postDelay())
        order.posted()
        assertEquals(ChatRules.POST_DELAY_MS, order.postDelay())
        clock.now += 150
        assertEquals(ChatRules.POST_DELAY_MS - 150, order.postDelay())
        clock.now += ChatRules.POST_DELAY_MS
        assertEquals(0L, order.postDelay())
        assertTrue("posts stay under Android's five a second", ChatRules.POST_DELAY_MS >= 250 && ChatRules.POSTS_PER_BATCH <= 4)
    }

    @Test
    fun theSummaryCountsTheRoomsShownAndJustPostedAndPostsAChangeOrAGoneOne() {
        val order = Clock().order()
        var asked = 0
        val shown = { asked++; true }
        // Android's list lags: the room just posted is not in it yet
        assertEquals(2, order.summaryCount("a", listOf("chat-a/1"), listOf("chat-a/2"), shown))
        assertEquals("a new count asks nothing", 0, asked)
        assertNull("the same count, shown: not posted again", order.summaryCount("a", listOf("chat-a/1", "chat-a/2"), listOf("chat-a/2"), shown))
        assertEquals("the same count, swiped or tapped away: posted again", 2,
            order.summaryCount("a", listOf("chat-a/1", "chat-a/2"), listOf("chat-a/2"), { false }))
        assertEquals(3, order.summaryCount("a", listOf("chat-a/1", "chat-a/2"), listOf("chat-a/3"), shown))
        order.summaryGone("a")
        assertEquals(3, order.summaryCount("a", listOf("chat-a/1", "chat-a/2", "chat-a/3"), emptyList(), shown))
    }
}
