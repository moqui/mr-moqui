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
