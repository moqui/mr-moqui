// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The carrier call screen's pure decisions (SimCallRules), on the JVM. */
class SimCallRulesTest {
    private val hold = SimCallRules.CAPABILITY_HOLD or SimCallRules.CAPABILITY_SUPPORT_HOLD

    @Test
    fun aRingingCallOffersAnswerDeclineAndATextReplyWhenItCan() {
        val ring = SimCallRules.controls(SimCallRules.STATE_RINGING, SimCallRules.CAPABILITY_RESPOND_VIA_TEXT, false, 1, false, false)
        assertTrue(ring.answer && ring.decline && ring.reply)
        assertFalse(ring.end || ring.keypad || ring.hold)
        val noText = SimCallRules.controls(SimCallRules.STATE_RINGING, 0, false, 1, false, false)
        assertFalse(noText.reply)
    }

    @Test
    fun anAnswerIsForTheCallItNamesWhileItRings() {
        val states = listOf(SimCallRules.STATE_ACTIVE, SimCallRules.STATE_RINGING)
        assertEquals(1, SimCallRules.ringingNamed(listOf("first", "second"), states, "second"))
        assertEquals(-1, SimCallRules.ringingNamed(listOf("first", "second"), states, "first"))
        assertEquals(-1, SimCallRules.ringingNamed(listOf("first", "second"), states, null))
    }

    @Test
    fun anEmergencyCallbackIsOnlyAnswered() {
        val callback = SimCallRules.controls(SimCallRules.STATE_RINGING, SimCallRules.CAPABILITY_RESPOND_VIA_TEXT, true, 1, false, false)
        assertTrue(callback.answer)
        assertFalse(callback.decline)
        assertFalse(callback.reply)
    }

