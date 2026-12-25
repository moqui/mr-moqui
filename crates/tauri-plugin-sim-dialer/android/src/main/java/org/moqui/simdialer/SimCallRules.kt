// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import java.util.Locale

/**
 * The decisions of the carrier call screen ([SimCallActivity]) that need no Android, so they are unit-tested on the
 * JVM (src/test, SimCallRulesTest): which controls a call shows, by its state and the capabilities Telecom gives it
 * (the values are `android.telecom.Call`'s and `Call.Details`'s), and how its time and state read.
 *
 * An emergency call is handled in full: every control its capabilities allow, as any call, and an incoming emergency
 * callback (the carrier calling back while the phone is in emergency callback mode, or any call within
 * [EMERGENCY_WINDOW_MS] of an emergency call) cannot be declined or answered with a text, only answered. A call waiting
 * for its SIM (`STATE_SELECT_PHONE_ACCOUNT`, a dual-SIM phone set to ask every time) offers the SIMs.
 *
 * A conference (two calls merged: Telecom adds a parent call, `PROPERTY_CONFERENCE`, whose children are the calls
 * merged) is one call on the screen: the parent, with its parts listed; End, hold and mute act on it, and Merge and Swap
 * show by its own capabilities.
 */
object SimCallRules {
    // android.telecom.Call's states
    const val STATE_NEW = 0
    const val STATE_DIALING = 1
    const val STATE_RINGING = 2
    const val STATE_HOLDING = 3
    const val STATE_ACTIVE = 4
    const val STATE_DISCONNECTED = 7
    const val STATE_SELECT_PHONE_ACCOUNT = 8
    const val STATE_CONNECTING = 9
    const val STATE_DISCONNECTING = 10
    const val STATE_PULLING_CALL = 11
    const val STATE_AUDIO_PROCESSING = 12
    const val STATE_SIMULATED_RINGING = 13

    // android.telecom.Call.Details' capabilities
    const val CAPABILITY_HOLD = 0x1
    const val CAPABILITY_SUPPORT_HOLD = 0x2
    const val CAPABILITY_MERGE_CONFERENCE = 0x4
    const val CAPABILITY_SWAP_CONFERENCE = 0x8
    const val CAPABILITY_RESPOND_VIA_TEXT = 0x20
    const val CAPABILITY_MUTE = 0x40

    // android.telecom.Call.Details' properties
    const val PROPERTY_CONFERENCE = 0x1

    /** How long after an emergency call every incoming call rings and is answered only (the centre's callback). */
    const val EMERGENCY_WINDOW_MS = 30 * 60 * 1000L

    /** Whether [now] is within [EMERGENCY_WINDOW_MS] after an emergency call made at [lastMs] (0: none). */
    fun inEmergencyWindow(lastMs: Long, now: Long): Boolean = lastMs > 0 && now >= lastMs && now - lastMs < EMERGENCY_WINDOW_MS

    /** The most calls the screen adds to (one on hold and one active). */
    const val CALLS_MAX = 2

    /** What the screen shows for a call. */
    data class Controls(
        val answer: Boolean = false,
        val decline: Boolean = false,
        val reply: Boolean = false,
        val end: Boolean = false,
        val mute: Boolean = false,
        val keypad: Boolean = false,
        val route: Boolean = false,
        val hold: Boolean = false,
        val resume: Boolean = false,
        val addCall: Boolean = false,
        val merge: Boolean = false,
        val swap: Boolean = false,
        val pickSim: Boolean = false,
    )

    private fun has(capabilities: Int, capability: Int) = capabilities and capability != 0

    /**
     * A call as the screen weighs it: its state, whether it is a part of a conference that is still there
     * (`Call.getParent`), and whether it is an emergency call.
     */
    data class Shown(val state: Int, val part: Boolean = false, val emergency: Boolean = false)

    /** Whether a call in [state] is being placed (dialing, connecting, new, pulled). */
    fun dialing(state: Int) = state == STATE_DIALING || state == STATE_CONNECTING || state == STATE_NEW || state == STATE_PULLING_CALL

