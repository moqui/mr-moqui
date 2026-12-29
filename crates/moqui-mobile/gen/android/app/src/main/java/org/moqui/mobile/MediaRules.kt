// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Notification
import android.media.session.PlaybackState

/** The rules of [MediaPlayback] that need no Android runtime (MediaRulesTest). */
internal object MediaRules {
    /**
     * Pauses the page's media elements at once. The page receives "pause" as well, but a busy page can answer late,
     * and audio must not fall back to the device's built-in speaker meanwhile.
     */
    const val PAUSE_PAGE_MEDIA =
        "document.querySelectorAll('audio,video').forEach(function (m) { try { m.pause() } catch (e) {} })"

    /** Android's setting whether the lock screen shows what is private in notifications: 1 or 0, and 0 when it is not set. */
    const val LOCK_SCREEN_ALLOWS = "lock_screen_allow_private_notifications"

    /** Whether the person hides what is private on the lock screen: for every app, or for the channel of [visibility]. */
    fun hidesOnLockScreen(allowed: Int, visibility: Int?): Boolean =
        allowed == 0 || visibility == Notification.VISIBILITY_PRIVATE || visibility == Notification.VISIBILITY_SECRET

    /** Restores any media element volume that was transiently ducked by [duckPageMediaScript]. */
    const val RESTORE_PAGE_MEDIA_VOLUME =
        "(function(){document.querySelectorAll('audio,video').forEach(function(m){try{" +
            "if(typeof m.__moquiUnduckedVolume==='number'){m.volume=Math.max(0,Math.min(1,m.__moquiUnduckedVolume));" +
            "delete m.__moquiUnduckedVolume;}}catch(e){}});})()"

    /** Ducks each page media element by [factor] in `0..1`, saving its pre-duck volume once. */
    fun duckPageMediaScript(factor: Float): String {
        val clamped = factor.coerceIn(0f, 1f)
        return "(function(f){document.querySelectorAll('audio,video').forEach(function(m){try{" +
            "if(typeof m.__moquiUnduckedVolume!=='number'){m.__moquiUnduckedVolume=m.volume;}" +
            "m.volume=Math.max(0,Math.min(1,m.__moquiUnduckedVolume*f));}catch(e){}});})($clamped)"
    }

    /**
     * The session's actions: what a car (Bluetooth AVRCP), a headset and the system's media controls can send.
     * Next and Previous are included only when the page has a queue item in that direction.
     */
    fun actions(hasNext: Boolean, hasPrevious: Boolean): Long {
        var actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
            PlaybackState.ACTION_STOP or PlaybackState.ACTION_SEEK_TO or PlaybackState.ACTION_FAST_FORWARD or
            PlaybackState.ACTION_REWIND
        if (hasNext) actions = actions or PlaybackState.ACTION_SKIP_TO_NEXT
        if (hasPrevious) actions = actions or PlaybackState.ACTION_SKIP_TO_PREVIOUS
        return actions
    }

    /** Serializes [event] as a structured JSON object for the WebView bridge. */
    fun routeEventJson(event: AudioRouteEvent): String {
        val ids = event.routeIds.joinToString(prefix = "[", postfix = "]") { jsonString(it) }
        return buildString {
            append("{\"event\":")
            append(jsonString(event.event))
            append(",\"type\":")
            append(jsonString(event.event))
            append(",\"routeId\":")
            append(jsonString(event.routeId))
            append(",\"routeType\":")
            append(jsonString(event.routeType))
            append(",\"routeIds\":")
            append(ids)
            append(",\"monotonicMs\":")
            append(event.monotonicMs)
            append('}')
        }
    }

    /** Returns the WebView script that delivers [event] through `window.__moquiMediaRoute`. */
    fun routeEventScript(event: AudioRouteEvent): String =
        "window.__moquiMediaRoute && window.__moquiMediaRoute(${routeEventJson(event)})"

    private fun jsonString(value: String): String = buildString(value.length + 2) {
        append('"')
        for (ch in value) {
            when (ch) {
                '\\' -> append("\\\\")
                '"' -> append("\\\"")
                '\b' -> append("\\b")
                '\u000C' -> append("\\f")
                '\n' -> append("\\n")
                '\r' -> append("\\r")
                '\t' -> append("\\t")
                '<' -> append("\\u003c")
                '>' -> append("\\u003e")
                '\u2028' -> append("\\u2028")
                '\u2029' -> append("\\u2029")
                else -> if (ch.code < 0x20) {
                    append("\\u")
                    append(ch.code.toString(16).padStart(4, '0'))
                } else {
                    append(ch)
                }
            }
        }
        append('"')
    }
}

