// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Notification
import android.media.session.PlaybackState
import android.service.notification.NotificationListenerService
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaRulesTest {
    private fun has(actions: Long, action: Long) = actions and action == action

    @Test
    fun aCarOrAHeadsetCanPlayPauseSeekAndSkipWhenQueueItemsExist() {
        val all = MediaRules.actions(hasNext = true, hasPrevious = true)
        for (action in listOf(
            PlaybackState.ACTION_PLAY,
            PlaybackState.ACTION_PAUSE,
            PlaybackState.ACTION_PLAY_PAUSE,
            PlaybackState.ACTION_STOP,
            PlaybackState.ACTION_SEEK_TO,
            PlaybackState.ACTION_FAST_FORWARD,
            PlaybackState.ACTION_REWIND,
            PlaybackState.ACTION_SKIP_TO_NEXT,
            PlaybackState.ACTION_SKIP_TO_PREVIOUS,
        )) {
            assertTrue("action $action", has(all, action))
        }
        val nextOnly = MediaRules.actions(hasNext = true, hasPrevious = false)
        assertTrue(has(nextOnly, PlaybackState.ACTION_SKIP_TO_NEXT))
        assertEquals(0L, nextOnly and PlaybackState.ACTION_SKIP_TO_PREVIOUS)

        val prevOnly = MediaRules.actions(hasNext = false, hasPrevious = true)
        assertEquals(0L, prevOnly and PlaybackState.ACTION_SKIP_TO_NEXT)
        assertTrue(has(prevOnly, PlaybackState.ACTION_SKIP_TO_PREVIOUS))

        val emptyQueue = MediaRules.actions(hasNext = false, hasPrevious = false)
        assertTrue(has(emptyQueue, PlaybackState.ACTION_PLAY_PAUSE))
        assertEquals(0L, emptyQueue and PlaybackState.ACTION_SKIP_TO_NEXT)
        assertEquals(0L, emptyQueue and PlaybackState.ACTION_SKIP_TO_PREVIOUS)
    }

    @Test
    fun theLockScreenNamesWhatPlaysOnlyWhereThePersonLetsIt() {
        val notChosen = NotificationListenerService.Ranking.VISIBILITY_NO_OVERRIDE
        assertFalse(MediaRules.hidesOnLockScreen(1, notChosen))
        assertFalse(MediaRules.hidesOnLockScreen(1, Notification.VISIBILITY_PUBLIC))
        assertFalse(MediaRules.hidesOnLockScreen(1, null))
        assertTrue(MediaRules.hidesOnLockScreen(0, notChosen))
        assertTrue(MediaRules.hidesOnLockScreen(1, Notification.VISIBILITY_PRIVATE))
        assertTrue(MediaRules.hidesOnLockScreen(1, Notification.VISIBILITY_SECRET))
    }

    @Test
    fun outputLossPausesEachMediaElementOfThePage() {
        assertTrue(MediaRules.PAUSE_PAGE_MEDIA.contains("querySelectorAll('audio,video')"))
        assertTrue(MediaRules.PAUSE_PAGE_MEDIA.contains("m.pause()"))
    }

    @Test
    fun callPausesPlaybackAndStaysSilentWhenCallEndsByDefault() {
        val calls = MediaCallPause()
        assertEquals("pause", calls.callsChanged(busy = true, active = true, playing = true))
        assertFalse(calls.hasPendingResume)
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
        assertFalse(calls.isInCall)
    }

    @Test
    fun callDoesNotPlayMediaThatWasAlreadyPaused() {
        val calls = MediaCallPause()
        assertNull(calls.callsChanged(busy = true, active = true, playing = false))
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
    }

    @Test
    fun optInResumeAfterCallIsCancelledByFocusLossRouteLossAndExplicitPause() {
        val focusCase = MediaCallPause(resumeAfterCall = true)
        assertEquals("pause", focusCase.callsChanged(busy = true, active = true, playing = true))
        focusCase.focusLost()
        assertNull(focusCase.callsChanged(busy = false, active = true, playing = false))

        val routeCase = MediaCallPause(resumeAfterCall = true)
        assertEquals("pause", routeCase.callsChanged(busy = true, active = true, playing = true))
        routeCase.routeLost()
        assertNull(routeCase.callsChanged(busy = false, active = true, playing = false))

        val pauseCase = MediaCallPause(resumeAfterCall = true)
        assertEquals("pause", pauseCase.callsChanged(busy = true, active = true, playing = true))
        pauseCase.userPaused()
        assertNull(pauseCase.callsChanged(busy = false, active = true, playing = false))

        val uninterrupted = MediaCallPause(resumeAfterCall = true)
        assertEquals("pause", uninterrupted.callsChanged(busy = true, active = true, playing = true))
        assertEquals("play", uninterrupted.callsChanged(busy = false, active = true, playing = false))
    }

    @Test
    fun callDuringRouteTransferCompetingFocusOrExplicitPauseStaysSilentAfterFinalInterruption() {
        val calls = MediaCallPause()
        val focus = AudioFocusRules()
        val routes = AudioRouteTracker()
        val headset = AudioRoute("10", AudioRoute.KIND_BLUETOOTH)
        val car = AudioRoute("20", AudioRoute.KIND_BLUETOOTH)
        routes.seedInitial(listOf(headset))

        // Call starts while playing.
        focus.onCallChanged(true)
        assertEquals("pause", calls.callsChanged(busy = true, active = true, playing = true))

        // Direct route transfer occurs during the call.
        val transferred = routes.updateSelected(setOf(car), monotonicMs = 1_000L)
        assertNotNull(transferred)
        assertEquals(AudioRouteEvent.OUTPUT_READY, transferred!!.event)
        assertEquals("20", transferred.routeId)

        // Competing audio focus loss and explicit user pause arrive before call ends.
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_LOSS_TRANSIENT, active = true, playing = false),
        )
        calls.focusLost()
        calls.userPaused()
        focus.onUserPause()

        // Final interruption ends: call ends and audio focus returns, playback stays silent.
        focus.onCallChanged(false)
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_GAIN, active = true, playing = false),
        )
    }

    @Test
    fun directExternalRouteTransferIsContinuousWithoutOutputLost() {
        val routes = AudioRouteTracker()
        val headset = AudioRoute("101", AudioRoute.KIND_BLUETOOTH)
        val car = AudioRoute("202", AudioRoute.KIND_BLUETOOTH)
        routes.seedInitial(listOf(headset))

        val event = routes.updateSelected(setOf(car), monotonicMs = 5_000L)
        assertNotNull(event)
        assertEquals(AudioRouteEvent.OUTPUT_READY, event!!.event)
        assertEquals("202", event.routeId)
        assertEquals(AudioRoute.KIND_BLUETOOTH, event.routeType)
        assertEquals(listOf("202"), event.routeIds)
        assertEquals(5_000L, event.monotonicMs)
        assertEquals(setOf(car), routes.selected)
    }

    @Test
    fun overlappingExternalRouteTransferDoesNotEmitOutputLost() {
        val routes = AudioRouteTracker()
        val headset = AudioRoute("101", AudioRoute.KIND_BLUETOOTH)
        val car = AudioRoute("202", AudioRoute.KIND_BLUETOOTH)
        routes.seedInitial(listOf(headset))

        val added = routes.onDevicesAdded(listOf(car), monotonicMs = 4_000L)
        assertNotNull(added)
        assertEquals(AudioRouteEvent.OUTPUT_READY, added!!.event)
        assertEquals("202", added.routeId)
        assertEquals(listOf("101", "202"), added.routeIds)

        // Removing the previous external route while the new external route stays selected is not a loss.
        assertNull(routes.onDevicesRemoved(listOf(headset), monotonicMs = 4_050L))
        assertEquals(setOf(car), routes.selected)
    }

    @Test
    fun lastExternalRouteRemovalAndBecomingNoisyAreDeduplicatedInBothOrders() {
        val headset = AudioRoute("11", AudioRoute.KIND_BLUETOOTH)

        // Order 1: AudioDeviceCallback removal arrives before ACTION_AUDIO_BECOMING_NOISY.
        val first = AudioRouteTracker()
        first.seedInitial(listOf(headset))
        val lost1 = first.onDevicesRemoved(listOf(headset), monotonicMs = 8_000L)
        assertNotNull(lost1)
        assertEquals(AudioRouteEvent.OUTPUT_LOST, lost1!!.event)
        assertEquals("11", lost1.routeId)
        assertEquals(AudioRoute.KIND_BLUETOOTH, lost1.routeType)
        assertEquals(emptyList<String>(), lost1.routeIds)
        assertEquals(8_000L, lost1.monotonicMs)
        assertNull(first.onBecomingNoisy(monotonicMs = 8_020L))

        // Order 2: ACTION_AUDIO_BECOMING_NOISY arrives before AudioDeviceCallback removal.
        val second = AudioRouteTracker()
        second.seedInitial(listOf(headset))
        val lost2 = second.onBecomingNoisy(monotonicMs = 9_000L)
        assertNotNull(lost2)
        assertEquals(AudioRouteEvent.OUTPUT_LOST, lost2!!.event)
        assertEquals("11", lost2.routeId)
        assertEquals(AudioRoute.KIND_BLUETOOTH, lost2.routeType)
        assertNull(second.onDevicesRemoved(listOf(headset), monotonicMs = 9_030L))

        // Reconnecting an external output resets loss deduplication for future disconnects.
        val wired = AudioRoute("12", AudioRoute.KIND_WIRED)
        val ready = second.onDevicesAdded(listOf(wired), monotonicMs = 12_000L)
        assertNotNull(ready)
        assertEquals(AudioRouteEvent.OUTPUT_READY, ready!!.event)
        assertEquals("12", ready.routeId)
        val lostAgain = second.onDevicesRemoved(listOf(wired), monotonicMs = 15_000L)
        assertNotNull(lostAgain)
        assertEquals(AudioRouteEvent.OUTPUT_LOST, lostAgain!!.event)
        assertEquals("12", lostAgain.routeId)
    }

    @Test
    fun removingUnselectedDeviceDoesNotInterruptSelectedExternalRoute() {
        val routes = AudioRouteTracker()
        val headset = AudioRoute("30", AudioRoute.KIND_BLUETOOTH)
        val unselectedUsb = AudioRoute("99", AudioRoute.KIND_USB)
        routes.seedInitial(listOf(headset))

        assertNull(routes.onDevicesRemoved(listOf(unselectedUsb), monotonicMs = 6_000L))
        assertEquals(setOf(headset), routes.selected)
    }

    @Test
    fun unsolicitedNativePlaySuppressedInsideConnectWindowAndAllowedAtBoundaryOrFromPage() {
        val routes = AudioRouteTracker(connectSuppressMs = 2_000L)
        val car = AudioRoute("44", AudioRoute.KIND_BLUETOOTH)

        val ready = routes.onDevicesAdded(listOf(car), monotonicMs = 10_000L)
        assertNotNull(ready)
        assertEquals(AudioRouteEvent.OUTPUT_READY, ready!!.event)
        assertEquals("44", ready.routeId)
        assertEquals(10_000L, ready.monotonicMs)

        // Suppressed at 0 ms and 1999 ms after connect.
        assertTrue(routes.shouldSuppressNativePlay(monotonicMs = 10_000L))
        assertFalse(routes.allowPlay(monotonicMs = 10_000L, explicitFromPage = false))
        assertTrue(routes.shouldSuppressNativePlay(monotonicMs = 11_999L))
        assertFalse(routes.allowPlay(monotonicMs = 11_999L, explicitFromPage = false))

        // Allowed at exactly 2000 ms after connect.
        assertFalse(routes.shouldSuppressNativePlay(monotonicMs = 12_000L))
        assertTrue(routes.allowPlay(monotonicMs = 12_000L, explicitFromPage = false))

        // Explicit in-page Play is allowed even inside the 2000 ms window.
        val usb = AudioRoute("55", AudioRoute.KIND_USB)
        assertNotNull(routes.onDevicesAdded(listOf(usb), monotonicMs = 20_000L))
        assertFalse(routes.allowPlay(monotonicMs = 20_500L, explicitFromPage = false))
        assertTrue(routes.allowPlay(monotonicMs = 20_500L, explicitFromPage = true))
        assertFalse(routes.shouldSuppressNativePlay(monotonicMs = 20_600L))
    }

    @Test
    fun transientDuckingRestoresVolumeOnlyWhenUninterrupted() {
        val focus = AudioFocusRules(duckFactor = 0.25f)

        // Uninterrupted ducking during active playback restores previous volume on FOCUS_GAIN.
        val ducked = focus.onFocusChange(
            AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK,
            active = true,
            playing = true,
            currentVolume = 0.8f,
        )
        assertEquals(AudioFocusRules.Action.Duck(targetVolume = 0.2f, previousVolume = 0.8f), ducked)
        assertTrue(focus.isDucked)
        val restored = focus.onFocusChange(AudioFocusRules.FOCUS_GAIN, active = true, playing = true)
        assertEquals(AudioFocusRules.Action.RestoreVolume(0.8f), restored)
        assertFalse(focus.isDucked)

        // Call during ducking wins over ducking restore.
        val duckedBeforeCall = focus.onFocusChange(
            AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK,
            active = true,
            playing = true,
            currentVolume = 1.0f,
        )
        assertTrue(duckedBeforeCall is AudioFocusRules.Action.Duck)
        focus.onCallChanged(true)
        assertFalse(focus.isDucked)
        focus.onCallChanged(false)
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_GAIN, active = true, playing = false),
        )
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_GAIN, active = true, playing = true),
        )

        // Explicit pause during ducking wins over ducking restore.
        val duckedBeforePause = focus.onFocusChange(
            AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK,
            active = true,
            playing = true,
            currentVolume = 1.0f,
        )
        assertTrue(duckedBeforePause is AudioFocusRules.Action.Duck)
        focus.onUserPause()
        assertFalse(focus.isDucked)
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_GAIN, active = true, playing = true),
        )

        // Ducking does not activate when inactive, paused, or in a call.
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK, active = false, playing = true),
        )
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK, active = true, playing = false),
        )
        focus.onCallChanged(true)
        assertEquals(
            AudioFocusRules.Action.None,
            focus.onFocusChange(AudioFocusRules.FOCUS_LOSS_TRANSIENT_CAN_DUCK, active = true, playing = true),
        )
    }

    @Test
    fun staleSessionGenerationCallbacksAreIgnored() {
        val guard = MediaSessionGuard()
        assertFalse(guard.isCurrent(0L))

        val firstGen = guard.next()
        assertTrue(firstGen > 0L)
        assertTrue(guard.isCurrent(firstGen))

        var executed = 0
        assertTrue(guard.runIfCurrent(firstGen) { executed += 1 })
        assertEquals(1, executed)

        val secondGen = guard.next()
        assertTrue(secondGen > firstGen)
        assertFalse(guard.isCurrent(firstGen))
        assertTrue(guard.isCurrent(secondGen))
        assertFalse(guard.runIfCurrent(firstGen) { executed += 1 })
        assertEquals(1, executed)

        val invalidatedGen = guard.invalidate()
        assertTrue(invalidatedGen > secondGen)
        assertFalse(guard.isCurrent(secondGen))
        assertFalse(guard.isCurrent(invalidatedGen))
    }

    @Test
    fun routeEventJsonAndScriptContainStructuredFieldsAndEscapeSpecialCharacters() {
        val event = AudioRouteEvent(
            event = AudioRouteEvent.OUTPUT_READY,
            routeId = "bt-77",
            routeType = AudioRoute.KIND_BLUETOOTH,
            routeIds = listOf("bt-77"),
            monotonicMs = 12_345L,
        )
        val json = MediaRules.routeEventJson(event)
        assertTrue(json.contains("\"event\":\"audio-output-ready\""))
        assertTrue(json.contains("\"type\":\"audio-output-ready\""))
        assertTrue(json.contains("\"routeId\":\"bt-77\""))
        assertTrue(json.contains("\"routeType\":\"bluetooth\""))
        assertTrue(json.contains("\"routeIds\":[\"bt-77\"]"))
        assertTrue(json.contains("\"monotonicMs\":12345"))

        val script = MediaRules.routeEventScript(event)
        assertTrue(script.startsWith("window.__moquiMediaRoute && window.__moquiMediaRoute("))

        val escaped = MediaRules.routeEventJson(
            AudioRouteEvent(
                event = AudioRouteEvent.OUTPUT_READY,
                routeId = "a\"b</script>",
                routeType = AudioRoute.KIND_USB,
                routeIds = listOf("a\"b</script>"),
                monotonicMs = 1L,
            ),
        )
        assertFalse(escaped.contains("</script>"))
        assertTrue(escaped.contains("\\u003c/script\\u003e"))
    }
}
