// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.KeyguardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.WindowManager
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.core.graphics.drawable.RoundedBitmapDrawableFactory

/**
 * The ring on the screen, over the lock screen (the ring notification's full-screen intent, or its Answer): who calls
 * (with their photo when the phone's contacts have them), Answer and Decline, native and with no WebView. Answer asks
 * for the microphone (and the camera for a video call) here, where the user acts, then opens the app at the call by
 * itself ([CallManager.answer]); a call that ended while the question was open is told here. A WebView too old for
 * encrypted calls is named, since those fail closed in the page.
 */
class IncomingCallActivity : Activity() {
    private var id: String? = null
    /** The call whose Answer waits for Android's question for the camera or the microphone. */
    private var askedFor: String? = null
    /** Why the ring of [askedFor] ended while the question was open, once it did. */
    private var overReason: String? = null
    /** The call drawn, and until when (elapsedRealtime) its buttons take no press ([CallRules.ringPressFrom]). */
    private var drawn: String? = null
    private var pressFrom = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // no touch through another app's window over Answer and Decline (the overlay defence below Android 12,
        // SEC-CLI-116); the decor view stays when show() sets the content
        ObscuredTouches.refuse(window.decorView)
        CallManager.know(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        } else {
            @Suppress("DEPRECATION")
            window.addFlags(WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON)
        }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        // made again (the phone turned) under the question: its answer comes to this one
        askedFor = savedInstanceState?.getString(ASKED_FOR)
        overReason = savedInstanceState?.getString(OVER_REASON)
        drawn = savedInstanceState?.getString(DRAWN)
        pressFrom = savedInstanceState?.getLong(PRESS_FROM) ?: 0L
        show(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(ASKED_FOR, askedFor)
        outState.putString(OVER_REASON, overReason)
        outState.putString(DRAWN, drawn)
        outState.putLong(PRESS_FROM, pressFrom)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        show(intent)
    }

    override fun onDestroy() {
        CallManager.ringScreenShown(null)
        super.onDestroy()
    }

    private fun show(intent: Intent) {
        val asked = intent.getStringExtra(CallManager.EXTRA_CALL)
        id = asked
        if (!showRinging()) return close()
        // the notification's Answer is of its own call only
        if (intent.action == CallService.ACTION_ANSWER && id == asked) answer()
    }

    /**
     * The call that rings now is on the screen, and Answer and Decline are its ([CallRules.ringShown]): the one shown, or
     * another once that one rings no more. Whether one rings.
     */
    private fun showRinging(): Boolean {
        val call = CallManager.call(CallRules.ringShown(id, CallManager.ringingIds())) ?: return false
        id = call.id
        pressFrom = CallRules.ringPressFrom(drawn, call.id, SystemClock.elapsedRealtime(), pressFrom)
        drawn = call.id
        CallManager.ringScreenShown(this)
        setContentView(layout(call))
        return true
    }