/**
 * Coordinates app calls with background media playback.
 *
 * When a call starts while media is active and playing, playback pauses and any pending auto-resume is cleared.
 * By default ([resumeAfterCall] = false), ending a call stays silent until an explicit user Play action.
 * If [resumeAfterCall] is explicitly enabled, any audio focus loss, output route loss, explicit user pause, or
 * session stop cancels the pending resume so no stale resume can fire.
 */
internal class MediaCallPause(private val resumeAfterCall: Boolean = false) {
    private var inCall = false
    private var pausedForCall = false

    val isInCall: Boolean get() = inCall
    val hasPendingResume: Boolean get() = pausedForCall

    /** Call state changed: returns the page action (`"pause"`, `"play"` when opted in, or `null`). */
    fun callsChanged(busy: Boolean, active: Boolean, playing: Boolean): String? {
        if (busy == inCall) return null
        inCall = busy
        if (busy) {
            pausedForCall = false
            if (!active || !playing) return null
            if (resumeAfterCall) pausedForCall = true
            return "pause"
        }
        val shouldResume = pausedForCall && resumeAfterCall
        pausedForCall = false
        return if (shouldResume && active && !playing) "play" else null
    }

    /** Audio focus was lost: cancel any pending post-call resume. */
    fun focusLost() {
        pausedForCall = false
    }

    /** Audio output route was lost: cancel any pending post-call resume. */
    fun routeLost() {
        pausedForCall = false
    }

    /** The user explicitly paused playback: cancel any pending post-call resume. */
    fun userPaused() {
        pausedForCall = false
    }

    /** Playback stopped or the user intervened: cancel any pending post-call resume. */
    fun forget() {
        pausedForCall = false
    }
}

/**
 * Monotonic session generation guard.
 *
 * Advancing [generation] on session start and invalidating on session stop ensures stale asynchronous callbacks
 * (delayed route-ready notifications, artwork loads, deferred audio focus callbacks) from an earlier generation
 * are ignored.
 */
internal class MediaSessionGuard(initialGeneration: Long = 0L) {
    private var current: Long = initialGeneration
    private var active: Boolean = false

    val generation: Long get() = current

    /** Starts a new active session generation and returns its monotonic token. */
    fun next(): Long {
        current += 1L
        active = true
        return current
    }

    /** Invalidates the current generation when a session stops so no earlier token remains valid. */
    fun invalidate(): Long {
        current += 1L
        active = false
        return current
    }

    /** Returns true only while active and [token] matches the current [generation]. */
    fun isCurrent(token: Long): Boolean = active && token > 0L && token == current

    /** Runs [block] only when [token] matches the current active generation; returns true if executed. */
    inline fun runIfCurrent(token: Long, block: () -> Unit): Boolean {
        if (!isCurrent(token)) return false
        block()
        return true
    }
}

/**
 * Audio focus and transient ducking rules for background media playback.
 *
 * Transient ducking ([FOCUS_LOSS_TRANSIENT_CAN_DUCK], such as navigation prompts) lowers volume only while playback
 * is active, playing, and not in a call. Volume is restored on [FOCUS_GAIN] only if playback stayed uninterrupted
 * with no call, explicit pause, output route loss, or stronger focus loss. Calls and explicit pauses always win
 * over ducking and resume.
 */
internal class AudioFocusRules(private val duckFactor: Float = DEFAULT_DUCK_FACTOR) {
    companion object {
        const val FOCUS_GAIN = 1
        const val FOCUS_LOSS = -1
        const val FOCUS_LOSS_TRANSIENT = -2
        const val FOCUS_LOSS_TRANSIENT_CAN_DUCK = -3
        const val DEFAULT_DUCK_FACTOR = 0.2f
    }

    sealed class Action {
        object None : Action()
        data class Duck(val targetVolume: Float, val previousVolume: Float) : Action()
        data class RestoreVolume(val volume: Float) : Action()
        object Pause : Action()
    }

    private var ducked = false
    private var previousVolume: Float? = null
    private var inCall = false
    private var interrupted = false

    val isDucked: Boolean get() = ducked

    fun onCallChanged(busy: Boolean) {
        inCall = busy
        if (busy) cancelDucking()
    }

    fun onUserPause() {
        cancelDucking()
    }

    fun onRouteLost() {
        cancelDucking()
    }

    fun onSessionStop() {
        ducked = false
        previousVolume = null
        interrupted = false
    }

    private fun cancelDucking() {
        ducked = false
        previousVolume = null
        interrupted = true
    }

