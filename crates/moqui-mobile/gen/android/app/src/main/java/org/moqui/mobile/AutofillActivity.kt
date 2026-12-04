// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.PersistableBundle
import android.service.autofill.Dataset
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import android.widget.Button
import android.widget.LinearLayout
import android.widget.RemoteViews
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.annotation.RequiresApi
import org.json.JSONObject
import java.lang.ref.WeakReference

/**
 * The autofill's unlock and picker (plans/Autofill-Tools.md §3.12, AT7), the dataset authentication of
 * [MoquiAutofillService]: no WebView, its own task. It opens the vault from device memory (the biometric or the lock
 * screen, [KeyVault], asked over this activity), lists the sign-ins Rust's rules give the app or site (src/autofill.rs),
 * and on the person's pick answers the OS one dataset with the username and password, read again and checked against
 * the request in Rust. An app with no sign-in of its own can be added to one ("Add this app"), a durable change to the
 * item; a browser's site is not added here. An item's one-time code goes to the clipboard marked sensitive.
 */
@RequiresApi(Build.VERSION_CODES.R)
class AutofillActivity : Activity() {
    companion object {
        const val EXTRA_REQUEST = "org.moqui.mobile.AUTOFILL_REQUEST"
        const val EXTRA_USERNAME_ID = "org.moqui.mobile.AUTOFILL_USERNAME"
        const val EXTRA_PASSWORD_ID = "org.moqui.mobile.AUTOFILL_PASSWORD"
    }

    private lateinit var request: String
    private var usernameId: AutofillId? = null
    private var passwordId: AutofillId? = null
    private lateinit var list: LinearLayout
    private lateinit var note: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // a pick made through another app's window over this one is refused (tapjacking)
        ObscuredTouches.refuse(window.decorView)
        request = intent.getStringExtra(EXTRA_REQUEST) ?: run { finish(); return }
        // the typed getParcelableExtra is Android 13's; the app runs from Android 11
        @Suppress("DEPRECATION")
        usernameId = intent.getParcelableExtra(EXTRA_USERNAME_ID)
        @Suppress("DEPRECATION")
        passwordId = intent.getParcelableExtra(EXTRA_PASSWORD_ID)
        if (!Native.ensure(this)) { finish(); return }
        note = TextView(this).apply { setPadding(32, 32, 32, 16); text = getString(R.string.autofill_pick) }
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(16, 0, 16, 16) }
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; addView(note); addView(list) }
        setContentView(ScrollView(this).apply { addView(box) })
        load(true)
    }

    override fun onResume() {
        super.onResume()
        // the vault key's prompt shows over this activity while the app's own screen is not shown
        KeyVault.promptActivity = WeakReference(this)
    }

    override fun onPause() {
        super.onPause()
        if (KeyVault.promptActivity?.get() === this) KeyVault.promptActivity = null
    }

    private fun call(op: String, vaultId: String = "", itemId: String = "", body: String = request): JSONObject =
        JSONObject(Native.autofill(Native.dataDir(this), op, body, vaultId, itemId) ?: "{}")

    /** The matches; locked, the vault opened first (once), then the matches again. */
    private fun load(unlockIfLocked: Boolean) {
        Native.work {
            var answer = call("matches")
            if (answer.optBoolean("locked") && unlockIfLocked) {
                val opened = call("unlock")
                if (!opened.optBoolean("open")) {
                    runOnUiThread { note.text = opened.optString("error", "The vault did not open") }
                    return@work
                }
                answer = call("matches")
            }
            runOnUiThread { show(answer) }
        }
    }

    private fun show(answer: JSONObject) {
        list.removeAllViews()
        if (answer.has("error")) { note.text = answer.optString("error"); return }
        if (!answer.optBoolean("signedIn", true)) { note.text = "Sign in to a server in MR Moqui first"; return }
        val items = answer.optJSONArray("items")
        val site = answer.optString("site", "").takeIf { it.isNotBlank() && it != "null" }
        if (items == null || items.length() == 0) {
            note.text = if (site != null) "Nothing in your vault is for $site" else "Nothing in your vault is for this app"
            if (site == null) showOthers()
            return
        }
        note.text = getString(R.string.autofill_pick) + (site?.let { " for $it" } ?: "")
        for (i in 0 until items.length()) {
            val item = items.getJSONObject(i)
            list.addView(Button(this).apply {
                isAllCaps = false
                text = item.optString("name") + (item.optString("username").takeIf { it.isNotBlank() && it != "null" }?.let { " · $it" } ?: "")
                setOnClickListener { pick(item.optString("vaultId"), item.optString("itemId")) }
            })
        }
    }

    /** An app's own sign-in not found: the vault's sign-ins, to add this app to one (§3.12, at its first fill). */
    private fun showOthers() {
        Native.work {
            val answer = JSONObject(Native.autofill(Native.dataDir(this), "others", "", "", "") ?: "{}")
            val items = answer.optJSONArray("items") ?: return@work
            runOnUiThread {
                for (i in 0 until items.length()) {
                    val item = items.getJSONObject(i)
                    list.addView(Button(this).apply {
                        isAllCaps = false
                        text = "Add this app to " + item.optString("name")
                        setOnClickListener { addAndPick(item.optString("vaultId"), item.optString("itemId")) }
                    })
                }
            }
        }
    }

    private fun addAndPick(vaultId: String, itemId: String) {
        Native.work {
            val added = call("addApp", vaultId, itemId)
            if (added.has("error")) {
                runOnUiThread { note.text = added.optString("error") }
                return@work
            }
            runOnUiThread { pick(vaultId, itemId) }
        }
    }

    /** The sign-in picked: its values read and checked again in Rust, answered to the OS as one dataset. */
    private fun pick(vaultId: String, itemId: String) {
        Native.work {
            val values = call("values", vaultId, itemId)
            runOnUiThread {
                if (values.has("error")) { note.text = values.optString("error"); return@runOnUiThread }
                val presentation = RemoteViews(packageName, android.R.layout.simple_list_item_1)
                val dataset = Dataset.Builder(presentation)
                usernameId?.let { dataset.setValue(it, AutofillValue.forText(values.optString("username", ""))) }
                passwordId?.let { dataset.setValue(it, AutofillValue.forText(values.optString("password", ""))) }
                values.optString("code", "").takeIf { it.isNotBlank() && it != "null" }?.let { copyCode(it) }
                setResult(RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, dataset.build()))
                finish()
            }
        }
    }

    /** The item's one-time code on the clipboard, marked sensitive so the keyboard and the clipboard preview hide it. */
    private fun copyCode(code: String) {
        val clip = ClipData.newPlainText("One-time code", code)
        clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
        getSystemService(ClipboardManager::class.java)?.setPrimaryClip(clip)
        Toast.makeText(this, "The one-time code is copied", Toast.LENGTH_SHORT).show()
    }
}