    @Test
    fun aLiveCallShowsWhatItsCapabilitiesAllow() {
        val live = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold, false, 1, false, false)
        assertTrue(live.end && live.mute && live.keypad && live.route && live.hold && live.addCall)
        assertFalse(live.resume || live.merge || live.swap)
        val noHold = SimCallRules.controls(SimCallRules.STATE_ACTIVE, 0, false, 1, false, false)
        assertFalse(noHold.hold || noHold.addCall)
        val held = SimCallRules.controls(SimCallRules.STATE_HOLDING, hold, false, 1, false, false)
        assertTrue(held.resume)
        assertFalse(held.hold || held.keypad)
    }

    @Test
    fun twoCallsMergeAndSwap() {
        val two = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold or SimCallRules.CAPABILITY_MERGE_CONFERENCE, false, 2, false, true)
        assertTrue(two.merge && two.swap)
        assertFalse(two.addCall)
        val conferenceable = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold, false, 2, true, false)
        assertTrue(conferenceable.merge)
        assertFalse(conferenceable.swap)
    }

    @Test
    fun theCallShownIsTheRingingOneThenTheLiveOneThenAnyNotEnded() {
        val shown = { state: Int -> SimCallRules.Shown(state) }
        assertEquals(-1, SimCallRules.current(emptyList()))
        assertEquals(1, SimCallRules.current(listOf(shown(SimCallRules.STATE_HOLDING), shown(SimCallRules.STATE_RINGING))))
        assertEquals(1, SimCallRules.current(listOf(shown(SimCallRules.STATE_HOLDING), shown(SimCallRules.STATE_ACTIVE))))
        assertEquals(1, SimCallRules.current(listOf(shown(SimCallRules.STATE_DISCONNECTED), shown(SimCallRules.STATE_HOLDING))))
        assertEquals(0, SimCallRules.current(listOf(shown(SimCallRules.STATE_DISCONNECTED))))
        assertEquals(2, SimCallRules.count(listOf(shown(SimCallRules.STATE_HOLDING), shown(SimCallRules.STATE_ACTIVE), shown(SimCallRules.STATE_DISCONNECTED))))
    }

    @Test
    fun afterMergeTheConferenceShowsAsOneCallNotOneOfItsParts() {
        // Telecom's conference: the two calls merged stay, active, as its parts, and the conference comes after them
        val merged = listOf(
            SimCallRules.Shown(SimCallRules.STATE_ACTIVE, part = true),
            SimCallRules.Shown(SimCallRules.STATE_ACTIVE, part = true),
            SimCallRules.Shown(SimCallRules.STATE_ACTIVE),
        )
        assertEquals(2, SimCallRules.current(merged))
        assertEquals(1, SimCallRules.count(merged))
        // the conference: End, hold and mute on it; no Merge again and no Swap (a GSM conference offers neither)
        val conference = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold, false, 1, false, false, conference = true)
        assertTrue(conference.end && conference.mute && conference.hold && conference.addCall)
        assertFalse(conference.merge || conference.swap)
        // by its own capabilities (a CDMA conference: its next party merged, its two parts swapped)
        val own = SimCallRules.CAPABILITY_MERGE_CONFERENCE or SimCallRules.CAPABILITY_SWAP_CONFERENCE
        val cdma = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold or own, false, 1, false, false, conference = true)
        assertTrue(cdma.merge && cdma.swap)
        // a third call beside the held conference: Merge brings it in, Swap goes back to the conference
        val third = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold, false, 2, true, true)
        assertTrue(third.merge && third.swap)
        // a part left alone (its conference ended first) shows, as a call of its own
        assertEquals(0, SimCallRules.current(listOf(SimCallRules.Shown(SimCallRules.STATE_ACTIVE, part = true))))
        // one call with the merge capability but nothing to merge: no Merge
        val alone = SimCallRules.controls(SimCallRules.STATE_ACTIVE, hold or SimCallRules.CAPABILITY_MERGE_CONFERENCE, false, 1, false, false)
        assertFalse(alone.merge)
    }

    @Test
    fun anEmergencyCallBeingPlacedShowsBeforeALiveCallAndAMergedEmergencyCallbackStaysTheConference() {
        val live = SimCallRules.Shown(SimCallRules.STATE_ACTIVE)
        val emergencyDialing = SimCallRules.Shown(SimCallRules.STATE_DIALING, emergency = true)
        assertEquals(1, SimCallRules.current(listOf(live, emergencyDialing)))
        assertEquals(1, SimCallRules.current(listOf(live, SimCallRules.Shown(SimCallRules.STATE_CONNECTING, emergency = true))))
        // another call being placed waits behind the live one
        assertEquals(0, SimCallRules.current(listOf(live, SimCallRules.Shown(SimCallRules.STATE_DIALING))))
        // a ring still comes first
        assertEquals(2, SimCallRules.current(listOf(live, emergencyDialing, SimCallRules.Shown(SimCallRules.STATE_RINGING))))
    }

    @Test
    fun aLongOneCallsVoicemailOnlyWithNothingTyped() {
        assertTrue(SimCallRules.longOneCallsVoicemail(""))
        // 9, 1, then the last 1 held: a press of 1, so 911 is placed, never voicemail
        assertFalse(SimCallRules.longOneCallsVoicemail("91"))
        assertFalse(SimCallRules.longOneCallsVoicemail("1"))
    }

    @Test
    fun aCallWaitingForItsSimOffersTheSimsAndEnd() {
        val waiting = SimCallRules.controls(SimCallRules.STATE_SELECT_PHONE_ACCOUNT, hold, false, 1, false, false)
        assertEquals(SimCallRules.Controls(end = true, pickSim = true), waiting)
    }

    @Test
    fun theEmergencyCentresCallbackWindowIsThirtyMinutes() {
        val made = 1_700_000_000_000L
        assertTrue(SimCallRules.inEmergencyWindow(made, made))
        assertTrue(SimCallRules.inEmergencyWindow(made, made + 29 * 60_000L))
        assertFalse(SimCallRules.inEmergencyWindow(made, made + 30 * 60_000L))
        assertFalse(SimCallRules.inEmergencyWindow(made, made - 1))
        assertFalse(SimCallRules.inEmergencyWindow(0, made))
    }

    @Test
    fun anEndedCallShowsNothing() {
        assertEquals(SimCallRules.Controls(), SimCallRules.controls(SimCallRules.STATE_DISCONNECTED, hold, false, 1, false, false))
    }

    @Test
    fun timesStatesAndNamesRead() {
        assertEquals("", SimCallRules.duration(0, 10_000))
        assertEquals("2:31", SimCallRules.duration(1_000, 152_000))
        assertEquals("1:02:03", SimCallRules.duration(0 + 1, 3_723_001))
        assertEquals("ringing", SimCallRules.stateWord(SimCallRules.STATE_SIMULATED_RINGING))
        assertEquals("dialing", SimCallRules.stateWord(SimCallRules.STATE_CONNECTING))
        assertEquals("Ana", SimCallRules.shown(" Ana ", "+18015550142", "Unknown"))
        assertEquals("+18015550142", SimCallRules.shown("", "+18015550142", "Unknown"))
        assertEquals("Unknown", SimCallRules.shown(null, null, "Unknown"))
        // a contact by name; else the number, with the network's name marked as the network's
        val marked = { name: String -> "$name (network)" }
        assertEquals("Ana", SimCallRules.who("Ana", "Bank", "+18015550142", "Unknown", marked))
        assertEquals("+18015550142 · Bank (network)", SimCallRules.who(null, "Bank", "+18015550142", "Unknown", marked))
        assertEquals("+18015550142", SimCallRules.who("", null, "+18015550142", "Unknown", marked))
        assertEquals("Unknown · ACME (network)", SimCallRules.who(null, "ACME", "", "Unknown", marked))
        assertEquals("+18015550142 · 555-0199 (network)", SimCallRules.who(null, "555-0199", "+18015550142", "Unknown", marked))
        assertFalse("a name with the digits in it", SimCallRules.sameDigits("Bank 18015550142", "+18015550142"))
        assertFalse(SimCallRules.sameDigits("ACME", ""))
        assertEquals("AC ME", SimCallRules.networkName(" AC\n \u202eME ", 1, "+18015550142"))
        assertEquals(null, SimCallRules.networkName("ACME", SimCallRules.PRESENTATION_RESTRICTED, ""))
        assertEquals(null, SimCallRules.networkName("  ", 1, ""))
        assertEquals("the number once", null, SimCallRules.networkName("+1 (801) 555-0142", 1, "+18015550142"))
        assertEquals("555-0199", SimCallRules.networkName("555-0199", 1, "+18015550142"))
        assertTrue(SimCallRules.dtmf('#') && SimCallRules.dtmf('7'))
        assertFalse(SimCallRules.dtmf('+'))
    }

    @Test
    fun theScreenStaysOnWhileRingingAndForAnEmergencyCall() {
        assertTrue(SimCallRules.keepScreenOn(SimCallRules.STATE_RINGING, false))
        assertTrue(SimCallRules.keepScreenOn(SimCallRules.STATE_ACTIVE, true))
        assertFalse(SimCallRules.keepScreenOn(SimCallRules.STATE_ACTIVE, false))
        assertFalse(SimCallRules.keepScreenOn(SimCallRules.STATE_DISCONNECTED, true))
    }

    @Test
    fun anEmergencyNumberGoesToTheSystemDialerFirstAndNeverToThisApp() {
        val own = "org.moqui.phone"
        assertEquals(
            listOf("com.android.dialer", "com.example.dialer", "com.other"),
            SimCallRules.dialerCandidates(own, "com.android.dialer", "com.example.dialer", listOf(own, "com.android.dialer", "com.other")),
        )
        // this app holding the role: the system's dialer, then the others, never this app
        assertEquals(listOf("com.android.dialer"), SimCallRules.dialerCandidates(own, "com.android.dialer", own, listOf(own)))
        assertEquals(emptyList<String>(), SimCallRules.dialerCandidates(own, null, own, listOf(own)))
    }
}
