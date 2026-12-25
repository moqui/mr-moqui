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
import android.service.autofill.Field
import android.text.InputType
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.annotation.RequiresApi
import org.json.JSONObject
import java.lang.ref.WeakReference

/**
 * The autofill's unlock and picker (plans/archive/Autofill-Tools.md §3.12, AT7), the dataset authentication of
 * [MoquiAutofillService]: no WebView, its own task. It opens the vault from device memory (the biometric or the lock
 * screen, [KeyVault], asked over this activity), lists the sign-ins Rust's rules give the app or site (src/autofill.rs),
 * and on the person's pick answers the OS one dataset with the username and password, read again and checked against
 * the request in Rust. An app with no sign-in of its own can be added to one ("Add this app"), a durable change to the
 * item; a browser's site is not added here, nor an app whose form is a web page. An item's one-time code goes to the
 * clipboard marked sensitive.
 *
 * Its save mode ([EXTRA_SAVE], the OS's save request): the sign-in typed is held in the process ([AutofillSave]); the
 * person names it, and after the unlock picks a vault for a new sign-in or a matching one whose password is updated
 * (src/autofill.rs `save`). The sign-in stays held while the activity is made anew (a rotation, a theme or font
 * change, a resized window); its password is cleared when it is saved, when the person leaves, or after
 * [AutofillSave]'s time.
 */
@RequiresApi(Build.VERSION_CODES.R)
class AutofillActivity : Activity() {
    companion object {
        const val EXTRA_REQUEST = "org.moqui.mobile.AUTOFILL_REQUEST"
        const val EXTRA_USERNAME_ID = "org.moqui.mobile.AUTOFILL_USERNAME"
        const val EXTRA_PASSWORD_ID = "org.moqui.mobile.AUTOFILL_PASSWORD"
        const val EXTRA_SAVE = "org.moqui.mobile.AUTOFILL_SAVE"
        private const val STATE_NAME = "name"
        private const val STATE_USERNAME = "username"
        private const val STATE_ERROR = "error"
    }

