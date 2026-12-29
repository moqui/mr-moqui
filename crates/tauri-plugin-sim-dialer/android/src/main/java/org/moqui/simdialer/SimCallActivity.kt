// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.telecom.Call
import android.telecom.PhoneAccountHandle
import android.telecom.PhoneAccountSuggestion
import android.telecom.TelecomManager
import android.text.InputType
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The carrier call screen (plans/archive/Comms-Messaging2.md §3, The call screen): native views and no WebView, shown over the
 * lock screen (`showWhenLocked` and `turnScreenOn` from Android 8.1, the window flags on 8.0), so it works with no
 * account signed in, no network and no server. The ring (Answer, Decline, Reply with a text through the default SMS
 * app) and the call (mute, keypad and its tones, the audio route, hold, add call, merge, swap, end), each shown only
 * where the call's capabilities allow ([SimCallRules]), all through Telecom. After Merge the call shown is Telecom's
 * conference, its parts listed, and the controls act on it whole. An emergency call is handled in full: every
 * control its capabilities allow, the screen kept on, and an emergency callback answered only.
 */
class SimCallActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private var keypad = false
    private var tones = ""

    /** What the screen shows but the time (its views are made again only when it changes), and its status line. */
    private var lastShape: String? = null
    private var statusView: TextView? = null
    private var proximity: PowerManager.WakeLock? = null
    private val listener: () -> Unit = { render() }
    private val tick = object : Runnable {
        override fun run() {
            render()
            main.postDelayed(this, 1000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        } else {
            @Suppress("DEPRECATION")
            window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON)
        }
        handle(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent?) {
        if (intent != null && intent.action == ACTION_ANSWER) {
            // once, and for the call it names alone: the screen keeps its intent, and is made again with it
            intent.action = Intent.ACTION_MAIN
            SimCallStore.answer(intent.getStringExtra(SimCallActionReceiver.EXTRA_CALL))
        }
        render()
    }

    override fun onStart() {
        super.onStart()
        SimCallStore.listen(listener)
        main.post(tick)
    }

    override fun onStop() {
        SimCallStore.unlisten(listener)
        main.removeCallbacks(tick)
        nearEar(false)
        super.onStop()
    }

    private fun dp(value: Int) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value.toFloat(), resources.displayMetrics).toInt()

    private fun text(value: String, size: Float, color: Int, bold: Boolean = false) = TextView(this).apply {
        text = value
        setTextColor(color)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
        gravity = Gravity.CENTER
        if (bold) typeface = Typeface.DEFAULT_BOLD
    }

    private fun button(label: String, color: Int, on: Boolean = false, action: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setTextColor(Color.WHITE)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        background = GradientDrawable().apply {
            cornerRadius = dp(28).toFloat()
            setColor(if (on) Color.rgb(90, 110, 140) else color)
        }
        setOnClickListener { action() }
    }

    /** The screen drawn again from the calls' state (each change, and each second for the call's time). */
    private fun render() {
        val call = SimCallStore.current()
        if (call == null) {
            lastShape = null
            statusView = null
            nearEar(false)
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            setContentView(column().apply { addView(text(getString(R.string.simdialer_call_ended), 20f, Color.WHITE)) })
            main.removeCallbacks(tick)
            main.postDelayed({ if (SimCallStore.current() == null) finish() }, 1200)
            return
        }
        val state = SimCallStore.state(call)
        val emergency = SimCallStore.emergency(this, call)
        // an emergency call takes every tap, an overlay or not
        ObscuredTouches.forCall(window.decorView, emergency)
        val callback = SimCallStore.emergencyCallback(call)
        val other = SimCallStore.other(call)
        val count = SimCallStore.count()
        val capabilities = call.details?.callCapabilities ?: 0
        // after Merge the call is Telecom's conference: its parts listed, its own controls (End ends it whole)
        val conference = SimCallStore.conference(call)
        val controls = SimCallRules.controls(
            state, capabilities, callback, count, call.conferenceableCalls.isNotEmpty(),
            other != null && SimCallStore.state(other) == SimCallRules.STATE_HOLDING, conference
        )
        if (SimCallRules.keepScreenOn(state, emergency)) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        nearEar(state == SimCallRules.STATE_ACTIVE && !keypad && SimAudio.route.let { it == null || it == SimAudio.EARPIECE })

        val time = SimCallRules.duration(call.details?.connectTimeMillis ?: 0L, System.currentTimeMillis())
        val status = when {
            callback -> getString(R.string.simdialer_emergency_callback)
            SimCallRules.ringing(state) -> getString(R.string.simdialer_incoming)
            state == SimCallRules.STATE_HOLDING -> getString(R.string.simdialer_on_hold)
            state == SimCallRules.STATE_ACTIVE -> time
            SimCallRules.ended(state) -> getString(R.string.simdialer_call_ended)
            controls.pickSim -> getString(R.string.simdialer_pick_sim)
            else -> getString(R.string.simdialer_calling)
        }
        val statusText = if (emergency) getString(R.string.simdialer_emergency_call) + (if (status.isEmpty()) "" else " · $status") else status
        val name = if (conference) null else SimCallStore.name(this, call)
        val network = if (conference || !name.isNullOrBlank()) null else SimCallStore.networkName(call)
        val number = SimCallStore.number(call)
        val otherShown = other?.let { "${SimCallStore.state(it)}:${SimCallStore.who(this, it)}" }
        val parts = if (conference) SimCallStore.parts(call) else emptyList()
        val partsShown = parts.map { "${SimCallStore.state(it)}:${SimCallStore.who(this, it)}" }
        // the screen is made again only when something on it but the call's time changed: made each second, its views were
        // new each second, so TalkBack lost its place and uiautomator never found the screen idle
        // (the SIMs offered when Telecom asks which: a late suggestion makes it again)
        val offered = if (controls.pickSim) accountsOf(call) else emptyList()
        val shape = listOf(call, state, emergency, callback, controls, keypad, tones, SimAudio.muted, SimAudio.route, SimAudio.routes, name, network, number, otherShown, partsShown, offered)
            .joinToString("|")
        val shown = statusView
        if (shape == lastShape && shown != null) {
            if (shown.text.toString() != statusText) shown.text = statusText
            return
        }
        lastShape = shape
        val column = column()
        statusView = text(statusText, 18f, Color.rgb(170, 184, 200)).also { column.addView(it) }
        val title = if (conference) getString(R.string.simdialer_conference) else SimCallRules.shown(name, number, getString(R.string.simdialer_withheld))
        column.addView(text(title, 32f, Color.WHITE, true).apply { setPadding(0, dp(16), 0, dp(4)) })
        if (!name.isNullOrBlank() && number.isNotEmpty()) column.addView(text(number, 16f, Color.rgb(170, 184, 200)))
        if (network != null) column.addView(text(getString(R.string.simdialer_network_name, network), 16f, Color.rgb(170, 184, 200)))
        // the conference's parts, each on its line
        for (part in parts) {
            val partName = SimCallStore.who(this, part)
            val held = SimCallStore.state(part) == SimCallRules.STATE_HOLDING
            column.addView(text(if (held) "$partName · ${getString(R.string.simdialer_on_hold)}" else partName, 18f, Color.WHITE).apply { setPadding(0, dp(4), 0, 0) })
        }
        if (other != null) {
            val otherName = SimCallStore.who(this, other)
            val word = if (SimCallStore.state(other) == SimCallRules.STATE_HOLDING) getString(R.string.simdialer_on_hold) else getString(R.string.simdialer_on_a_call)
            column.addView(text("$word: $otherName", 15f, Color.rgb(170, 184, 200)).apply { setPadding(0, dp(12), 0, 0) })
        }
        column.addView(LinearLayout(this), LinearLayout.LayoutParams(1, 0, 1f))
        if (controls.pickSim) column.addView(sims(call))
        else if (keypad && controls.keypad) column.addView(keys(call)) else column.addView(grid(controls))
        column.addView(actions(controls, SimCallStore.id(call)))
        setContentView(column)
    }

    private fun column() = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER_HORIZONTAL
        setBackgroundColor(Color.rgb(18, 24, 33))
        setPadding(dp(24), dp(72), dp(24), dp(40))
    }

    /**
     * A call waiting for its SIM (a dual-SIM phone set to ask every time): the SIMs Telecom suggests (Android 10+), else
     * those it says are available, else the phone's SIMs; the one tapped places it (`phoneAccountSelected`).
     */
    private fun sims(call: Call): View {
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
        }
        val telecom = getSystemService(TelecomManager::class.java)
        for ((at, handle) in accountsOf(call).withIndex()) {
            val label = try { telecom?.getPhoneAccount(handle)?.label?.toString() } catch (err: Exception) { null }
            column.addView(button(label?.takeIf { it.isNotBlank() } ?: getString(R.string.simdialer_slot, at + 1), Color.rgb(46, 125, 50)) {
                call.phoneAccountSelected(handle, false)
            }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(56)).apply { setMargins(0, dp(6), 0, dp(6)) })
        }
        return column
    }

    @Suppress("DEPRECATION")
    private fun accountsOf(call: Call): List<PhoneAccountHandle> {
        val extras = call.details?.extras
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            extras?.getParcelableArrayList<PhoneAccountSuggestion>(Call.EXTRA_SUGGESTED_PHONE_ACCOUNTS)
                ?.map { it.phoneAccountHandle }?.takeIf { it.isNotEmpty() }?.let { return it }
        }
        extras?.getParcelableArrayList<PhoneAccountHandle>(Call.AVAILABLE_PHONE_ACCOUNTS)?.takeIf { it.isNotEmpty() }?.let { return it }
        return SimCalls.simHandles(this)
    }

    /** The in-call controls the call allows, three to a row. */
    private fun grid(controls: SimCallRules.Controls): View {
        val grid = GridLayout(this).apply { columnCount = 3 }
        val service = SimCallStore.service
        val dark = Color.rgb(44, 54, 70)
        fun add(label: String, on: Boolean = false, action: () -> Unit) {
            grid.addView(button(label, dark, on, action), GridLayout.LayoutParams().apply {
                width = dp(96)
                height = dp(56)
                setMargins(dp(6), dp(6), dp(6), dp(6))
            })
        }
        if (controls.mute && service != null) add(getString(R.string.simdialer_mute), SimAudio.muted) { SimAudio.setMuted(service, !SimAudio.muted) }
        if (controls.keypad) add(getString(R.string.simdialer_keypad)) { keypad = true; render() }
        if (controls.route && service != null && SimAudio.routes.isNotEmpty()) {
            add(routeLabel(SimAudio.route ?: SimAudio.EARPIECE), SimAudio.route == SimAudio.SPEAKER) { chooseRoute(service) }
        }
        if (controls.hold) add(getString(R.string.simdialer_hold)) { SimCallStore.current()?.hold() }
        if (controls.resume) add(getString(R.string.simdialer_resume)) { SimCallStore.current()?.unhold() }
        if (controls.addCall) add(getString(R.string.simdialer_add_call)) { addCall() }
        if (controls.merge) add(getString(R.string.simdialer_merge)) { merge() }
        if (controls.swap) add(getString(R.string.simdialer_swap)) { swap() }
        return grid
    }

    private fun routeLabel(route: String): String = getString(
        when (route) {
            SimAudio.SPEAKER -> R.string.simdialer_route_speaker
            SimAudio.BLUETOOTH -> R.string.simdialer_route_bluetooth
            SimAudio.WIRED -> R.string.simdialer_route_wired
            else -> R.string.simdialer_route_earpiece
        }
    )

    /** Two routes: the other; more (a headset): which one. */
    private fun chooseRoute(service: SimInCallService) {
        val routes = SimAudio.routes
        if (routes.size <= 2) {
            SimAudio.next()?.let { SimAudio.request(service, it) }
            return
        }
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setTitle(R.string.simdialer_route_title)
                .setItems(routes.map { routeLabel(it) }.toTypedArray()) { _, at -> SimAudio.request(service, routes[at]) }
        )
    }

    /** The keypad of a live call: each key a tone. */
    private fun keys(call: Call): View {
        val panel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
        }
        panel.addView(text(tones, 24f, Color.WHITE))
        val grid = GridLayout(this).apply { columnCount = 3 }
        for (key in "123456789*0#") {
            grid.addView(button(key.toString(), Color.rgb(44, 54, 70)) {
                if (SimCallRules.dtmf(key)) {
                    call.playDtmfTone(key)
                    main.postDelayed({ call.stopDtmfTone() }, 150)
                    tones = (tones + key).takeLast(24)
                    render()
                }
            }, GridLayout.LayoutParams().apply {
                width = dp(72)
                height = dp(56)
                setMargins(dp(6), dp(4), dp(6), dp(4))
            })
        }
        panel.addView(grid)
        panel.addView(button(getString(R.string.simdialer_hide_keypad), Color.rgb(44, 54, 70)) { keypad = false; render() })
        return panel
    }

    /** The ring's Decline, Reply and Answer (of the call shown, [id]), or the call's End. */
    private fun actions(controls: SimCallRules.Controls, id: String?): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(0, dp(24), 0, 0)
        }
        val red = Color.rgb(211, 47, 47)
        val green = Color.rgb(46, 125, 50)
        fun add(view: View) = row.addView(view, LinearLayout.LayoutParams(0, dp(64), 1f).apply { setMargins(dp(8), 0, dp(8), 0) })
        if (controls.decline) add(button(getString(R.string.simdialer_decline), red) { SimCallStore.decline(id, null) })
        if (controls.reply) add(button(getString(R.string.simdialer_reply), Color.rgb(44, 54, 70)) { reply(id) })
        if (controls.answer) add(button(getString(R.string.simdialer_answer), green) { SimCallStore.answer(id) })
        if (controls.end) add(button(getString(R.string.simdialer_end), red) { SimCallStore.end() })
        return row
    }

    /** Reply to the call [id] with a text: one of the ready messages, or the person's own; Telecom sends it through the SMS app. */
    private fun reply(id: String?) {
        val ready = listOf(R.string.simdialer_reply_later, R.string.simdialer_reply_back, R.string.simdialer_reply_whats_up).map { getString(it) }
        val items = (ready + getString(R.string.simdialer_reply_own)).toTypedArray()
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setTitle(R.string.simdialer_reply)
                .setItems(items) { _, at -> if (at < ready.size) SimCallStore.decline(id, ready[at]) else replyOwn(id) }
        )
    }

    private fun replyOwn(id: String?) {
        val field = EditText(this).apply { inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES }
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setTitle(R.string.simdialer_reply)
                .setView(field)
                .setPositiveButton(R.string.simdialer_send) { _, _ ->
                    val message = field.text.toString().trim()
                    if (message.isNotEmpty()) SimCallStore.decline(id, message)
                }
                .setNegativeButton(R.string.simdialer_cancel, null)
        )
    }

    /** Add call: the Dialer, the call kept on hold by Telecom when the next one is placed. */
    private fun addCall() {
        try {
            startActivity(Intent(this, SimDialActivity::class.java).setAction(Intent.ACTION_DIAL))
        } catch (err: Exception) {
            Log.w(TAG, "The Dialer did not open: ${err.message}")
        }
    }

    private fun merge() {
        val call = SimCallStore.current() ?: return
        val capabilities = call.details?.callCapabilities ?: 0
        if (capabilities and SimCallRules.CAPABILITY_MERGE_CONFERENCE != 0) {
            call.mergeConference()
        } else {
            (call.conferenceableCalls.firstOrNull() ?: SimCallStore.other(call))?.let { call.conference(it) }
        }
    }

    private fun swap() {
        val call = SimCallStore.current() ?: return
        val capabilities = call.details?.callCapabilities ?: 0
        if (capabilities and SimCallRules.CAPABILITY_SWAP_CONFERENCE != 0) {
            call.swapConference()
        } else {
            // two calls: the held one comes back (Telecom holds the live one)
            SimCallStore.other(call)?.takeIf { SimCallStore.state(it) == SimCallRules.STATE_HOLDING }?.unhold()
        }
    }

    /** The screen off at the ear while a call is live on the earpiece. */
    private fun nearEar(on: Boolean) {
        if (on == (proximity?.isHeld == true)) return
        if (on) {
            val power = getSystemService(PowerManager::class.java) ?: return
            if (!power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) return
            proximity = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "moqui:simcall").also { it.acquire(4 * 60 * 60 * 1000L) }
        } else {
            proximity?.let { if (it.isHeld) it.release() }
            proximity = null
        }
    }

    companion object {
        private const val TAG = "moqui-phone"
        const val ACTION_ANSWER = "org.moqui.simdialer.ANSWER"

        /** The call screen, answering the call [answer] ([SimCallStore.id]) if it rings; null: only shown. */
        fun intent(context: Context, answer: String?): Intent = Intent(context, SimCallActivity::class.java)
            .setAction(if (answer != null) ACTION_ANSWER else Intent.ACTION_MAIN)
            .putExtra(SimCallActionReceiver.EXTRA_CALL, answer)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)

        /** The shell's call bar (Rust's `sim_dial` with `{open: "callScreen"}`): the screen, when there is a call. */
        @JvmStatic
        fun show(context: Context) {
            if (SimCallStore.calls.isNotEmpty()) open(context.applicationContext)
        }

        /** Open the call screen. */
        fun open(context: Context) {
            try {
                context.startActivity(intent(context, null))
            } catch (err: Exception) {
                Log.w(TAG, "The call screen did not open: ${err.message}")
            }
        }
    }
}
