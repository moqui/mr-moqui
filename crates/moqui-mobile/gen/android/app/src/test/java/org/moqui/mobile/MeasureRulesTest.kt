// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.moqui.mobile.MeasureRules.Level

class MeasureRulesTest {

    @Test
    fun theLevelIsTheServersAndOffForAnythingElse() {
        assertEquals(Level.INTERACTION, Level.of("interaction"))
        assertEquals(Level.CRASH, Level.of(" crash "))
        for (text in listOf(null, "", "on", "INTERACTION", "everything")) assertEquals(text, Level.OFF, Level.of(text))
    }

    @Test
    fun eachEventIsWrittenAtItsLevelAndOffWritesNothing() {
        assertTrue(MeasureRules.allows(Level.CRASH, "app.crash"))
        assertTrue(MeasureRules.allows(Level.CRASH, "device.anr"))
        assertFalse(MeasureRules.allows(Level.CRASH, "app.jank"))
        assertTrue(MeasureRules.allows(Level.ERROR, "app.jank"))
        assertFalse(MeasureRules.allows(Level.ERROR, "moqui.user_action.frustration"))
        assertTrue(MeasureRules.allows(Level.INTERACTION, "moqui.undo"))
        for (event in MeasureRules.EVENT_LEVELS.keys) assertFalse(event, MeasureRules.allows(Level.OFF, event))
        assertFalse("an undeclared event never is", MeasureRules.allows(Level.INTERACTION, "app.anything"))
        assertTrue(MeasureRules.allowsAttempt(Level.ERROR, "failed"))
        assertTrue(MeasureRules.allowsAttempt(Level.ERROR, "timeout"))
        assertFalse(MeasureRules.allowsAttempt(Level.ERROR, "ok"))
        assertTrue(MeasureRules.allowsAttempt(Level.INTERACTION, "ok"))
        assertFalse(MeasureRules.allowsAttempt(Level.OFF, "failed"))
    }

    @Test
    fun theSdkRunsOnlyWithALevelAnHttpsReceiverAndAKey() {
        assertTrue(MeasureRules.collects(Level.CRASH, "https://erp.example.com", "key-1"))
        assertFalse(MeasureRules.collects(Level.OFF, "https://erp.example.com", "key-1"))
        assertFalse(MeasureRules.collects(Level.INTERACTION, "http://erp.example.com", "key-1"))
        assertFalse(MeasureRules.collects(Level.INTERACTION, "https://erp.example.com", ""))
        assertEquals(
            Pair("https://erp.example.com/v1/logs", "https://erp.example.com/v1/traces"),
            MeasureRules.endpoints("https://erp.example.com/"),
        )
    }

    @Test
    fun anotherLevelOrServerBuildsTheSdkAgain() {
        val erp = MeasureRules.Running(Level.ERROR, "https://erp.example.com")
        assertEquals(MeasureRules.Change.NONE, MeasureRules.change(erp, erp.copy()))
        assertEquals(MeasureRules.Change.NONE, MeasureRules.change(null, null))
        assertEquals(MeasureRules.Change.START, MeasureRules.change(null, erp))
        assertEquals(MeasureRules.Change.STOP, MeasureRules.change(erp, null))
        assertEquals(MeasureRules.Change.RESTART, MeasureRules.change(erp, erp.copy(level = Level.CRASH)))
        assertEquals(MeasureRules.Change.RESTART, MeasureRules.change(erp, erp.copy(server = "https://other.example.com")))
        assertEquals("another account", MeasureRules.Change.RESTART, MeasureRules.change(erp, erp.copy(token = "b".repeat(32))))
    }

    @Test
    fun aDeletionIsAskedForWithTheTokenUntilTheServerTookIt() {
        val sent = MeasureRules.Sent("0123456789abcdef".repeat(2), "https://erp.example.com")
        assertEquals(sent, MeasureRules.Sent.of(sent.toString()))
        for (bad in listOf(null, "", sent.token, "x https://erp.example.com", "${sent.token} http://erp.example.com"))
            assertNull(bad, MeasureRules.Sent.of(bad))
        assertEquals(
            """{"resourceLogs":[{"resource":{"attributes":[{"key":"service.name","value":{"stringValue":"org.moqui.mobile"}}]},""" +
                """"scopeLogs":[{"logRecords":[{"timeUnixNano":"5000000","severityNumber":9,"eventName":"moqui.telemetry.deletion_request",""" +
                """"attributes":[{"key":"moqui.deletion.id","value":{"stringValue":"${sent.token}"}}]}]}]}]}""",
            MeasureRules.deletionRequest(sent.token, "org.moqui.mobile", 5),
        )
        assertTrue(MeasureRules.deletionTaken(200, "{}"))
        assertTrue(MeasureRules.deletionTaken(200, """{"partialSuccess":{"rejectedLogRecords":"0"}}"""))
        assertFalse(MeasureRules.deletionTaken(200, """{"partialSuccess":{"rejectedLogRecords":"1"}}"""))
        assertFalse(MeasureRules.deletionTaken(503, ""))
    }

