// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The live location service's rules (plans/archive/Location-Sharing.md §3.4, LL3): the interval, the stop rules, the start. */
class LocationRulesTest {
    @Test
    fun encryptedQueuesSurviveRestartWithOnlyPermittedUnacknowledgedPoints() {
        val dir = java.nio.file.Files.createTempDirectory("location-rules").toFile()
        val key = javax.crypto.KeyGenerator.getInstance("AES").generateKey()
        var now = 100_000L
        fun restart() = LocationQueue.Store(dir, { key }, clock = { now })
        try {
            val offline = restart()
            for (time in listOf(10L, 20L, 15L, 30L)) {
                val fix = LocationQueue.Kept(time, "synthetic-position-$time")
                offline.add("a/trail", fix, true)
                offline.add("a/latest", fix, false)
            }
            assertTrue(dir.listFiles()!!.none { it.readText().contains("synthetic-position") })
            val connected = restart()
            assertEquals(listOf(30L), connected.peek("a/latest", 500, false).map { it.time })
            assertEquals(listOf(10L, 20L), connected.peek("a/trail", 2, true).map { it.time })
            connected.taken("a/trail", 20)
            assertEquals(listOf(30L), restart().peek("a/trail", 500, true).map { it.time })
            restart().drop("a/latest")
            assertTrue(restart().peek("a/latest", 500, false).isEmpty())
            now += LocationRules.QUEUE_KEEP_MS
            assertTrue(restart().peek("a/trail", 500, true).isEmpty())
            assertTrue(dir.listFiles()!!.isEmpty())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun aNativeHoldIsShortSingleUseAndOnlyForTheConfirmedShare() {
        val scope = LocationRules.Scope("me", "id", "Sam", 1, true, false, false, 300_000L)
        val grants = LocationRules.Consent()
        for (other in listOf(scope.copy(id = "x"), scope.copy(account = "other"), scope.copy(audience = "Pat"),
            scope.copy(version = 2), scope.copy(approximate = false), scope.copy(trail = true),
            scope.copy(ongoing = true), scope.copy(thru = 400_000L))) {
            grants.hold(scope, Long.MAX_VALUE, 0)
            assertFalse(grants.take(other, 1))
        }
        grants.hold(scope, Long.MAX_VALUE, 0)
        assertFalse(grants.take(scope, 60_000))
        grants.hold(scope, 100, 0)
        assertTrue(grants.take(scope, 1))
        assertFalse(grants.take(scope, 2))
        grants.hold(scope, 100, 0)
        grants.revoke("me")
        assertFalse(grants.take(scope, 1))
        assertEquals("keep", LocationRules.stopOutcome("retry", Long.MAX_VALUE, 500_000))
    }

    @Test
    fun filtersCannotChangeTimeOrKeepInvalidPositionsAndApproximationHidesMovementWithinACell() {
        assertTrue(LocationRules.validFix(0.0, 0.0, 100.0, 100, 101))
        assertFalse(LocationRules.validFix(0.0, 0.0, 101.0, 100, 101))
        assertFalse(LocationRules.validFix(Double.NaN, 0.0, 100.0, 100, 101))
        assertFalse(LocationRules.validFix(0.0, 181.0, 100.0, 100, 101))
        assertFalse(LocationRules.validFix(0.0, 0.0, 101000.0, 101000, 1))
        assertEquals(LocationRules.cell(0.001, 0.001), LocationRules.cell(0.009, 0.009))
        assertEquals(0.0, LocationRules.cell(90.0, 173.0).second, 0.0)
    }

    @Test
    fun aFixFilterKeepsWhatItAnswersAndAFailingOrMissingFilterKeepsNothing() {
        val fix = "{\"latitude\":1.0}"
        assertEquals(fix, LocationRules.filtered(false, null, fix))
        assertEquals("{\"latitude\":2.0}", LocationRules.filtered(true, { "{\"latitude\":2.0}" }, fix))
        assertNull(LocationRules.filtered(true, { null }, fix))
        assertNull(LocationRules.filtered(true, { throw IllegalStateException("broken") }, fix))
        assertNull(LocationRules.filtered(true, null, fix))
    }

    @Test
    fun anExactShareIsAskedEveryFewSecondsMovingAndLessOftenStill() {
        assertEquals(LocationRules.MOVING_MS, LocationRules.intervalMs(false, 5_000L, true))
        assertEquals(LocationRules.STILL_MS, LocationRules.intervalMs(false, 5_000L, false))
        // never under the share's own interval (a server whose min-interval-seconds is longer)
        assertEquals(20_000L, LocationRules.intervalMs(false, 20_000L, true))
        assertEquals(400_000L, LocationRules.intervalMs(false, 400_000L, false))
    }

    @Test
    fun anApproximateShareIsAskedAtItsOwnInterval() {
        assertEquals(60_000L, LocationRules.intervalMs(true, 60_000L, true))
        assertEquals(60_000L, LocationRules.intervalMs(true, 60_000L, false))
        // the shortest of the shares sent: an exact one with an approximate one
        assertEquals(LocationRules.MOVING_MS, LocationRules.serviceIntervalMs(listOf(true to 60_000L, false to 5_000L), true))
        assertEquals(60_000L, LocationRules.serviceIntervalMs(listOf(true to 60_000L, false to 5_000L), false))
        assertEquals(LocationRules.STILL_MS, LocationRules.serviceIntervalMs(emptyList(), true))
    }

    @Test
    fun movingIsBySpeedElseByDistance() {
        assertTrue(LocationRules.moving(1.4, null))
        assertFalse(LocationRules.moving(0.2, 100.0))
        assertTrue(LocationRules.moving(null, 40.0))
        assertFalse(LocationRules.moving(null, 3.0))
        // the first fix: moving until told otherwise
        assertTrue(LocationRules.moving(null, null))
        val metres = LocationRules.metres(40.0, -111.0, 40.001, -111.0)
        assertTrue("about 111 m: $metres", metres > 110 && metres < 112)
    }

    @Test
    fun aShareStopsAtItsEndOnA410OrA404WhenAnotherDeviceSendsItAtASignOutAndWithoutThePermission() {
        val thru = 1_000_000L
        assertNull(LocationRules.stopReason(thru, thru - 1, true, true, "sent", null))
        assertNull(LocationRules.stopReason(thru, thru - 1, true, true, "waiting", null))
        assertNull(LocationRules.stopReason(thru, thru - 1, true, true, "dropped", null))
        assertEquals("ended", LocationRules.stopReason(thru, thru, true, true, null, null))
        assertEquals("permission", LocationRules.stopReason(thru, 0, false, true, null, null))
        assertEquals("signedOut", LocationRules.stopReason(thru, 0, true, false, null, null))
        assertEquals("ended", LocationRules.stopReason(thru, 0, true, true, "stopped", "ended"))
        assertEquals("notFound", LocationRules.stopReason(thru, 0, true, true, "stopped", "notFound"))
        assertEquals("otherDevice", LocationRules.stopReason(thru, 0, true, true, "stopped", "otherDevice"))
        assertEquals("signedOut", LocationRules.stopReason(thru, 0, true, true, "stopped", "signedOut"))
    }

    @Test
    fun aKeptShareStopsOnceThePermissionIsGoneAndIsElseLeftAsItIs() {
        assertEquals("stop", LocationRules.keptCheck(1, false))
        assertEquals("stop", LocationRules.keptCheck(3, false))
        assertEquals("keep", LocationRules.keptCheck(1, true))
        // with none kept there is nothing to look at again, whatever is permitted
        assertEquals("end", LocationRules.keptCheck(0, true))
        assertEquals("end", LocationRules.keptCheck(0, false))
    }

    @Test
    fun theServiceStartsOnlyFromTheAppInFrontWithThePermissionAndItsNotification() {
        assertTrue(LocationRules.mayStart(true, true, true))
        assertFalse(LocationRules.mayStart(false, true, true))
        assertFalse(LocationRules.mayStart(true, false, true))
        assertFalse(LocationRules.mayStart(true, true, false))
    }

    @Test
    fun theProviderIsThePlatformsWithNoPlayServices() {
        assertEquals("fused", LocationRules.provider(true, true, true, true, true))
        assertEquals("gps", LocationRules.provider(true, true, false, true, true))
        assertEquals("network", LocationRules.provider(false, true, false, true, true))
        assertEquals("gps", LocationRules.provider(false, true, false, true, false))
        assertNull(LocationRules.provider(true, true, false, false, false))
    }

    @Test
    fun theNotificationSaysWithWhomAndUntilWhen() {
        assertEquals("Sharing your location with Sam and 2 others until 15:30",
            LocationRules.notificationText(listOf("Sam and 2 others"), "15:30"))
        assertEquals("Sharing your location with Sam and 1 more share until 18:00",
            LocationRules.notificationText(listOf("Sam", "Pat"), "18:00"))
        assertEquals("Sharing your location with the people you chose until 9:05",
            LocationRules.notificationText(listOf(""), "9:05"))
        assertEquals("the names as the confirmation shows them", "Sharing your location with Sam (sam) until 9:05",
            LocationRules.notificationText(listOf("Sam\u202E (sam)\u200B"), "9:05"))
    }

    @Test
    fun anApproximateShareAsksForApproximateAloneAndAnExactOneForPreciseOnce() {
        assertEquals(listOf("coarse"), LocationRules.permissionsToAsk(false, false, false, false))
        assertEquals(emptyList<String>(), LocationRules.permissionsToAsk(false, false, true, false))
        assertEquals(listOf("fine", "coarse"), LocationRules.permissionsToAsk(true, false, false, false))
        // approximate given already: precise asked once, then not again (the person chose)
        assertEquals(listOf("fine", "coarse"), LocationRules.permissionsToAsk(true, false, true, false))
        assertEquals(emptyList<String>(), LocationRules.permissionsToAsk(true, false, true, true))
        assertEquals(listOf("coarse"), LocationRules.permissionsToAsk(true, false, false, true))
        assertEquals(emptyList<String>(), LocationRules.permissionsToAsk(true, true, true, false))
        assertEquals("high", LocationRules.quality(true))
        assertEquals("balanced", LocationRules.quality(false))
        // still: balanced only when the motion sensor can wake the fixes; without it, the share's own accuracy
        assertEquals("balanced", LocationRules.stillQuality(true, true))
        assertEquals("high", LocationRules.stillQuality(true, false))
        assertEquals("balanced", LocationRules.stillQuality(false, false))
    }

    @Test
    fun theNotificationIsPostedAgainOrTheSharesStopWithNotificationsOff() {
        assertEquals("repost", LocationRules.notificationCheck(true))
        assertEquals("stop", LocationRules.notificationCheck(false))
    }

    @Test
    fun oneFixAShareWaitsWhileItsReportIsUnderWay() {
        val queued = HashMap<String, String>()
        LocationRules.queueFix(queued, "a/1", "fix1")
        LocationRules.queueFix(queued, "a/1", "fix2")
        assertEquals(mapOf("a/1" to "fix2"), queued)
        // a flush (no fix) never takes a real fix's place, and waits itself when none does
        LocationRules.queueFix(queued, "a/1", "")
        assertEquals("fix2", queued["a/1"])
        LocationRules.queueFix(queued, "a/2", "")
        assertEquals("", queued["a/2"])
        assertEquals(2, queued.size)
    }

    @Test
    fun aStopIsKeptUntilItsServerSettlesItOrTheShareEnds() {
        val key = LocationRules.stopKey("chat.example.com-0123", "100")
        assertEquals("chat.example.com-0123" to "100", LocationRules.parseStopKey(key))
        assertNull(LocationRules.parseStopKey("no-share/"))
        assertNull(LocationRules.parseStopKey("/100"))
        val thru = 1_000_000L
        // stopped or no such share: settled; no answer: kept until the share's end, which ends it on the server anyway
        assertEquals("settled", LocationRules.stopOutcome("stopped", thru, 0))
        assertEquals("settled", LocationRules.stopOutcome("gone", thru, 0))
        assertEquals("keep", LocationRules.stopOutcome("retry", thru, thru - 1))
        assertEquals("keep", LocationRules.stopOutcome("", thru, thru - 1))
        assertEquals("settled", LocationRules.stopOutcome("retry", thru, thru))
        // signed out here before its end: let go, the person told until when it shows the last position
        assertEquals("unconfirmed", LocationRules.stopOutcome("signedOut", thru, thru - 1))
        assertEquals("settled", LocationRules.stopOutcome("signedOut", thru, thru + 1))
        assertTrue(LocationRules.stopSettled("gone"))
        assertFalse(LocationRules.stopSettled("retry"))
    }

    @Test
    fun aStopIsTriedUntilTheLastEndKnownAndThePersonsOwnStaysTheirs() {
        // the server moved the end on from the one agreed to: with no network the stop is tried until that later end
        assertEquals(2_000, LocationRules.lastEnd(false, 1_000, 2_000))
        assertEquals("keep", LocationRules.stopOutcome("retry", LocationRules.lastEnd(false, 1_000, 2_000), 1_500))
        assertEquals(1_000, LocationRules.lastEnd(false, 1_000, 0))
        assertEquals(Long.MAX_VALUE, LocationRules.lastEnd(true, 1_000, 0))
        val own = LocationRules.Stop(1_000, onlySentHere = true)
        val person = LocationRules.Stop(900, onlySentHere = false)
        assertEquals(own, LocationRules.stopOf(null, own))
        assertEquals(LocationRules.Stop(1_000, onlySentHere = false), LocationRules.stopOf(person, own))
        assertEquals(LocationRules.Stop(1_000, onlySentHere = false), LocationRules.stopOf(own, person))
        assertEquals(own, LocationRules.stopOf(own, own))
    }

    @Test
    fun aPausedShareExtendedElsewhereIsStoppedAndReadPastTheEndKnownHere() {
        val hour = 3_600_000L
        val now = 100 * hour
        assertEquals(now + 1, LocationRules.stopBy(now + 1, now))
        // the end known here has passed: one try with no network is not the last
        val by = LocationRules.stopBy(now - 1, now)
        assertEquals(now + 24 * hour, by)
        assertEquals("keep", LocationRules.stopOutcome("retry", by, now))
        assertEquals("settled", LocationRules.stopOutcome("retry", by, by))
        assertEquals(Long.MAX_VALUE, LocationRules.stopBy(Long.MAX_VALUE, now))
        // kept while its server may still answer, and let go once any later end has passed too
        val end = now - LocationRules.PAUSED_KEEP_MS
        assertTrue(LocationRules.pausedOver("gone", now, now))
        assertFalse(LocationRules.pausedOver("retry", end + 1, now))
        assertTrue(LocationRules.pausedOver("retry", end, now))
        assertFalse("its server answers with a later end", LocationRules.pausedOver("ok", end, now))
    }

    @Test
    fun aStopKeptByAnEarlierAppIsReadAndOneThatCannotBeTakesNoOtherWithIt() {
        val kept = mapOf(
            "a/1" to 1_000L,
            "a/2" to mapOf("thruMs" to 2_000L, "onlySentHere" to true),
            "a/3" to mapOf("thruMs" to 3_000),
            "a/4" to mapOf("onlySentHere" to true),
            "a/5" to "no stop",
            "a/6" to null,
        )
        assertEquals(
            mapOf(
                // the end alone, as the app kept it before: the person's own stop
                "a/1" to LocationRules.Stop(1_000, onlySentHere = false),
                "a/2" to LocationRules.Stop(2_000, onlySentHere = true),
                "a/3" to LocationRules.Stop(3_000, onlySentHere = false),
            ),
            LocationRules.stopsOf(kept)
        )
    }

    @Test
    fun notNowStartsNothingAndTheSendIsThePersons() {
        // the permission question: Not now or a dismissed dialog is no, whatever was given before
        assertFalse(LocationRules.allowed(false, true))
        assertFalse(LocationRules.allowed(true, false))
        assertTrue(LocationRules.allowed(true, true))
        // the app's own question: Send, with the app still in front
        assertTrue(LocationRules.confirmed(true, true))
        assertFalse(LocationRules.confirmed(false, true))
        assertFalse(LocationRules.confirmed(true, false))
        // the server's words on one line, bounded: a name others chose cannot push the end off the dialog
        assertEquals("Sam Smith (sam) and Family (4 members)", LocationRules.confirmWhom(" Sam Smith (sam)\n\tand  Family (4 members) "))
        assertEquals("Sam (sam) and Pat (pat)", LocationRules.confirmWhom("Sam (sam)\u0000and\u202FPat (pat)"))
        assertNull(LocationRules.confirmWhom(" \n "))
        // format characters go: a right-to-left override, an isolate, a zero-width space and joiner
        assertEquals("Sam (sam) and evil (eve)", LocationRules.confirmWhom("Sam (sam) and \u202Eevil\u202C (\u2066eve\u2069\u200B\u200D)"))
        assertNull(LocationRules.confirmWhom("\u200B\u202E"))
        // the tags outside the BMP too (a tag sequence spelling "hi", then its cancel tag)
        assertEquals("Sam (sam)", LocationRules.confirmWhom("Sam (sam)\uDB40\uDC01\uDB40\uDC68\uDB40\uDC69\uDB40\uDC7F"))
        val long = LocationRules.confirmWhom("Sam ".repeat(200))!!
        assertEquals(LocationRules.WHOM_MAX, long.length)
        assertTrue(long.endsWith("…"))
        // cut by code point: an emoji outside the BMP is never split
        val emoji = LocationRules.confirmWhom("\uD83D\uDE00".repeat(500))!!
        assertEquals(LocationRules.WHOM_MAX, emoji.codePointCount(0, emoji.length))
        assertTrue(emoji.dropLast(1).chunked(2).all { it == "\uD83D\uDE00" })
        // a touch through another window, wholly or in part, never presses Send, whatever other flags it has; it waits a
        // second after each focus
        val obscured = android.view.MotionEvent.FLAG_WINDOW_IS_OBSCURED
        val partially = android.view.MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED
        assertTrue(LocationRules.obscured(obscured))
        assertTrue(LocationRules.obscured(partially))
        assertTrue(LocationRules.obscured(partially or 0x100))
        assertFalse(LocationRules.obscured(0))
        assertFalse(LocationRules.obscured(0x100))
        assertTrue(LocationRules.SEND_DELAY_MS >= 1_000L)
        // a paused share read again: confirmed only with its share, let go only when the server says so
        assertEquals("ok", LocationRules.readOutcome("ok", true))
        assertEquals("retry", LocationRules.readOutcome("ok", false))
        assertEquals("gone", LocationRules.readOutcome("gone", false))
        assertEquals("retry", LocationRules.readOutcome("retry", false))
        assertEquals("retry", LocationRules.readOutcome("", false))
    }

    @Test
    fun gpsIsNeverReadWithoutThePrecisePermission() {
        assertEquals("network", LocationRules.provider(false, false, false, true, true))
        assertNull(LocationRules.provider(false, false, false, true, false))
        assertNull(LocationRules.provider(true, false, false, true, false))
        assertEquals("gps", LocationRules.provider(true, true, false, true, false))
        assertEquals("fused", LocationRules.provider(false, false, true, true, false))
    }

    @Test
    fun anEndNotTodayNamesItsDay() {
        val utc = java.util.TimeZone.getTimeZone("UTC")
        // 2026-11-27 (a Friday) 10:00 UTC, and the next day's 09:05
        val now = 1_795_773_600_000L
        val today = now + 5 * 3_600_000L
        val tomorrow = now + 23 * 3_600_000L + 5 * 60_000L
        assertEquals("15:00", LocationRules.untilFallback(today, now, utc))
        val next = LocationRules.untilFallback(tomorrow, now, utc)
        assertTrue(next, next.endsWith("09:05") && next.length > 5)
    }

    @Test
    fun anEndFollowsThePhonesTwelveHourClock() {
        val utc = java.util.TimeZone.getTimeZone("UTC")
        val now = 1_795_773_600_000L
        val today = LocationRules.untilFallback(now + 5 * 3_600_000L, now, utc, h24 = false)
        assertTrue(today, today.startsWith("3:00") && !today.startsWith("15"))
        val next = LocationRules.untilFallback(now + 23 * 3_600_000L + 5 * 60_000L, now, utc, h24 = false)
        assertTrue(next, next.contains("9:05") && !next.contains("09:05"))
    }

    @Test
    fun aQueueKeepsAWeekAndAtMostItsMaximumTheOldestGoingFirst() {
        val day = 24 * 3_600_000L
        val now = 30 * day
        // within a week and the maximum: nothing goes
        assertEquals(0, LocationRules.queueDrop(3, now - day, now) { now - day + it })
        // past the maximum: the excess goes
        assertEquals(5, LocationRules.queueDrop(LocationRules.QUEUE_MAX + 5, now - day, now) { now - day + it })
        // older than a week: even the newest goes if stale
        val times = longArrayOf(now - 9 * day, now - 8 * day, now - day, now)
        assertEquals(2, LocationRules.queueDrop(times.size, times[0], now) { times[it] })
        val old = longArrayOf(now - 9 * day, now - 8 * day)
        assertEquals(2, LocationRules.queueDrop(old.size, old[0], now) { old[it] })
    }

    @Test
    fun theFixesSlowDownOnlyAfterTwoStillMinutesAndAnOngoingShareHasNoEndHere() {
        assertFalse(LocationRules.still(0L, LocationRules.STILL_AFTER_MS - 1))
        assertTrue(LocationRules.still(0L, LocationRules.STILL_AFTER_MS))
        assertTrue(LocationRules.endsHere(false, 1_000L, 1_000L))
        assertFalse(LocationRules.endsHere(false, 1_000L, 999L))
        assertFalse(LocationRules.endsHere(true, 1_000L, 5_000L))
        // a later end on the server: the share goes on to the end confirmed here, then the person is asked
        assertFalse(LocationRules.asksAtEnd(false, 1_000L, 9_000L, 999L))
        assertTrue(LocationRules.asksAtEnd(false, 1_000L, 9_000L, 1_000L))
        assertFalse("the later end passed too", LocationRules.asksAtEnd(false, 1_000L, 9_000L, 9_000L))
        assertFalse("no later end", LocationRules.asksAtEnd(false, 1_000L, 0L, 1_000L))
        assertFalse("an ongoing one", LocationRules.asksAtEnd(true, 1_000L, 9_000L, 5_000L))
    }

    /** A later end on the server is asked about when it is heard; Not now to it ends the share where it was agreed to. */
    @Test
    fun aLaterEndIsAskedAboutAtOnceAndARefusedOneEndsTheShare() {
        assertTrue(LocationRules.asksAhead(false, 1_000L, 9_000L, 999L))
        assertFalse("at the end it is asked as paused", LocationRules.asksAhead(false, 1_000L, 9_000L, 1_000L))
        assertFalse("no later end", LocationRules.asksAhead(false, 1_000L, 0L, 500L))
        assertFalse("an ongoing one", LocationRules.asksAhead(true, 1_000L, 9_000L, 500L))
        assertFalse("answered", LocationRules.asksAhead(false, 1_000L, 9_000L, 500L, 9_000L))
        assertTrue("extended once more", LocationRules.asksAhead(false, 1_000L, 12_000L, 500L, 9_000L))
        assertFalse(LocationRules.asksAtEnd(false, 1_000L, 9_000L, 1_000L, 9_000L))
        assertTrue(LocationRules.stopsAtEnd(false, 1_000L, 9_000L, 1_000L, 9_000L))
        assertFalse(LocationRules.stopsAtEnd(false, 1_000L, 9_000L, 999L, 9_000L))
        assertFalse("not answered", LocationRules.stopsAtEnd(false, 1_000L, 9_000L, 1_000L, 0L))
        val now = LocationRules.Scope("a", "S1", "Sam (sam)", 1L, false, false, false, 1_000L)
        assertTrue(LocationRules.extends(now, now.copy(thru = 9_000L)))
        assertFalse("not later", LocationRules.extends(now, now))
        assertFalse("other people", LocationRules.extends(now, now.copy(thru = 9_000L, version = 2L)))
        assertFalse("exact now", LocationRules.extends(now.copy(approximate = true), now.copy(thru = 9_000L)))
    }

    @Test
    fun theWaitingPositionsAreSaid() {
        assertNull(LocationRules.waitingText(0))
        assertEquals("1 position waiting to send", LocationRules.waitingText(1))
        assertEquals("12 positions waiting to send", LocationRules.waitingText(12))
    }
}
