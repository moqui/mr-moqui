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

    @Test
    fun aRoomsPushOlderThanItsNewestIsOldOnlyForAWhile() {
        val at = 1_000_000L
        assertTrue(ChatRules.olderThanNewest(30, at, 28, at + 500))
        assertFalse("the same message (its face, shown again)", ChatRules.olderThanNewest(30, at, 30, at))
        assertFalse(ChatRules.olderThanNewest(30, at, 31, at))
        assertFalse("none taken", ChatRules.olderThanNewest(null, 0, 28, at))
        assertFalse("a push with no seq", ChatRules.olderThanNewest(30, at, 0, at))
        // a seq kept from before (the server's data loaded again, its seqs from lower) hides nothing past the window
        assertFalse(ChatRules.olderThanNewest(5_000, at, 3, at + ChatRules.ORDER_WINDOW_MS))
        assertTrue("posts stay under Android's five a second", ChatRules.POST_DELAY_MS >= 250)
    }
}
