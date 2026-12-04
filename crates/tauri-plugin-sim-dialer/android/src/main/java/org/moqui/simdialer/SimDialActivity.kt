// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import org.json.JSONArray
import java.util.concurrent.Executors

/**
 * The default phone app's `DIAL` (plans/archive/Comms-Messaging2.md §3, The Dialer and the line), with and without a `tel:`
 * number. With an account signed in, the number goes to the shell's Dialer (its lines, the provider's numbers and
 * Moqui calls) through the existing `org.moqui.mobile:/dial?nonce=` link, kept with Rust under a nonce so the exported
 * activity alone opens nothing; with none, or for an emergency number, or with no number, its own keypad: the SIMs and
 * the phone's recent calls, placed through [SimCalls.place] (an emergency number to the carrier at once). The keypad's
 * Call with an account signed in hands the number to the shell's Dialer as well, but for an emergency number.
 */
class SimDialActivity : Activity() {
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor()
    private var number = ""
    private var sims = JSONArray()
    private var subId = -1L
    private var recents = JSONArray()
    private var signedIn = false
    private lateinit var shown: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        number = numberOf(intent)
        build()
        val app = applicationContext
        val given = number
        // asked here, never behind the library's loading: an emergency number stays on this keypad
        val givenEmergency = SimCalls.isEmergency(app, given)
        worker.execute {
            val signed = SimDialerNative.signedInOr(app)
            val nonce = if (signed && given.isNotEmpty() && !givenEmergency) SimDialerNative.dialLinkOr(app, given) else null
            val lines = try { JSONArray(SimCalls.lines(app)) } catch (err: Exception) { JSONArray() }
            val log = try { JSONArray(SimCalls.log(app, -1, RECENTS)) } catch (err: Exception) { JSONArray() }
            val first = SimCalls.defaultSubId(app)
            main.post {
                if (isFinishing) return@post
                if (nonce != null) {
                    openShell(nonce)
                    return@post
                }
                signedIn = signed
                sims = lines
                recents = log
                subId = (0 until lines.length()).map { lines.getJSONObject(it).optLong("subId", -1) }.firstOrNull { it == first }
                    ?: if (lines.length() > 0) lines.getJSONObject(0).optLong("subId", -1) else -1L
                build()
            }
        }
    }

    override fun onDestroy() {
        worker.shutdown()
        super.onDestroy()
    }

    private fun numberOf(intent: Intent?): String {
        val data = intent?.data ?: return ""
        return if (data.scheme == "tel") data.schemeSpecificPart.orEmpty().trim() else ""
    }

    /** The shell's Dialer with the number: the app's main activity, by name (a library cannot name the app's classes). */
    private fun openShell(nonce: String) {
        try {
            startActivity(
                Intent(Intent.ACTION_VIEW, Uri.parse("org.moqui.mobile:/dial?nonce=$nonce"))
                    .setClassName(packageName, "org.moqui.mobile.MainActivity")
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            )
            finish()
        } catch (err: Exception) {
            Log.w(TAG, "The app's Dialer did not open: ${err.message}")
            build()
        }
    }

    private fun dp(value: Int) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value.toFloat(), resources.displayMetrics).toInt()

    private fun button(label: String, color: Int, action: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setTextColor(Color.WHITE)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
        background = GradientDrawable().apply {
            cornerRadius = dp(28).toFloat()
            setColor(color)
        }
        setOnClickListener { action() }
    }

    private fun build() {
        val dark = Color.rgb(44, 54, 70)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setBackgroundColor(Color.rgb(18, 24, 33))
            setPadding(dp(16), dp(32), dp(16), dp(24))
        }
        ObscuredTouches.forCall(window.decorView, SimCalls.isEmergency(this, number))
        shown = TextView(this).apply {
            text = number
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 32f)
            gravity = Gravity.CENTER
            typeface = Typeface.MONOSPACE
            minHeight = dp(56)
        }
        column.addView(shown, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        // the SIMs, when there are two
        if (sims.length() > 1) {
            val row = LinearLayout(this).apply { gravity = Gravity.CENTER }
            for (at in 0 until sims.length()) {
                val sim = sims.getJSONObject(at)
                val id = sim.optLong("subId", -1)
                val label = getString(R.string.simdialer_slot, sim.optInt("slot", at + 1)) +
                    sim.optString("carrier").takeIf { it.isNotBlank() }?.let { " · $it" }.orEmpty()
                row.addView(button(label, if (id == subId) Color.rgb(90, 110, 140) else dark) { subId = id; build() },
                    LinearLayout.LayoutParams(0, dp(44), 1f).apply { setMargins(dp(4), dp(8), dp(4), dp(8)) })
            }
            column.addView(row, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        val grid = GridLayout(this).apply { columnCount = 3 }
        val letters = mapOf('2' to "ABC", '3' to "DEF", '4' to "GHI", '5' to "JKL", '6' to "MNO", '7' to "PQRS", '8' to "TUV", '9' to "WXYZ", '0' to "+")
        for (key in "123456789*0#") {
            val view = button(key.toString() + (letters[key]?.let { "\n$it" } ?: ""), dark) { press(key.toString()) }.apply {
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                when (key) {
                    '0' -> setOnLongClickListener { press("+"); true }
                    // voicemail only with nothing typed: a hold after digits (9, 1, then 1 held) types the 1
                    '1' -> setOnLongClickListener {
                        if (SimCallRules.longOneCallsVoicemail(number)) voicemail() else press("1")
                        true
                    }
                }
            }
            grid.addView(view, GridLayout.LayoutParams().apply {
                width = dp(88)
                height = dp(60)
                setMargins(dp(6), dp(5), dp(6), dp(5))
            })
        }
        column.addView(grid)
        val actions = LinearLayout(this).apply { gravity = Gravity.CENTER }
        actions.addView(button(getString(R.string.simdialer_delete), dark) { number = number.dropLast(1); typed() },
            LinearLayout.LayoutParams(0, dp(56), 1f).apply { setMargins(dp(6), dp(12), dp(6), 0) })
        actions.addView(button(getString(R.string.simdialer_call), Color.rgb(46, 125, 50)) { call() },
            LinearLayout.LayoutParams(0, dp(56), 2f).apply { setMargins(dp(6), dp(12), dp(6), 0) })
        column.addView(actions, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        column.addView(recentList())
        setContentView(ScrollView(this).apply { addView(column) })
    }

    /** The phone's recent calls: a tap puts the number in. */
    private fun recentList(): View {
        val list = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(16), 0, 0)
        }
        if (recents.length() == 0) return list
        list.addView(TextView(this).apply {
            text = getString(R.string.simdialer_recent)
            setTextColor(Color.rgb(170, 184, 200))
        })
        for (at in 0 until recents.length()) {
            val row = recents.getJSONObject(at)
            val callNumber = row.optString("number")
            if (callNumber.isEmpty()) continue
            val name = if (row.isNull("name")) "" else row.optString("name")
            list.addView(TextView(this).apply {
                text = if (name.isBlank()) callNumber else "$name · $callNumber"
                setTextColor(Color.WHITE)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                setPadding(0, dp(10), 0, dp(10))
                setOnClickListener {
                    number = callNumber
                    typed()
                }
            })
        }
        return list
    }

    private fun press(key: String) {
        if (number.length >= 40) return
        number += key
        typed()
    }

    /** The number shown again, and an emergency number's Call taking every tap. */
    private fun typed() {
        shown.text = number
        ObscuredTouches.forCall(window.decorView, SimCalls.isEmergency(this, number))
    }

    /** The keypad's long 1: the voicemail number of the SIM chosen, called on it ([SimCalls.voicemail]). */
    private fun voicemail() {
        val app = applicationContext
        val sim = subId
        worker.execute {
            val answer = SimCalls.voicemail(app, sim)
            main.post {
                if (answer.contains("\"noVoicemail\"")) toast(getString(R.string.simdialer_no_voicemail)) else answered(answer)
            }
        }
    }

    /**
     * Call: an emergency number to the carrier at once, here on the main thread (never queued behind the library's
     * loading); with an account signed in, any other number to the shell's Dialer; else on the SIM chosen.
     */
    private fun call() {
        val dialed = number.trim()
        if (dialed.isEmpty()) return
        val app = applicationContext
        if (SimCalls.isEmergency(app, dialed)) {
            answered(SimCalls.place(app, dialed, subId))
            return
        }
        val signed = signedIn
        worker.execute {
            if (signed) {
                val nonce = SimDialerNative.dialLinkOr(app, dialed)
                main.post { if (nonce != null) openShell(nonce) else place(dialed, subId) }
            } else {
                main.post { place(dialed, subId) }
            }
        }
    }

    private fun place(dialed: String, sim: Long) {
        val app = applicationContext
        worker.execute {
            val answer = SimCalls.place(app, dialed, sim)
            main.post { answered(answer) }
        }
    }

    /** What [SimCalls.place] answered: placed, or the phone's own dialer opened with the number, ends the keypad. */
    private fun answered(answer: String) {
        when {
            answer.contains("\"placed\"") || answer.contains("\"dialer\"") -> finish()
            answer.contains("\"noSim\"") || answer.contains("\"goOn\"") -> toast(getString(R.string.simdialer_no_sim))
            else -> toast(getString(R.string.simdialer_not_placed))
        }
    }

    private fun toast(message: String) = Toast.makeText(this, message, Toast.LENGTH_LONG).show()

    companion object {
        private const val TAG = "moqui-phone"
        private const val RECENTS = 20
    }
}
