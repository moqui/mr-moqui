// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.media.session.PlaybackState

/** The rules of [MediaPlayback] that need no Android (MediaRulesTest). */
internal object MediaRules {
    /**
     * The page's media elements pause at once. The page hears "pause" too, but a busy page can answer late, and
     * the sound must not go to the phone's speaker meanwhile.
     */
    const val PAUSE_PAGE_MEDIA =
        "document.querySelectorAll('audio,video').forEach(function (m) { try { m.pause() } catch (e) {} })"

    /**
     * The session's actions: what a car (Bluetooth AVRCP), a headset and the system's media controls can send.
     * Next and Previous only when the page has a list (the system's controls show the buttons from these).
     */
    fun actions(hasNext: Boolean, hasPrevious: Boolean): Long {
        var actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
            PlaybackState.ACTION_STOP or PlaybackState.ACTION_SEEK_TO or PlaybackState.ACTION_FAST_FORWARD or
            PlaybackState.ACTION_REWIND
        if (hasNext) actions = actions or PlaybackState.ACTION_SKIP_TO_NEXT
        if (hasPrevious) actions = actions or PlaybackState.ACTION_SKIP_TO_PREVIOUS
        return actions
    }
}

/**
 * This app's calls pause the media, and their end plays it again. A lost output (the headphones or the car went
 * away) cancels that play: the end of the call must not start the media on the phone's speaker.
 */
internal class MediaCallPause {
    private var inCall = false
    /** The media was playing when this app's call paused it: it plays again when the call is over. */
    private var pausedForCall = false

    /** This app's calls changed: the page's action ("pause" or "play"), or null. */
    fun callsChanged(busy: Boolean, active: Boolean, playing: Boolean): String? {
        if (busy == inCall) return null
        inCall = busy
        if (busy) {
            if (!active || !playing) return null
            pausedForCall = true
            return "pause"
        }
        if (!pausedForCall) return null
        pausedForCall = false
        return if (active && !playing) "play" else null
    }

    /** The user played the media during the call, the media stopped, or its output went away: no play after the call. */
    fun forget() { pausedForCall = false }
}