    fun onFocusChange(
        focusChange: Int,
        active: Boolean,
        playing: Boolean,
        currentVolume: Float = 1f,
    ): Action {
        val safeVolume = currentVolume.coerceIn(0f, 1f)
        return when (focusChange) {
            FOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                if (!active || !playing || inCall) return Action.None
                if (ducked) {
                    val saved = previousVolume ?: safeVolume
                    return Action.Duck((saved * duckFactor).coerceIn(0f, saved), saved)
                }
                ducked = true
                previousVolume = safeVolume
                interrupted = false
                Action.Duck((safeVolume * duckFactor).coerceIn(0f, safeVolume), safeVolume)
            }
            FOCUS_GAIN -> {
                val wasDucked = ducked
                val restoreTo = previousVolume
                val wasInterrupted = interrupted
                ducked = false
                previousVolume = null
                interrupted = false
                if (wasDucked && !wasInterrupted && active && playing && !inCall && restoreTo != null) {
                    Action.RestoreVolume(restoreTo)
                } else {
                    Action.None
                }
            }
            FOCUS_LOSS, FOCUS_LOSS_TRANSIENT -> {
                cancelDucking()
                if (active && playing) Action.Pause else Action.None
            }
            else -> Action.None
        }
    }
}

/**
 * A generic audio output route with a stable non-empty [id] (`routeId`) and normalized [kind] (`routeType`).
 */
internal data class AudioRoute(val id: String, val kind: String) {
    init {
        require(id.isNotBlank()) { "AudioRoute.id must not be blank" }
    }

    val routeId: String get() = id
    val routeType: String get() = kind

    val isExternal: Boolean
        get() = kind == KIND_BLUETOOTH || kind == KIND_WIRED || kind == KIND_USB

    companion object {
        const val KIND_BLUETOOTH = "bluetooth"
        const val KIND_WIRED = "wired"
        const val KIND_USB = "usb"
        const val KIND_SPEAKER = "speaker"
        const val KIND_OTHER = "other"

        fun normalizeKind(raw: String?): String = when (raw?.trim()?.lowercase()) {
            KIND_BLUETOOTH -> KIND_BLUETOOTH
            KIND_WIRED -> KIND_WIRED
            KIND_USB -> KIND_USB
            KIND_SPEAKER -> KIND_SPEAKER
            else -> KIND_OTHER
        }

        fun of(id: String, rawKind: String?): AudioRoute = AudioRoute(id.trim(), normalizeKind(rawKind))
    }
}

/** Structured audio route transition event delivered to the WebView bridge. */
internal data class AudioRouteEvent(
    val event: String,
    val routeId: String,
    val routeType: String,
    val routeIds: List<String>,
    val monotonicMs: Long,
) {
    companion object {
        const val OUTPUT_READY = "audio-output-ready"
        const val OUTPUT_LOST = "audio-output-lost"
    }
}

/**
 * Pure-Kotlin audio output route state machine.
 *
 * Tracks [selected] output routes, emits deduplicated [AudioRouteEvent.OUTPUT_LOST] when the last external output
 * disconnects (including deduplication with `ACTION_AUDIO_BECOMING_NOISY`), preserves continuity on direct external
 * route transfer (headset to car Bluetooth) without emitting output-lost, ignores removal of unselected devices,
 * and suppresses unsolicited native `"play"` commands inside [connectSuppressMs] after an external route connects
 * while keeping explicit in-page Play allowed.
 */