    private lateinit var request: String
    private var usernameId: AutofillId? = null
    private var passwordId: AutofillId? = null
    /** The save's token ([AutofillSave]), whose sign-in stays held while this activity is made anew. */
    private var saveToken: String? = null
    private val saving: AutofillRules.Picked? get() = saveToken?.let { AutofillSave.peek(it) }
    private var nameField: EditText? = null
    private var usernameField: EditText? = null
    private lateinit var list: LinearLayout
    private lateinit var note: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // a pick made through another app's window over this one is refused (tapjacking)
        ObscuredTouches.refuse(window.decorView)
        request = intent.getStringExtra(EXTRA_REQUEST) ?: run { finish(); return }
        intent.getStringExtra(EXTRA_SAVE)?.let { token ->
            saveToken = token
            if (AutofillSave.peek(token) == null) { finish(); return }
            saveError = savedInstanceState?.getString(STATE_ERROR)
        }
        // the typed getParcelableExtra is Android 13's; the app runs from Android 11
        @Suppress("DEPRECATION")
        usernameId = intent.getParcelableExtra(EXTRA_USERNAME_ID)
        @Suppress("DEPRECATION")
        passwordId = intent.getParcelableExtra(EXTRA_PASSWORD_ID)
        if (!Native.ensure(this)) { finish(); return }
        note = TextView(this).apply {
            setPadding(32, 32, 32, 16)
            text = getString(if (saving != null) R.string.autofill_save else R.string.autofill_pick)
        }
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(16, 0, 16, 16) }
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; addView(note) }
        saving?.let { picked ->
            val fields = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(32, 0, 32, 0) }
            // what the person typed is kept over a remake of the activity (onSaveInstanceState); the name is filled
            // when the matches say the site (showSave)
            nameField = EditText(this).apply {
                hint = getString(R.string.autofill_save_name)
                setText(savedInstanceState?.getString(STATE_NAME) ?: "")
                inputType = InputType.TYPE_CLASS_TEXT
                importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO
            }
            usernameField = EditText(this).apply {
                hint = getString(R.string.autofill_save_username)
                setText(savedInstanceState?.getString(STATE_USERNAME) ?: picked.username)
                inputType = InputType.TYPE_CLASS_TEXT
                importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO
            }
            fields.addView(nameField)
            fields.addView(usernameField)
            box.addView(fields)
        }
        box.addView(list)
        setContentView(ScrollView(this).apply { addView(box) })
        saveToken?.let { token ->
            // a save in flight answers this activity now; one that answered while none showed is shown here
            AutofillSave.attach(token, this)
            AutofillSave.outcome(token)?.let { saved(it); if (isFinishing) return }
        }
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

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        nameField?.let { outState.putString(STATE_NAME, it.text.toString()) }
        usernameField?.let { outState.putString(STATE_USERNAME, it.text.toString()) }
        saveError?.let { outState.putString(STATE_ERROR, it) }
    }

    override fun onDestroy() {
        // made anew (a rotation, a theme, a font size, a window resized): the save stays held for the new one; else
        // the person left (Not now, Back, the task gone) and the sign-in goes
        saveToken?.let { token ->
            AutofillSave.detach(token, this)
            if (!isChangingConfigurations) AutofillSave.drop(token)
        }
        super.onDestroy()
    }

    /**
     * What a request is for, and a new sign-in's name: the site Rust's rules give (a known browser's, never a domain an
     * app's own web view claims), else the app's label, else its package.
     */
    private fun defaultName(site: String?): String {
        site?.let { return it }
        val pkg = try { JSONObject(request).optString("package", "") } catch (err: Exception) { "" }
        return try {
            packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
        } catch (err: Exception) {
            pkg
        }
    }

    private fun call(op: String, vaultId: String = "", itemId: String = "", body: String = request): JSONObject {
        // a session the phone's lock should have locked is not answered from (a screen-off still queued)
        Native.guardVault(this)
        return JSONObject(Native.autofill(Native.dataDir(this), op, body, vaultId, itemId) ?: "{}")
    }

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
            runOnUiThread { if (saving != null) showSave(answer) else show(answer) }
        }
    }

    private fun button(label: String, onPick: () -> Unit) = Button(this).apply {
        isAllCaps = false
        text = label
        setOnClickListener { onPick() }
    }

    private fun itemLabel(item: JSONObject): String =
        item.optString("name") + (item.optString("username").takeIf { it.isNotBlank() && it != "null" }?.let { " · $it" } ?: "")

    /** Rust's words on why a form is not the app's own, so nothing is added or saved for the app; null when it is. */
    private fun notAdded(answer: JSONObject): String? =
        answer.optString("notAdded", "").takeIf { it.isNotBlank() && it != "null" }

    private fun show(answer: JSONObject) {
        list.removeAllViews()
        if (answer.has("error")) { note.text = answer.optString("error"); return }
        if (!answer.optBoolean("signedIn", true)) { note.text = "Sign in to a server in MR Moqui first"; return }
        val items = answer.optJSONArray("items")
        val site = answer.optString("site", "").takeIf { it.isNotBlank() && it != "null" }
        // why the app may not be added to a sign-in: its form is a web page (src/autofill.rs `not_the_apps`)
        val notAdded = notAdded(answer)
        // items the vault left out as older copies than this phone has seen: the one looked for may be among them
        val leftOut = answer.optString("leftOut", "").takeIf { it.isNotBlank() && it != "null" }?.let { "\n$it" } ?: ""
        if (items == null || items.length() == 0) {
            note.text = (if (site != null) "Nothing in your vault is for $site" else "Nothing in your vault is for this app") +
                (if (site == null && notAdded != null) "\n$notAdded" else "") + leftOut
            if (site == null && notAdded == null) showOthers()
            return
        }
        // the site, or the app the sign-ins are for
        note.text = getString(R.string.autofill_pick) + " for " + defaultName(site) + when (answer.optString("connection")) {
            // said before the pick: over http, or where the browser does not say, others on the network may read it
            "http" -> "\n" + getString(R.string.autofill_connection_http)
            "unknown" -> "\n" + getString(R.string.autofill_connection_unknown)
            else -> ""
        } + (if (site == null && notAdded != null) "\n" + getString(R.string.autofill_pick_no_site, answer.optString("notTheApps", "")) else "") + leftOut
        for (i in 0 until items.length()) {
            val item = items.getJSONObject(i)
            // an item for the site's http address, on a page over http: said beside it, as the desktop's picker does
            val insecure = if (item.optBoolean("insecure")) " · " + getString(R.string.autofill_not_secure) else ""
            list.addView(button(itemLabel(item) + insecure) { pick(item.optString("vaultId"), item.optString("itemId")) })
        }
    }

    /**
     * The save mode's choices: each matching sign-in, its password updated (the one of the same username first), and
     * each open vault for a new sign-in, unless the form is a web page whose site is not known (its reason is said
     * instead); Not now.
     */
    private fun showSave(answer: JSONObject) {
        list.removeAllViews()
        if (answer.has("error")) { note.text = answer.optString("error"); return }
        if (!answer.optBoolean("signedIn", true)) { note.text = "Sign in to a server in MR Moqui first"; return }
        val site = answer.optString("site", "").takeIf { it.isNotBlank() && it != "null" }
        note.text = getString(R.string.autofill_save) + (site?.let { " for $it" } ?: "") + when (answer.optString("connection")) {
            "http" -> "\n" + getString(R.string.autofill_connection_http)
            "unknown" -> "\n" + getString(R.string.autofill_save_unknown)
            else -> ""
        }
        val notSaved = if (site == null) notAdded(answer) else null
        if (notSaved != null) note.text = getString(R.string.autofill_save_no_site, answer.optString("notTheApps", ""))
        nameField?.takeIf { it.text.isNullOrBlank() }?.setText(defaultName(site))
        val typed = saving?.username ?: ""
        val items = answer.optJSONArray("items")
        val matches = (0 until (items?.length() ?: 0)).map { items!!.getJSONObject(it) }
            .sortedBy { if (it.optString("username") == typed) 0 else 1 }
        for (item in matches) {
            list.addView(button("Update the password of " + itemLabel(item)) {
                save(item.optString("vaultId"), item.optString("itemId"))
            })
        }
        val vaults = answer.optJSONArray("vaults")
        for (i in 0 until (if (notSaved == null) vaults?.length() ?: 0 else 0)) {
            val vault = vaults!!.getJSONObject(i)
            list.addView(button("New sign-in in " + vault.optString("name")) { save(vault.optString("vaultId"), "") })
        }
        if (matches.isEmpty() && (vaults == null || vaults.length() == 0)) note.text = "No vault is open to save in"
        list.addView(button(getString(R.string.autofill_save_not_now)) { finish() })
        // a save begun before this activity was made anew: its choices wait for its answer
        if (saveToken?.let { AutofillSave.busy(it) } == true) choices(false)
        // a save that failed (here, or before the activity was made anew) stays said over the matches' note
        saveError?.let { note.text = it }
    }

    /** The choices of the list on or off: off while a save is in flight. */
    private fun choices(on: Boolean) {
        for (i in 0 until list.childCount) list.getChildAt(i).isEnabled = on
    }

    /**
     * The sign-in saved where the person picked: the password goes to Rust once, as its own UTF-8 bytes (never in a
     * String or the JSON), read under [AutofillSave]'s lock here on the main thread (so a drop cannot clear it before
     * the worker reads it) and cleared when the call returns. The answer goes to whichever activity shows the token
     * then ([AutofillSave.done]), a rotation during the save included.
     */
    private fun save(vaultId: String, itemId: String) {
        val token = saveToken ?: return
        val picked = saving ?: run { note.text = "The sign-in to save is gone: submit the form again"; return }
        val password = AutofillSave.passwordBytes(token)
            ?: run { note.text = "The password could not be read: type it again and submit the form"; return }
        if (!AutofillSave.begin(token)) { password.fill(0); return }
        val name = nameField?.text?.toString() ?: ""
        val username = usernameField?.text?.toString() ?: picked.username
        val dir = Native.dataDir(this)
        val main = android.os.Handler(mainLooper)
        // one save at a time: the choices wait for its answer
        choices(false)
        Native.work {
            // the answer is posted whatever happens (an Error from the native call too), so the token never stays in
            // flight with its choices off
            var answer = JSONObject().put("error", "The save did not finish: try again")
            try {
                // a session the phone's lock should have locked is not saved into (a screen-off still queued)
                Native.guardVault(applicationContext)
                Native.autofillSave(dir, request, vaultId, itemId, name, username, password)?.let { answer = JSONObject(it) }
            } catch (err: Throwable) {
                android.util.Log.w("moqui-mobile", "Autofill: the save failed: ${err.javaClass.simpleName}")
            } finally {
                password.fill(0)
                val done = answer
                main.post { AutofillSave.done(token, done) }
            }
        }
    }

    /** The last save's error, said again over the save mode's note when the matches come after it (a remade activity). */
    private var saveError: String? = null

    /** A save's answer ([AutofillSave.done]): saved, the sign-in dropped and the activity done; else said, the choices back. */
    fun saved(answer: JSONObject) {
        if (answer.optBoolean("saved") && !answer.has("error")) {
            saveToken?.let { AutofillSave.drop(it) }
            Toast.makeText(this, getString(R.string.autofill_saved), Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        saveError = answer.optString("error", "The save did not finish: try again")
        note.text = saveError
        choices(true)
    }

    /** An app's own sign-in not found: the vault's sign-ins, to add this app to one (§3.12, at its first fill). */
    private fun showOthers() {
        Native.work {
            val answer = call("others", body = "")
            val items = answer.optJSONArray("items") ?: return@work
            runOnUiThread {
                for (i in 0 until items.length()) {
                    val item = items.getJSONObject(i)
                    list.addView(button("Add this app to " + item.optString("name")) {
                        addAndPick(item.optString("vaultId"), item.optString("itemId"))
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
                val dataset = dataset(values.optString("username", ""), values.optString("password", ""))
                values.optString("code", "").takeIf { it.isNotBlank() && it != "null" }?.let { copyCode(it) }
                setResult(RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, dataset))
                finish()
            }
        }
    }

    /** The dataset of the pick: Android 13's fields where there are, else the values set on the builder. */
    private fun dataset(username: String, password: String): Dataset {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val builder = Dataset.Builder()
            usernameId?.let { builder.setField(it, Field.Builder().setValue(AutofillValue.forText(username)).build()) }
            passwordId?.let { builder.setField(it, Field.Builder().setValue(AutofillValue.forText(password)).build()) }
            return builder.build()
        }
        val builder = Dataset.Builder()
        @Suppress("DEPRECATION")
        usernameId?.let { builder.setValue(it, AutofillValue.forText(username)) }
        @Suppress("DEPRECATION")
        passwordId?.let { builder.setValue(it, AutofillValue.forText(password)) }
        return builder.build()
    }

    /** The item's one-time code on the clipboard, marked sensitive so the keyboard and the clipboard preview hide it. */
    private fun copyCode(code: String) {
        val clip = ClipData.newPlainText("One-time code", code)
        clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
        getSystemService(ClipboardManager::class.java)?.setPrimaryClip(clip)
        Toast.makeText(this, "The one-time code is copied", Toast.LENGTH_SHORT).show()
    }
}