    /**
     * Which of [calls] the screen shows, its index (-1 for none): a ringing one, else an emergency call being placed
     * (its screen at once, before a live call), else the live one, else any not ended, else the first. A part of a
     * conference never shows while its conference is there: the conference does, its parts listed.
     */
    fun current(calls: List<Shown>): Int {
        val whole = calls.indices.filter { !calls[it].part }.ifEmpty { calls.indices.toList() }
        return whole.firstOrNull { ringing(calls[it].state) }
            ?: whole.firstOrNull { calls[it].emergency && dialing(calls[it].state) }
            ?: whole.firstOrNull { calls[it].state == STATE_ACTIVE }
            ?: whole.firstOrNull { !ended(calls[it].state) }
            ?: whole.firstOrNull()
            ?: -1
    }

    /** How many calls the screen counts: those not ended, a conference once (its parts are not counted). */
    fun count(calls: List<Shown>): Int = calls.filter { !it.part }.ifEmpty { calls }.count { !ended(it.state) }

    /** Whether a call in [state] rings (its screen offers Answer). */
    fun ringing(state: Int) = state == STATE_RINGING || state == STATE_SIMULATED_RINGING

    /**
     * Which call an Answer, a Decline or a Reply that names [id] is for, its index (-1 for none): the call of that id
     * among [ids] while it rings by its state in [states]; never another one that rings.
     */
    fun ringingNamed(ids: List<String?>, states: List<Int>, id: String?): Int =
        if (id == null) -1 else ids.indices.firstOrNull { ids[it] == id && ringing(states[it]) } ?: -1

    /** Whether a call in [state] is over. */
    fun ended(state: Int) = state == STATE_DISCONNECTED || state == STATE_DISCONNECTING

    /**
     * The controls of a call in [state] with [capabilities]: [emergencyCallback] an incoming emergency callback, [calls]
     * how many calls there are ([count]), [conferenceable] whether another call can be merged with it, [otherHeld]
     * whether the other call is on hold, [conference] whether it is a conference (merged already: Merge only when its
     * own capabilities offer it, or another call can join it).
     */
    fun controls(
        state: Int,
        capabilities: Int,
        emergencyCallback: Boolean,
        calls: Int,
        conferenceable: Boolean,
        otherHeld: Boolean,
        conference: Boolean = false,
    ): Controls {
        if (ringing(state)) {
            return Controls(
                answer = true,
                decline = !emergencyCallback,
                reply = !emergencyCallback && has(capabilities, CAPABILITY_RESPOND_VIA_TEXT),
            )
        }
        if (ended(state)) return Controls()
        // a dual-SIM phone set to ask every time: which SIM, or End
        if (state == STATE_SELECT_PHONE_ACCOUNT) return Controls(end = true, pickSim = true)
        val live = state == STATE_ACTIVE
        val held = state == STATE_HOLDING
        val dialing = dialing(state)
        return Controls(
            end = true,
            mute = live || dialing || held,
            keypad = live,
            route = true,
            hold = live && has(capabilities, CAPABILITY_HOLD),
            resume = held && has(capabilities, CAPABILITY_HOLD),
            addCall = live && calls < CALLS_MAX && (has(capabilities, CAPABILITY_HOLD) || has(capabilities, CAPABILITY_SUPPORT_HOLD)),
            merge = if (conference) {
                has(capabilities, CAPABILITY_MERGE_CONFERENCE) || (calls >= 2 && conferenceable)
            } else {
                calls >= 2 && (has(capabilities, CAPABILITY_MERGE_CONFERENCE) || conferenceable)
            },
            swap = (calls >= 2 && otherHeld && live) || has(capabilities, CAPABILITY_SWAP_CONFERENCE),
        )
    }

    /** The word the page and the screen use for a call's state. */
    fun stateWord(state: Int): String = when {
        ringing(state) -> "ringing"
        state == STATE_ACTIVE -> "active"
        state == STATE_HOLDING -> "holding"
        ended(state) -> "ended"
        else -> "dialing"
    }