internal class AudioRouteTracker(
    private val connectSuppressMs: Long = DEFAULT_CONNECT_SUPPRESS_MS,
) {
    companion object {
        const val DEFAULT_CONNECT_SUPPRESS_MS = 2_000L
    }

    private val selectedRoutes = LinkedHashSet<AudioRoute>()
    private var lostEmitted = false
    private var lastExternalConnectMs: Long? = null

    /** Snapshot of currently tracked selected routes. */
    val selected: Set<AudioRoute> get() = selectedRoutes.toSet()

    /** Seeds already-connected routes on startup without emitting an event or suppressing play. */
    fun seedInitial(initial: Collection<AudioRoute>) {
        selectedRoutes.clear()
        val seenIds = HashSet<String>()
        for (route in initial) {
            if (seenIds.add(route.id)) {
                selectedRoutes.add(route)
            }
        }
        lostEmitted = false
        lastExternalConnectMs = null
    }

    /** Replaces the selected route set atomically (handles direct external route transfer without speaker fallback). */
    fun updateSelected(nextSelected: Set<AudioRoute>, monotonicMs: Long): AudioRouteEvent? {
        val prevExternal = selectedRoutes.filter { it.isExternal }
        val dedupedNext = LinkedHashSet<AudioRoute>()
        val seenIds = HashSet<String>()
        for (route in nextSelected) {
            if (seenIds.add(route.id)) {
                dedupedNext.add(route)
            }
        }
        val nextExternal = dedupedNext.filter { it.isExternal }
        val prevExternalIds = prevExternal.map { it.id }.toSet()
        val nextExternalIds = nextExternal.map { it.id }.toSet()
        val addedExternal = nextExternal.filter { it.id !in prevExternalIds }
        val removedExternal = prevExternal.filter { it.id !in nextExternalIds }

        selectedRoutes.clear()
        selectedRoutes.addAll(dedupedNext)

        if (addedExternal.isNotEmpty()) {
            lostEmitted = false
            lastExternalConnectMs = monotonicMs
            val primary = addedExternal.last()
            return AudioRouteEvent(
                event = AudioRouteEvent.OUTPUT_READY,
                routeId = primary.routeId,
                routeType = primary.routeType,
                routeIds = nextExternal.map { it.routeId },
                monotonicMs = monotonicMs,
            )
        }
        if (prevExternal.isNotEmpty() && nextExternal.isEmpty()) {
            if (lostEmitted) return null
            lostEmitted = true
            val lost = removedExternal.lastOrNull() ?: prevExternal.last()
            return AudioRouteEvent(
                event = AudioRouteEvent.OUTPUT_LOST,
                routeId = lost.routeId,
                routeType = lost.routeType,
                routeIds = emptyList(),
                monotonicMs = monotonicMs,
            )
        }
        return null
    }

    /** Records newly connected output devices. */
    fun onDevicesAdded(added: Collection<AudioRoute>, monotonicMs: Long): AudioRouteEvent? {
        if (added.isEmpty()) return null
        val next = LinkedHashSet<AudioRoute>(selectedRoutes)
        val addedById = added.associateBy { it.id }
        next.removeAll { it.id in addedById }
        for (route in added) {
            next.add(route)
        }
        return updateSelected(next, monotonicMs)
    }

    /** Records disconnected output devices; ignores devices that were not selected. */
    fun onDevicesRemoved(removed: Collection<AudioRoute>, monotonicMs: Long): AudioRouteEvent? {
        if (removed.isEmpty()) return null
        val removedIds = removed.map { it.id }.toSet()
        if (selectedRoutes.none { it.id in removedIds }) return null
        val next = LinkedHashSet(selectedRoutes.filterNot { it.id in removedIds })
        return updateSelected(next, monotonicMs)
    }

    /**
     * Handles `ACTION_AUDIO_BECOMING_NOISY`. Deduplicated with [onDevicesRemoved] / [updateSelected] so only one
     * [AudioRouteEvent.OUTPUT_LOST] event is emitted for a given disconnect.
     */
    fun onBecomingNoisy(monotonicMs: Long): AudioRouteEvent? {
        if (lostEmitted) return null
        val prevExternal = selectedRoutes.filter { it.isExternal }
        lostEmitted = true
        selectedRoutes.removeAll { it.isExternal }
        val lost = prevExternal.lastOrNull()
        return AudioRouteEvent(
            event = AudioRouteEvent.OUTPUT_LOST,
            routeId = lost?.routeId ?: "",
            routeType = lost?.routeType ?: AudioRoute.KIND_OTHER,
            routeIds = emptyList(),
            monotonicMs = monotonicMs,
        )
    }

    /** Returns true when an unsolicited native `"play"` should be suppressed after a recent external route connect. */
    fun shouldSuppressNativePlay(monotonicMs: Long): Boolean {
        val connectedAt = lastExternalConnectMs ?: return false
        if (connectSuppressMs <= 0L) return false
        val elapsed = monotonicMs - connectedAt
        return elapsed in 0L until connectSuppressMs
    }

    /**
     * Evaluates whether a play request is allowed at [monotonicMs]. Explicit in-page Play is always allowed and
     * clears any connect suppression window; unsolicited native play is blocked inside `[0, connectSuppressMs)`.
     */
    fun allowPlay(monotonicMs: Long, explicitFromPage: Boolean): Boolean {
        if (explicitFromPage) {
            lastExternalConnectMs = null
            return true
        }
        return !shouldSuppressNativePlay(monotonicMs)
    }

    /** Clears all tracked route state. */
    fun reset() {
        selectedRoutes.clear()
        lostEmitted = false
        lastExternalConnectMs = null
    }
}
