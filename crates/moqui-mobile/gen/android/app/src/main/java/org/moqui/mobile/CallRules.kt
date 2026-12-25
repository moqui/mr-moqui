// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

/**
 * The decisions of [CallManager] that need no Android, so they are unit-tested on the JVM (src/test, CallRulesTest).
 */
object CallRules {
    /** A ring with no time of its own rings this long. */
    const val DEFAULT_RING_MS = 45_000L

    /** An answered call whose page has not joined it by then is ended here (encrypted on an old WebView, offline, not
     *  this account's...), so the phone is not left "in a call". */
    const val JOIN_WATCHDOG_MS = 30_000L

    /** The same while the page's question for the camera or the microphone is open (Android asks for the unlock first
     *  on a locked phone): the person has this long to answer it. */
    const val ASK_WATCHDOG_MS = 120_000L

    /** The longest a ring rings, whatever its push says (the server's longest is minutes too). */
    const val RING_MAX_MS = 5 * 60_000L

    /** A ring this long past the server's end of it is over whatever time it says is left; an end farther than this from
     *  the phone's clock says nothing, as that clock is wrong or the ring is late. */
    const val RING_LATE_MS = 10 * 60_000L

    /** How long a ring's end is remembered, for a `ringEnded` that comes before its ring. */
    const val ENDED_MEMORY_MS = 120_000L

    /** The same for a call that is over for everyone: past [RING_LATE_MS] and [RING_MAX_MS] a ring of it is late. */
    const val OVER_MEMORY_MS = 30 * 60_000L

    /**
     * How long a ring's end for [reason] keeps a ring of that call from being shown. A call that is over (`ended`) rings
     * no more. After any other end the user may be called into it again: such an end counts only for the ring it came
     * before, so not at all for a call that [rang] here.
     */
    fun endedMemory(reason: String, rang: Boolean): Long = when {
        reason == "ended" -> OVER_MEMORY_MS
        rang -> 0L
        else -> ENDED_MEMORY_MS
    }

    /**
     * When a ring received at [now] ends: from `ringSeconds`, the time left when the server sent it (so the phone's
     * clock does not count), else from the server's `expiresAt`, else after [DEFAULT_RING_MS]; at most [RING_MAX_MS]. At
     * or before [now] it is over already.
     *
     * [clockOffset] is how far the server's clock was ahead of the phone's when it last answered (`Native.clockOffset`),
     * null when that is not known. A ring whose `expiresAt` is [RING_LATE_MS] past is over: a push that comes late or
     * again. It has to be past by the server's clock and by the phone's own, which may have been set since, so a phone
     * with a wrong clock rings; with no offset known no ring is late.
     */
    fun expiresAt(now: Long, ringSeconds: String?, expiresAt: String?, clockOffset: Long? = null): Long {
        val end = expiresAt?.toLongOrNull()?.takeIf { it > 0 }
        if (end != null && clockOffset != null && end < now - RING_LATE_MS && end < now + clockOffset - RING_LATE_MS) return now
        val left = ringSeconds?.toLongOrNull()?.takeIf { it >= 0 }
        if (left != null) return now + minOf(left, RING_MAX_MS / 1000) * 1000
        val here = end?.minus(clockOffset ?: 0L)?.takeIf { it in (now - RING_LATE_MS)..(now + RING_LATE_MS) }
        return minOf(here ?: (now + DEFAULT_RING_MS), now + RING_MAX_MS)
    }

    /**
     * Whether the server's `ringEnded` with [reason] ends the call here: a ringing one always; one answered here and
     * joined by the page only when the call ended; one answered here and not joined yet unless it was answered (an end
     * the server sends the user's other devices).
     */
    fun ringEndedEnds(answered: Boolean, joined: Boolean, reason: String): Boolean = when {
        !answered -> true
        joined -> reason == "ended"
        else -> reason != "answered"
    }

    /** How long an answered call may wait for its page to join, by whether a question to the person is open. */
    fun joinWait(asking: Boolean): Long = if (asking) ASK_WATCHDOG_MS else JOIN_WATCHDOG_MS

    /** Whether an answered call the page has not joined is given up at [now] ([asking]: [joinWait]). */
    fun watchdogEnds(answered: Boolean, joined: Boolean, answeredAt: Long, now: Long, asking: Boolean = false): Boolean =
        answered && !joined && now - answeredAt >= joinWait(asking)

    /** What an Answer does once Android's question for the camera or the microphone is answered ([afterAsked]). */
    enum class Asked { ANSWER, ANSWER_SOUND, OVER, RING }

    /**
     * After the question an Answer asked: the call it was pressed for is answered by itself while it [rings] (with
     * sound alone when a [video] call's camera was refused), the person is told when the call was over by then, and a
     * question Android took back ([cancelled]: nobody answered it) leaves the ring as it was.
     */
    fun afterAsked(rings: Boolean, cancelled: Boolean, video: Boolean, cameraAllowed: Boolean): Asked = when {
        !rings -> Asked.OVER
        cancelled -> Asked.RING
        video && !cameraAllowed -> Asked.ANSWER_SOUND
        else -> Asked.ANSWER
    }