    private fun dp(value: Int) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value.toFloat(), resources.displayMetrics).toInt()

    private fun layout(call: CallManager.Call): LinearLayout {
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setBackgroundColor(Color.rgb(18, 24, 33))
            setPadding(dp(24), dp(96), dp(24), dp(48))
        }
        fun text(value: String, size: Float, color: Int, bold: Boolean = false) = TextView(this).apply {
            text = value
            setTextColor(color)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
            gravity = Gravity.CENTER
            if (bold) typeface = Typeface.DEFAULT_BOLD
        }
        column.addView(text(if (call.video) "Incoming video call" else "Incoming call", 18f, Color.rgb(170, 184, 200)))
        // the caller's photo when the phone's contacts have them (plans/archive/Comms-Messaging2.md §4), round
        call.photo?.let { photo ->
            val image = ImageView(this).apply {
                setImageDrawable(RoundedBitmapDrawableFactory.create(resources, photo).apply { isCircular = true })
                scaleType = ImageView.ScaleType.CENTER_CROP
                contentDescription = call.caller
            }
            column.addView(image, LinearLayout.LayoutParams(dp(112), dp(112)).apply { setMargins(0, dp(24), 0, 0) })
        }
        column.addView(text(call.caller, 32f, Color.WHITE, true).apply { setPadding(0, dp(16), 0, dp(8)) })
        if (call.title.isNotBlank() && call.title != call.caller) column.addView(text(call.title, 16f, Color.rgb(170, 184, 200)))
        val webView = CallManager.webViewMajor()
        if (webView in 1 until CallManager.ENCRYPTED_CALLS_WEBVIEW) {
            column.addView(
                text(
                    "This phone's Android System WebView ($webView) cannot join end-to-end encrypted calls: they need " +
                        "${CallManager.ENCRYPTED_CALLS_WEBVIEW} or later. Update it from the Play Store.",
                    14f, Color.rgb(255, 196, 120)
                ).apply { setPadding(0, dp(24), 0, 0) }
            )
        }
        column.addView(LinearLayout(this), LinearLayout.LayoutParams(1, 0, 1f))
        val buttons = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
        }
        fun button(label: String, color: Int, action: () -> Unit) = Button(this).apply {
            text = label
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            isAllCaps = false
            background = GradientDrawable().apply {
                shape = GradientDrawable.RECTANGLE
                cornerRadius = dp(32).toFloat()
                setColor(color)
            }
            setOnClickListener { action() }
            // the screen changed to this call just now: disabled, as TalkBack says too
            val wait = pressFrom - SystemClock.elapsedRealtime()
            if (wait > 0) {
                isEnabled = false
                alpha = 0.4f
                postDelayed({ isEnabled = true; alpha = 1f }, wait)
            }
        }
        val size = LinearLayout.LayoutParams(dp(140), dp(64)).apply { setMargins(dp(16), 0, dp(16), 0) }
        buttons.addView(button("Decline", Color.rgb(211, 47, 47)) { decline() }.apply { contentDescription = "Decline" }, size)
        buttons.addView(button("Answer", Color.rgb(46, 125, 50)) { answer() }.apply { contentDescription = "Answer" }, size)
        column.addView(buttons)
        return column
    }

    private fun decline() {
        id?.let { CallManager.decline(this, it) }
        if (!showRinging()) finish()
    }

    /**
     * The microphone (and the camera for a video call) asked for first, where the user acts, when the phone is not
     * locked: Android's permission dialog asks for the unlock first, so on a locked phone the app opens at once and
     * the page asks once the user unlocks. The app asks for the microphone with the notifications after sign-in
     * (MainActivity), so this is seldom needed.
     */
    private fun answer() {
        // one answer for one press: the question is open
        if (askedFor != null) return
        val call = CallManager.call(id)?.takeIf { it.state == CallManager.State.RINGING }
        if (call == null) {
            // over as it was pressed: another that rings is shown, and answered by a press of its own
            if (!showRinging()) finish()
            return
        }
        val wanted = mutableListOf(Manifest.permission.RECORD_AUDIO)
        if (call.video) wanted.add(Manifest.permission.CAMERA)
        val missing = wanted.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        val locked = getSystemService(KeyguardManager::class.java)?.isKeyguardLocked ?: false
        if (missing.isEmpty() || locked) {
            CallManager.answer(this, this, call.id)
            finish()
        } else {
            askedFor = call.id
            overReason = null
            requestPermissions(missing.toTypedArray(), 1)
        }
    }

    /** The question answered: the call it was asked for is answered by itself, or the person told that it is over. */
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        val asked = askedFor ?: return
        askedFor = null
        val call = CallManager.call(asked)?.takeIf { it.state == CallManager.State.RINGING }
        val refused = permissions.filterIndexed { i, _ -> grantResults.getOrNull(i) != PackageManager.PERMISSION_GRANTED }.toSet()
        val camera = Manifest.permission.CAMERA !in refused
        when (CallRules.afterAsked(call != null, permissions.isEmpty(), call?.video ?: false, camera)) {
            CallRules.Asked.ANSWER, CallRules.Asked.ANSWER_SOUND -> {
                // refused: a video call goes on with sound alone, and with no microphone the page says what it lacks
                CallManager.answer(this, this, asked, refused)
                finish()
            }
            CallRules.Asked.OVER -> tellOver(asked)
            CallRules.Asked.RING -> {}
        }
    }

    /**
     * The ring of call [ended] ended: said once the open question is answered ([close] leaves this screen under it), and
     * another call that rings takes its place on the screen.
     */
    fun ringOver(ended: String, reason: String) {
        if (ended == askedFor) overReason = reason
        if (ended == id) showRinging()
    }

    /** No call rings any more: the screen goes, but for one whose question is open. */
    fun close() {
        if (askedFor == null) finish()
    }

    /** The call ended while the question was open: it was not answered, and why. */
    private fun tellOver(asked: String) {
        val text = getString(
            when (overReason) {
                "answered" -> R.string.call_over_answered
                "declined" -> R.string.call_over_declined
                else -> R.string.call_over
            }
        )
        Log.i(CallManager.TAG, "The call $asked was over before its Answer was allowed")
        // the question hid the change of the call, which the person sees only now
        drawn = asked
        if (showRinging()) {
            // another call rings on this screen
            Toast.makeText(this, text, Toast.LENGTH_LONG).show()
            return
        }
        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setMessage(text)
                .setPositiveButton(android.R.string.ok, null)
                .setOnDismissListener { finish() }
        )
    }

    private companion object {
        const val ASKED_FOR = "askedFor"
        const val OVER_REASON = "overReason"
        const val DRAWN = "drawn"
        const val PRESS_FROM = "pressFrom"
    }
}
