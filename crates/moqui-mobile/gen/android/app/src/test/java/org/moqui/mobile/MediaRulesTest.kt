// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.media.session.PlaybackState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaRulesTest {
    private fun has(actions: Long, action: Long) = actions and action == action

    @Test
    fun aCarOrAHeadsetCanPlayPauseSeekAndSkip() {
        val all = MediaRules.actions(hasNext = true, hasPrevious = true)
        for (action in listOf(PlaybackState.ACTION_PLAY, PlaybackState.ACTION_PAUSE, PlaybackState.ACTION_PLAY_PAUSE,
            PlaybackState.ACTION_STOP, PlaybackState.ACTION_SEEK_TO, PlaybackState.ACTION_SKIP_TO_NEXT,
            PlaybackState.ACTION_SKIP_TO_PREVIOUS)) assertTrue("action $action", has(all, action))
        val one = MediaRules.actions(hasNext = false, hasPrevious = false)
        assertTrue(has(one, PlaybackState.ACTION_PLAY_PAUSE))
        assertEquals(0L, one and PlaybackState.ACTION_SKIP_TO_NEXT)
        assertEquals(0L, one and PlaybackState.ACTION_SKIP_TO_PREVIOUS)
    }

    @Test
    fun theOutputsLossPausesEachMediaElementOfThePage() {
        assertTrue(MediaRules.PAUSE_PAGE_MEDIA.contains("querySelectorAll('audio,video')"))
        assertTrue(MediaRules.PAUSE_PAGE_MEDIA.contains("m.pause()"))
    }

    @Test
    fun aCallPausesTheMediaAndItsEndPlaysItAgain() {
        val calls = MediaCallPause()
        assertEquals("pause", calls.callsChanged(busy = true, active = true, playing = true))
        assertEquals("play", calls.callsChanged(busy = false, active = true, playing = false))
    }

    @Test
    fun theEndOfACallDoesNotPlayAfterTheOutputWentAway() {
        // the car disconnects during a call: the end of the call must not start the media on the phone's speaker
        val calls = MediaCallPause()
        assertEquals("pause", calls.callsChanged(busy = true, active = true, playing = true))
        calls.forget()
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
    }

    @Test
    fun aCallDoesNotPlayMediaThatWasPaused() {
        val calls = MediaCallPause()
        assertNull(calls.callsChanged(busy = true, active = true, playing = false))
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
        assertNull(calls.callsChanged(busy = false, active = true, playing = false))
    }
}