    /**
     * The call the ring screen shows: [shown] while it is one of those that ring ([ringing], the oldest first), else the
     * first that does. Null: none rings.
     */
    fun ringShown(shown: String?, ringing: List<String>): String? = shown?.takeIf { it in ringing } ?: ringing.firstOrNull()

    /** How long the ring screen's buttons take no press once it shows another call. */
    const val RING_CHANGED_MS = 1_000L

    /**
     * Until when the ring screen's Answer and Decline take no press, as it draws the call [shown] at [now] where it drew
     * [drawn] (null: nothing): a press meant for the call before must not be the next one's. [until] is the time as it was,
     * which a redraw of the same call keeps.
     */
    fun ringPressFrom(drawn: String?, shown: String, now: Long, until: Long): Long = when (drawn) {
        null -> 0L
        shown -> until
        else -> now + RING_CHANGED_MS
    }

    /**
     * Whether the page's own question for [wanted] is answered No without asking again: a permission the person has just
     * refused at this call's Answer ([refused]), until the page has joined the call.
     */
    fun refusedAtAnswer(refused: Collection<String>, joined: Boolean, wanted: Collection<String>): Boolean =
        !joined && wanted.any { it in refused }

    /** Whether a link with [linkId] and [linkNonce] is the one made for the call [callId] answered here ([callNonce]). */
    fun ownsLink(linkId: String?, linkNonce: String?, callId: String, callNonce: String?, answered: Boolean): Boolean =
        answered && callNonce != null && linkNonce == callNonce && linkId == callId

    // ---- audio, the screen at the ear, picture-in-picture, the service (plans/archive/Comms-Messaging.md §8.2, §8.3 item 5) ----

    const val EARPIECE = "earpiece"
    const val SPEAKER = "speaker"
    const val BLUETOOTH = "bluetooth"
    const val WIRED = "wired"

    /** The routes in the order the page's menu lists them. */
    val ROUTES = listOf(EARPIECE, SPEAKER, WIRED, BLUETOOTH)

    /**
     * The route a call goes to by itself, when the user has not chosen one in it: a headset (Bluetooth or wired) that
     * Telecom took stays, and one that is there takes the call (at a call's start Telecom may name the earpiece before
     * Bluetooth's audio is up); else the speaker for a video call, the earpiece for a voice call (the speaker where the
     * phone has no earpiece). Null: no change.
     */
    fun defaultRoute(video: Boolean, available: Collection<String>, current: String?, chosen: Boolean): String? {
        if (chosen) return null
        if (current == BLUETOOTH || current == WIRED) return null
        val headset = listOf(BLUETOOTH, WIRED).firstOrNull { it in available }
        val wanted = headset ?: if (video) SPEAKER else if (EARPIECE in available) EARPIECE else SPEAKER
        return wanted.takeIf { it != current && it in available }
    }

    /**
     * After a headset comes or goes: a new headset takes the call at once (Telecom's own), and when the one in use goes
     * the call falls back to the default of its kind, whatever the user chose before.
     */
    fun afterRoutesChanged(video: Boolean, before: Collection<String>, now: Collection<String>, current: String?): String? {
        val added = now.filter { it !in before && (it == BLUETOOTH || it == WIRED) }
        if (added.isNotEmpty()) return added.first().takeIf { it != current }
        if (current != null && current !in now) return defaultRoute(video, now, null, false)
        return null
    }

    /** The screen goes off at the ear: a voice call on the earpiece, with its call screen showing in the app in front. */
    fun proximityWanted(inCall: Boolean, video: Boolean, route: String?, screenInFront: Boolean): Boolean =
        inCall && !video && route == EARPIECE && screenInFront

    /**
     * Whether Telecom may hold a call: not the call the app is in while another is on hold (the page holds one call at a
     * time, and would refuse); a held call, or one with none held, may.
     */
    fun holdable(anotherHeld: Boolean, held: Boolean): Boolean = held || !anotherHeld

    /**
     * Whether the call screen goes at an `offScreen` with [token] (its mount's), the screen shown last having [shown]:
     * not for an older mount's (a newer screen is up); one with no token (the host's own, leaving for a server page)
     * always.
     */
    fun screenGoes(token: Long?, shown: Long): Boolean = token == null || token >= shown

    /** Whether Telecom's mute report is told to the page: not its first, which is the call's own state at its start. */
    fun muteTold(first: Boolean): Boolean = !first

    /**
     * The route the user chose for a call, asked again when it is the app's call again (a Swap, back from hold): when
     * Telecom still offers it and does not use it now. Null: nothing to ask.
     */
    fun chosenAgain(chosen: String?, available: Collection<String>, current: String?): String? =
        chosen?.takeIf { it in available && it != current }

    /** The picture-in-picture window stays while a joined call remains (one on hold too); it goes with the last. */
    fun pipStays(joinedCalls: Int): Boolean = joinedCalls > 0

