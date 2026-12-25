// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CallRulesTest {
    @Test
    fun aRingEndsByTheServersTimeLeftNotThePhonesClock() {
        // the server's end a little past by this phone's clock, or far ahead: the time left counts
        assertEquals(1_040_000L, CallRules.expiresAt(1_000_000, "40", "700000"))
        assertEquals(1_040_000L, CallRules.expiresAt(1_000_000, "40", "90000000"))
        assertEquals("over a little ago", 700_000L, CallRules.expiresAt(1_000_000, null, "700000"))
        assertEquals("an end far from the phone's clock says nothing", 1_000_000 + CallRules.DEFAULT_RING_MS, CallRules.expiresAt(1_000_000, null, "7000"))
        assertEquals(1_000_000 + CallRules.DEFAULT_RING_MS, CallRules.expiresAt(1_000_000, "x", null))
        assertEquals(1_000_000L, CallRules.expiresAt(1_000_000, "0", null))
    }

    @Test
    fun aRingIsShownForMinutesAtMostAndNotLongAfterItsCall() {
        val now = 100_000_000L
        assertEquals(now + CallRules.RING_MAX_MS, CallRules.expiresAt(now, "86400", null))
        assertEquals(now + CallRules.RING_MAX_MS, CallRules.expiresAt(now, null, "${now + CallRules.RING_LATE_MS}"))
        assertEquals(now + CallRules.DEFAULT_RING_MS, CallRules.expiresAt(now, null, "${now * 2}"))
        val late = "${now - CallRules.RING_LATE_MS - 1}"
        assertEquals(now + 45_000, CallRules.expiresAt(now, "45", "${now - CallRules.RING_LATE_MS}", 0L))
        assertEquals("over", now, CallRules.expiresAt(now, "45", late, 0L))
    }

    /** The phone's clock is hours wrong: the server's, as its last answer told it, says whether a ring is late. */
    @Test
    fun aPhoneWithAWrongClockRings() {
        val now = 100_000_000L
        val hour = 3_600_000L
        val end = "${now - 2 * hour + 40_000}"
        assertEquals("two hours ahead", now + 45_000, CallRules.expiresAt(now, "45", end, -2 * hour))
        assertEquals("with no time left said", now + 40_000, CallRules.expiresAt(now, null, end, -2 * hour))
        assertEquals("two hours behind", now + 45_000, CallRules.expiresAt(now, "45", "${now + 2 * hour + 40_000}", 2 * hour))
        assertEquals("not known", now + 45_000, CallRules.expiresAt(now, "45", end))
        assertEquals("not known, with no time left said", now + CallRules.DEFAULT_RING_MS, CallRules.expiresAt(now, null, end))
        assertEquals("the clock was set right since", now + 45_000, CallRules.expiresAt(now, "45", "${now + 40_000}", 2 * hour))
        assertEquals("late by both", now, CallRules.expiresAt(now, "45", end, hour))
    }

    @Test
    fun aCallThatIsOverRingsNoMore() {
        // a call that is over rings no more; one declined or answered elsewhere rings when the user is called again
        assertEquals(CallRules.OVER_MEMORY_MS, CallRules.endedMemory("ended", true))
        assertEquals(CallRules.OVER_MEMORY_MS, CallRules.endedMemory("ended", false))
        assertEquals(CallRules.ENDED_MEMORY_MS, CallRules.endedMemory("declined", false))
        assertEquals(CallRules.ENDED_MEMORY_MS, CallRules.endedMemory("timedOut", false))
        assertEquals(0L, CallRules.endedMemory("answered", true))
    }

    @Test
    fun anAnsweredCallThePageNeverJoinsIsGivenUp() {
        assertFalse(CallRules.watchdogEnds(true, false, 0, CallRules.JOIN_WATCHDOG_MS - 1))
        assertTrue(CallRules.watchdogEnds(true, false, 0, CallRules.JOIN_WATCHDOG_MS))
        assertFalse(CallRules.watchdogEnds(true, true, 0, CallRules.JOIN_WATCHDOG_MS * 10))
        assertFalse(CallRules.watchdogEnds(false, false, 0, CallRules.JOIN_WATCHDOG_MS * 10))
    }

    /** A question to the person (on a locked phone, after its PIN) is not a page that failed to join. */
    @Test
    fun anAnsweredCallWaitsWhileThePageAsksForTheCamera() {
        assertFalse(CallRules.watchdogEnds(true, false, 0, CallRules.JOIN_WATCHDOG_MS, true))
        assertFalse(CallRules.watchdogEnds(true, false, 0, CallRules.ASK_WATCHDOG_MS - 1, true))
        assertTrue(CallRules.watchdogEnds(true, false, 0, CallRules.ASK_WATCHDOG_MS, true))
    }

    /** One press of Answer: after Android's question the call is answered by itself, or the person told. */
    @Test
    fun anAnswerGoesOnByItselfAfterTheQuestion() {
        assertEquals(CallRules.Asked.ANSWER, CallRules.afterAsked(true, false, true, true))
        assertEquals("no camera: sound alone", CallRules.Asked.ANSWER_SOUND, CallRules.afterAsked(true, false, true, false))
        assertEquals("a voice call needs none", CallRules.Asked.ANSWER, CallRules.afterAsked(true, false, false, false))
        assertEquals("it ended meanwhile", CallRules.Asked.OVER, CallRules.afterAsked(false, false, true, true))
        assertEquals(CallRules.Asked.OVER, CallRules.afterAsked(false, true, true, true))
        assertEquals("nobody answered the question", CallRules.Asked.RING, CallRules.afterAsked(true, true, true, true))
    }

    @Test
    fun aPermissionRefusedAtTheAnswerIsNotAskedAgainToJoin() {
        val camera = "android.permission.CAMERA"
        val microphone = "android.permission.RECORD_AUDIO"
        assertTrue(CallRules.refusedAtAnswer(setOf(microphone), false, listOf(microphone)))
        assertTrue(CallRules.refusedAtAnswer(setOf(microphone), false, listOf(camera, microphone)))
        assertFalse("the microphone was allowed", CallRules.refusedAtAnswer(setOf(camera), false, listOf(microphone)))
        assertFalse("in the call the camera may be asked again", CallRules.refusedAtAnswer(setOf(camera), true, listOf(camera)))
    }

    @Test
    fun aRingsEndEndsWhatThePageDoesNotHold() {
        assertTrue(CallRules.ringEndedEnds(false, false, "answered"))
        // answered here, not joined: a time-out, a decline, a cancel end it; the user's other devices' "answered" not
        assertTrue(CallRules.ringEndedEnds(true, false, "timedOut"))
        assertTrue(CallRules.ringEndedEnds(true, false, "declined"))
        assertTrue(CallRules.ringEndedEnds(true, false, "ended"))
        assertFalse(CallRules.ringEndedEnds(true, false, "answered"))
        // joined: only the call's end
        assertFalse(CallRules.ringEndedEnds(true, true, "timedOut"))
        assertTrue(CallRules.ringEndedEnds(true, true, "ended"))
    }

    @Test
    fun onlyTheLinkMadeForTheAnsweredCallShowsOverTheLockScreen() {
        assertTrue(CallRules.ownsLink("7", "hN", "7", "hN", true))
        assertFalse(CallRules.ownsLink("7", "hN", "7", "hN", false))
        assertFalse(CallRules.ownsLink("7", null, "7", "hN", true))
        assertFalse(CallRules.ownsLink("7", "hX", "7", "hN", true))
        assertFalse(CallRules.ownsLink("8", "hN", "7", "hN", true))
        assertFalse(CallRules.ownsLink("7", null, "7", null, true))
    }

    /** §8.2 During: earpiece for voice, speaker for video; a headset stays; the user's choice stays. */
    @Test
    fun aCallGoesToTheEarpieceForVoiceTheSpeakerForVideoAndAHeadsetStays() {
        val phone = listOf(CallRules.EARPIECE, CallRules.SPEAKER)
        assertEquals(CallRules.EARPIECE, CallRules.defaultRoute(false, phone, CallRules.SPEAKER, false))
        assertEquals(CallRules.SPEAKER, CallRules.defaultRoute(true, phone, CallRules.EARPIECE, false))
        assertNull(CallRules.defaultRoute(false, phone, CallRules.EARPIECE, false))
        assertNull("chosen by the user", CallRules.defaultRoute(true, phone, CallRules.EARPIECE, true))
        val headset = phone + CallRules.BLUETOOTH
        assertNull("a headset stays", CallRules.defaultRoute(true, headset, CallRules.BLUETOOTH, false))
        // review finding: a headset that is there takes the call at its start, though Telecom named the earpiece first
        assertEquals(CallRules.BLUETOOTH, CallRules.defaultRoute(false, headset, CallRules.EARPIECE, false))
        assertEquals(CallRules.WIRED, CallRules.defaultRoute(true, phone + CallRules.WIRED, CallRules.SPEAKER, false))
        assertNull("the user's choice stays", CallRules.defaultRoute(false, headset, CallRules.EARPIECE, true))
        assertEquals("no earpiece (a tablet)", CallRules.SPEAKER, CallRules.defaultRoute(false, listOf(CallRules.SPEAKER), null, false))
        // a headset that comes takes the call; when it goes, the call's default comes back
        assertEquals(CallRules.BLUETOOTH, CallRules.afterRoutesChanged(false, phone, headset, CallRules.EARPIECE))
        assertEquals(CallRules.WIRED, CallRules.afterRoutesChanged(true, phone, phone + CallRules.WIRED, CallRules.SPEAKER))
        assertEquals(CallRules.EARPIECE, CallRules.afterRoutesChanged(false, headset, phone, CallRules.BLUETOOTH))
        assertNull(CallRules.afterRoutesChanged(false, phone, phone, CallRules.EARPIECE))
    }

    @Test
    fun theScreenGoesOffAtTheEarAndAVideoCallGoesToPictureInPicture() {
        assertTrue(CallRules.proximityWanted(true, false, CallRules.EARPIECE, true))
        assertFalse(CallRules.proximityWanted(true, false, CallRules.SPEAKER, true))
        assertFalse(CallRules.proximityWanted(true, true, CallRules.EARPIECE, true))
        assertFalse(CallRules.proximityWanted(false, false, CallRules.EARPIECE, true))
        assertFalse("not with the call screen gone or the app behind", CallRules.proximityWanted(true, false, CallRules.EARPIECE, false))
        assertTrue(CallRules.pipWanted(true, true, true))
        assertFalse(CallRules.pipWanted(true, false, true))
        assertFalse(CallRules.pipWanted(true, true, false))
    }

    /** §8.2 Leave the app: a call keeps its microphone and camera; a ring alone (from the background) has neither. */
    @Test
    fun theServiceHasTheMicrophoneAndCameraOfACallNotOfARing() {
        assertEquals(listOf("phoneCall"), CallRules.serviceTypes(false, true, true, true))
        assertEquals(listOf("phoneCall", "microphone"), CallRules.serviceTypes(true, false, true, true))
        assertEquals(listOf("phoneCall", "microphone", "camera"), CallRules.serviceTypes(true, true, true, true))
        assertEquals(listOf("phoneCall", "microphone"), CallRules.serviceTypes(true, true, true, false))
        assertEquals(listOf("phoneCall"), CallRules.serviceTypes(true, true, false, false))
    }

    /** §8.3 item 7: while one call is held, the call the app is in may not be held by Telecom (the page refuses). */
    @Test
    fun theCallInUseIsNotHoldableWhileAnotherIsHeld() {
        assertTrue(CallRules.holdable(anotherHeld = false, held = false))
        assertFalse(CallRules.holdable(anotherHeld = true, held = false))
        assertTrue("the held one itself", CallRules.holdable(anotherHeld = true, held = true))
        assertTrue("one on hold keeps the window", CallRules.pipStays(1))
        assertFalse(CallRules.pipStays(0))
    }

    /** An older call screen's offScreen after a newer one's screen leaves the screen shown. */
    @Test
    fun anOlderScreensOffScreenIsDropped() {
        assertTrue(CallRules.screenGoes(5L, 5L))
        assertFalse("an older mount", CallRules.screenGoes(4L, 5L))
        assertTrue("the host's own, no token", CallRules.screenGoes(null, 5L))
    }

    /** §8.3 item 5: Telecom's first mute report is not a change; the user's route is asked again after a Swap. */
    @Test
    fun theFirstMuteReportIsNotAChangeAndAChosenRouteComesBack() {
        assertFalse(CallRules.muteTold(first = true))
        assertTrue(CallRules.muteTold(first = false))
        assertEquals(CallRules.SPEAKER, CallRules.chosenAgain(CallRules.SPEAKER, listOf(CallRules.EARPIECE, CallRules.SPEAKER), CallRules.EARPIECE))
        assertNull("in use already", CallRules.chosenAgain(CallRules.SPEAKER, listOf(CallRules.SPEAKER), CallRules.SPEAKER))
        assertNull("gone", CallRules.chosenAgain(CallRules.BLUETOOTH, listOf(CallRules.EARPIECE), CallRules.EARPIECE))
        assertNull("none chosen", CallRules.chosenAgain(null, listOf(CallRules.EARPIECE), CallRules.EARPIECE))
    }

    /** §9.1: the calling account is off until registered, and known to be on once a number came through it. */
    @Test
    fun theCallingAccountIsOnOnceANumberCameThroughIt() {
        assertEquals("off", CallRules.dialAccountState(false, true))
        assertEquals("registered", CallRules.dialAccountState(true, false))
        assertEquals("on", CallRules.dialAccountState(true, true))
        assertEquals("+18015550100", CallRules.dialShown("+1 (801) 555-0100<b>"))
    }

    /** MG2: where Telecom tells the app, its answer wins over a number that came through; not registered is off. */
    @Test
    fun theCallingAccountIsWhatTelecomSaysWhereTheAppMayRead() {
        assertEquals("on", CallRules.dialAccountState(true, false, true))
        assertEquals("disabled", CallRules.dialAccountState(true, false, false))
        assertEquals("turned off after a number came through", "disabled", CallRules.dialAccountState(true, true, false))
        assertEquals("off", CallRules.dialAccountState(false, false, true))
        assertEquals("not readable: not known", "registered", CallRules.dialAccountState(true, false, null))
    }

    /** MG2: Android 15+ lists the app's own accounts; before 12 any app reads one; 12 to 14 need READ_PHONE_NUMBERS. */
    @Test
    fun theCallingAccountIsReadAsEachAndroidVersionLets() {
        assertEquals("registered", CallRules.dialAccountRead(35, false, false))
        assertEquals("registered", CallRules.dialAccountRead(37, false, false))
        assertEquals("account", CallRules.dialAccountRead(26, false, false))
        assertEquals("account", CallRules.dialAccountRead(30, false, false))
        assertNull(CallRules.dialAccountRead(31, false, false))
        assertNull(CallRules.dialAccountRead(34, false, false))
        assertEquals("account", CallRules.dialAccountRead(33, true, false))
        assertEquals("the default dialer", "account", CallRules.dialAccountRead(34, false, true))
    }

    /** MG2: the fix asks for READ_PHONE_NUMBERS only on Android 12 to 14, not granted, while Android still asks. */
    @Test
    fun thePhoneNumbersPermissionIsAskedOnlyWhereTelecomNeedsIt() {
        assertTrue(CallRules.askPhoneNumbers(31, false, false, false))
        assertTrue("refused once: Android asks again", CallRules.askPhoneNumbers(34, false, true, true))
        assertFalse("refused for good", CallRules.askPhoneNumbers(34, false, true, false))
        assertFalse(CallRules.askPhoneNumbers(33, true, false, false))
        assertFalse("readable without it", CallRules.askPhoneNumbers(30, false, false, false))
        assertFalse("readable without it", CallRules.askPhoneNumbers(35, false, false, false))
    }

    /** §9.2: a contact's number is its E.164 form, else the number as stored without its separators; a name is no number. */
    @Test
    fun aContactsNumberIsItsE164FormOrItsDigits() {
        assertEquals("+18015550100", CallRules.contactNumber("+18015550100", "(801) 555-0100"))
        assertEquals("8015550100", CallRules.contactNumber(null, "(801) 555.0100"))
        assertEquals("+447700900123", CallRules.contactNumber("not e164", "+44 7700 900123"))
        assertNull(CallRules.contactNumber(null, "ext. office"))
        assertNull(CallRules.contactNumber(null, "12"))
        assertNull(CallRules.contactNumber(null, null))
    }

    /** §9.2: the contacts are searched for two characters or more, and asked for once, at the first search. */
    @Test
    fun theContactsAreAskedForOnceAtTheFirstSearch() {
        assertFalse(CallRules.contactSearchable("a"))
        assertTrue(CallRules.contactSearchable(" an "))
        assertFalse(CallRules.contactSearchable("x".repeat(101)))
        assertTrue(CallRules.askContacts(granted = false, askedBefore = false))
        assertFalse(CallRules.askContacts(granted = false, askedBefore = true))
        assertFalse(CallRules.askContacts(granted = true, askedBefore = false))
    }

    /** A call that ends under Android's question leaves the ring screen to the one that rings after it. */
    @Test
    fun theRingScreenShowsTheCallThatRings() {
        assertEquals("a", CallRules.ringShown("a", listOf("a")))
        assertEquals("b", CallRules.ringShown("a", listOf("b")))
        assertEquals("b", CallRules.ringShown("b", listOf("a", "b")))
        assertEquals("a", CallRules.ringShown(null, listOf("a", "b")))
        assertNull(CallRules.ringShown("a", emptyList()))
    }

    /** A press meant for a call that has just ended, or a second one on Decline, must not reach the next call. */
    @Test
    fun theRingScreensButtonsRestWhenItChangesItsCall() {
        val first = CallRules.ringPressFrom(null, "a", 5_000, 0)
        assertTrue("the first call is answered at once", first <= 5_000)
        val changed = CallRules.ringPressFrom("a", "b", 6_000, first)
        assertEquals(7_000, changed)
        assertEquals("a redraw does not end it", 7_000, CallRules.ringPressFrom("b", "b", 6_500, changed))
        assertEquals("nor begin it again", 7_000, CallRules.ringPressFrom("b", "b", 9_000, changed))
        assertEquals("another call, another second", 7_600, CallRules.ringPressFrom("b", "c", 6_600, changed))
    }
}