    /** A call's time, `2:31` or `1:02:03`, from when it connected ([connectMs]) to [now]; empty before it connected. */
    fun duration(connectMs: Long, now: Long): String {
        if (connectMs <= 0 || now < connectMs) return ""
        val seconds = (now - connectMs) / 1000
        val h = seconds / 3600
        val m = seconds % 3600 / 60
        val s = seconds % 60
        return if (h > 0) String.format(Locale.ROOT, "%d:%02d:%02d", h, m, s) else String.format(Locale.ROOT, "%d:%02d", m, s)
    }

    /** Who the call is with as the screen shows it: the name, else the number, else [withheld]. */
    fun shown(name: String?, number: String?, withheld: String): String = when {
        !name.isNullOrBlank() -> name.trim()
        !number.isNullOrBlank() -> number.trim()
        else -> withheld
    }

    /** The longest name of the network's shown. */
    const val NETWORK_NAME_MAX = 60

    /**
     * The name the network gave for a call (caller name delivery, a SIP display name), which the caller may have chosen,
     * on one line with no control or format character, at most [NETWORK_NAME_MAX]; null for none, for one the network
     * says is not to be shown ([presentation], TelecomManager's), and for the call's own [number] given as the name
     * ([sameDigits]), which is shown already.
     */
    fun networkName(name: String?, presentation: Int, number: String): String? {
        if (name == null || presentation == PRESENTATION_RESTRICTED) return null
        val line = name.map { if (it.isISOControl()) ' ' else it }.filter { Character.getType(it) != Character.FORMAT.toInt() }
        return line.joinToString("").replace(Regex("\\s+"), " ").trim().take(NETWORK_NAME_MAX).trim().ifEmpty { null }
            ?.takeIf { !sameDigits(it, number) }
    }

    /** TelecomManager.PRESENTATION_RESTRICTED. */
    const val PRESENTATION_RESTRICTED = 2

    /**
     * Who the call is with where one line says it: the contact, else the number with the network's name after it, marked
     * as such ([marked]: `ACME (name from the network)`), else [withheld].
     */
    fun who(contact: String?, network: String?, number: String, withheld: String, marked: (String) -> String): String {
        if (!contact.isNullOrBlank()) return contact.trim()
        val shown = shown(null, number, withheld)
        return if (network == null) shown else "$shown · ${marked(network)}"
    }

    /** Whether [name] is [number] written some other way: digits and their punctuation alone, the same ones in order. */
    fun sameDigits(name: String, number: String): Boolean {
        val digits = name.filter { it.isDigit() }
        return digits.isNotEmpty() && name.none { it.isLetter() } && digits == number.filter { it.isDigit() }
    }

    /**
     * Whether a long 1 on the keypad calls voicemail: only with nothing typed, as Android's own dialer; after digits
     * (9, 1, then the last 1 held) the hold is a press of 1, so an emergency number is never turned into voicemail.
     */
    fun longOneCallsVoicemail(typed: String): Boolean = typed.isBlank()

    /** The keys of the in-call keypad that send a tone. */
    fun dtmf(key: Char): Boolean = key in '0'..'9' || key == '*' || key == '#'

    /** Whether the screen is kept on: while a call rings, and for an emergency call for as long as it lasts. */
    fun keepScreenOn(state: Int, emergency: Boolean): Boolean = ringing(state) || (emergency && !ended(state))

    /**
     * The dialers to hand an emergency number Android did not place to, in the order tried: the system's dialer first
     * (Telecom gives emergency calls to it, and it works over the lock screen), then the default dialer, then any other
     * app that takes `ACTION_DIAL`; each once, never [own] (this app).
     */
    fun dialerCandidates(own: String, system: String?, default: String?, others: List<String>): List<String> =
        (listOfNotNull(system, default) + others).filter { it.isNotBlank() && it != own }.distinct()
}