    /** A video call, in the app and on its call screen, goes to picture-in-picture when the user leaves the app. */
    fun pipWanted(inCall: Boolean, video: Boolean, onCallScreen: Boolean): Boolean = inCall && video && onCallScreen

    /**
     * The foreground service's types: `phoneCall` always; `microphone` once the app is in a call with the microphone
     * allowed, and `camera` too for a video call with the camera allowed, so the call keeps its media when the app is
     * left (a ring alone has neither: Android does not let a service started from the background have them).
     */
    fun serviceTypes(inCall: Boolean, video: Boolean, micAllowed: Boolean, cameraAllowed: Boolean): List<String> {
        val types = mutableListOf("phoneCall")
        if (inCall && micAllowed) types.add("microphone")
        if (inCall && video && cameraAllowed) types.add("camera")
        return types
    }

    // ---- the phone's dialer and contacts (plans/archive/Comms-Messaging.md §9.1, §9.2; DialAccount, PhoneBook) ----

    /** How long a number handed over from the phone's dialer may be taken (Rust's `dial::LINK_MS`). */
    const val DIAL_LINK_MS = 120_000L

    /**
     * The check's state of the calling account: `off` (not registered), `on` (Telecom says the user turned it on, or,
     * where the app may not read that, a number came through it), `disabled` (Telecom says it is not turned on) or
     * `registered` (registered, and whether it is on is not known: Android 12 to 14 without `READ_PHONE_NUMBERS`, and no
     * number came through it yet). [enabled] is Telecom's answer, null where the app may not read it.
     */
    fun dialAccountState(registered: Boolean, used: Boolean, enabled: Boolean? = null): String = when {
        !registered -> "off"
        enabled == true -> "on"
        enabled == false -> "disabled"
        used -> "on"
        else -> "registered"
    }

    /** The first and last Android versions on which Telecom tells an app its own account only with `READ_PHONE_NUMBERS`. */
    const val DIAL_READ_NEEDS_NUMBERS_FROM = 31
    const val DIAL_READ_NEEDS_NUMBERS_TO = 34

    /**
     * How the app reads whether its calling account is on, on Android [sdk] (AOSP Telecom, `TelecomServiceImpl`):
     * `registered` (`getRegisteredPhoneAccounts`, Android 15+: an app's own accounts, the disabled too, with no
     * permission), `account` (`getPhoneAccount`: with no permission before Android 12; on 12 to 14, for an app that targets
     * 12+, only with `READ_PHONE_NUMBERS` or as the default dialer) or null (not readable: Telecom would refuse).
     */
    fun dialAccountRead(sdk: Int, numbersGranted: Boolean, defaultDialer: Boolean): String? = when {
        sdk > DIAL_READ_NEEDS_NUMBERS_TO -> "registered"
        sdk < DIAL_READ_NEEDS_NUMBERS_FROM -> "account"
        numbersGranted || defaultDialer -> "account"
        else -> null
    }

    /**
     * Whether the check's fix asks for `READ_PHONE_NUMBERS` (behind a dialog that says why) before it opens Calling
     * accounts: only where Telecom needs it to tell the app its own account (Android 12 to 14), not when granted, and
     * only while Android still asks (its question never shown, the reason dialog left without Continue counting as not
     * asked; or asked once and refused: the rationale).
     */
    fun askPhoneNumbers(sdk: Int, granted: Boolean, askedBefore: Boolean, rationale: Boolean): Boolean =
        sdk in DIAL_READ_NEEDS_NUMBERS_FROM..DIAL_READ_NEEDS_NUMBERS_TO && !granted && (!askedBefore || rationale)

    /** A dialed number as a notification shows it: its digits, `+`, `*` and `#` only, at most 32. */
    fun dialShown(number: String): String = number.filter { it.isDigit() || it == '+' || it == '*' || it == '#' }.take(32)

    /**
     * A contact's number as the app takes it: the phone's E.164 form when it has one, else the number as stored with its
     * spaces, dashes, dots and brackets dropped (the server reads it by the deployment's rules), when it is 3 to 20 digits
     * with at most a leading `+`. Null: not a number to call or text.
     */
    fun contactNumber(normalized: String?, raw: String?): String? {
        val e164 = normalized?.trim()
        if (e164 != null && Regex("^\\+[0-9]{5,15}$").matches(e164)) return e164
        val plain = raw?.trim()?.filterNot { it == ' ' || it == '-' || it == '.' || it == '(' || it == ')' } ?: return null
        return plain.takeIf { Regex("^\\+?[0-9]{3,20}$").matches(it) }
    }

    /** Whether the phone's contacts are searched for [term]: two characters or more, at most 100. */
    fun contactSearchable(term: String): Boolean = term.trim().length in 2..100

    /**
     * Whether the contacts permission is asked now: not when it is granted, never twice by the app itself (a search is
     * its first use; the notification check asks again on the user's tap).
     */
    fun askContacts(granted: Boolean, askedBefore: Boolean): Boolean = !granted && !askedBefore
}