    @Test
    fun slowFramesAreInstrumentedFromTheErrorLevelUp() {
        assertTrue("slowrendering" in MeasureRules.suppressed(Level.CRASH))
        assertFalse("slowrendering" in MeasureRules.suppressed(Level.ERROR))
        for (level in Level.values()) assertTrue("network" in MeasureRules.suppressed(level))
    }

    @Test
    fun rageIsFourTapsOnOneViewWithinASecondAndFiftyDp() {
        // density 2: 50 dp is 100 px
        val rage = MeasureRules.RageTaps(2f)
        assertFalse(rage.tap(1, 0, 10f, 10f))
        assertFalse(rage.tap(1, 300, 60f, 10f))
        assertFalse(rage.tap(1, 600, 100f, 10f))
        assertTrue(rage.tap(1, 900, 105f, 10f))
        // once per burst
        assertFalse(rage.tap(1, 950, 105f, 10f))

        val slow = MeasureRules.RageTaps(2f)
        assertFalse((0 until 4).map { slow.tap(1, it * 400L, 10f, 10f) }.any { it })
        val far = MeasureRules.RageTaps(1f)
        assertFalse((0 until 4).map { far.tap(1, it * 100L, it * 40f, 10f) }.any { it })
        val views = MeasureRules.RageTaps(1f)
        assertFalse((0 until 4).map { views.tap(it % 2, it * 100L, 10f, 10f) }.any { it })
    }

    @Test
    fun aDeadTapIsOneThatChangesNothingForThreeSeconds() {
        val dead = MeasureRules.DeadTaps()
        dead.tap(1000, "save")
        assertNull(dead.due(3999))
        assertEquals("save", dead.due(4000))
        assertNull("once", dead.due(5000))

        dead.tap(1000, "save")
        dead.changed(1200, draw = true) // the press's own ripple
        assertEquals("save", dead.due(4000))

        dead.tap(1000, "save")
        dead.changed(1500, draw = true)
        assertNull(dead.due(4000))
        dead.tap(1000, "save")
        dead.changed(1100, draw = false) // a request or a window
        assertNull(dead.due(4000))
    }

    @Test
    fun textFieldsSlidersListsTheWebViewAndSecureWindowsAreNotMeasured() {
        val button = MeasureRules.Tapped(clickable = true)
        assertFalse(MeasureRules.skipped(button, secureWindow = false))
        assertTrue(MeasureRules.skipped(button, secureWindow = true))
        for (view in listOf(
            MeasureRules.Tapped(clickable = true, textField = true),
            MeasureRules.Tapped(clickable = true, slider = true),
            MeasureRules.Tapped(clickable = true, list = true),
            MeasureRules.Tapped(clickable = true, webView = true),
        )) assertTrue(view.toString(), MeasureRules.skipped(view, secureWindow = false))
    }

    @Test
    fun anAttemptCountsItsInputsAndWait() {
        val attempt = MeasureRules.Attempt("order.place", 1000)
        attempt.inputs = 3
        attempt.pointer = 2
        attempt.steps = 1
        attempt.waitStart(1500)
        attempt.waitStart(1600)
        attempt.waitEnd(1900)
        val attributes = attempt.attributes(3000, "ok", null)
        assertEquals("order.place", attributes["moqui.attempt.task"])
        assertEquals(3L, attributes["moqui.input.count"])
        assertEquals(400L, attributes["moqui.wait.ms"])
        assertEquals(1600L, attributes["moqui.active.ms"])
        assertFalse(attributes.containsKey("moqui.attempt.reason"))
        assertEquals("network.unmetered", attempt.attributes(3000, "failed", "network.unmetered")["moqui.attempt.reason"])
    }
}
