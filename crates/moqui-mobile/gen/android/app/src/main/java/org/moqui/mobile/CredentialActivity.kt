// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.annotation.RequiresApi
import androidx.credentials.CreatePasswordRequest
import androidx.credentials.CreatePasswordResponse
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPasswordOption
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PasswordCredential
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.exceptions.domerrors.DomError
import androidx.credentials.exceptions.domerrors.InvalidStateError
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.domerrors.NotSupportedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.exceptions.publickeycredential.GetPublicKeyCredentialDomException
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderCreateCredentialRequest
import androidx.credentials.provider.ProviderGetCredentialRequest
import org.json.JSONObject
import java.lang.ref.WeakReference
import java.util.UUID

/**
 * The Credential Manager provider's activity (plans/archive/Autofill-Tools.md §3.12, §3.13), each entry's pending intent of
 * [MoquiCredentialProviderService]: no WebView, its own task, not exported. It opens the vault from device memory when
 * it is locked (the biometric or the lock screen, [KeyVault], asked over this activity), as the autofill's activity
 * does, and answers the OS:
 * - **Unlock**: the sign-in sheet's entries again, now the vault is open (`setBeginGetCredentialResponse`).
 * - **A sign-in**: the picked password (`PasswordCredential`), or the picked passkey's assertion
 *   (`PublicKeyCredential`, the WebAuthn JSON Rust made after checking the caller and the relying party again).
 * - **A save**: a new passkey (`CreatePublicKeyCredentialResponse`) or password in the vault of the entry, or, from
 *   the locked entry, in the open vault the person picks here.
 *
 * The person's pick in the OS's sheet is their presence. A passkey says its user was verified only when the person
 * was verified at this use: the vault opened from device memory here, or, when it was already open, a biometric or
 * the lock screen asked before it is used ([KeyVault.verify]); with the site's `userVerification` `discouraged` none is
 * asked and the passkey says so. An operation runs once: it belongs to a token kept over a remake of the activity
 * ([CredentialFlight]), whose answer goes to the activity showing it when it comes.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialActivity : Activity() {
    companion object {
        const val EXTRA_MODE = "org.moqui.mobile.CREDENTIAL_MODE"
        const val EXTRA_KIND = "org.moqui.mobile.CREDENTIAL_KIND"
        const val EXTRA_VAULT = "org.moqui.mobile.CREDENTIAL_VAULT"
        const val EXTRA_ITEM = "org.moqui.mobile.CREDENTIAL_ITEM"
        private const val STATE_TOKEN = "token"
    }

    private lateinit var note: TextView
    private lateinit var list: LinearLayout
    private lateinit var token: String
    /** An answer was set (or the person cancelled): one only. */
    private var answered = false
    /** The vault was opened from device memory in this activity (its prompt verified the person). */
    @Volatile private var unlockedHere = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // a pick made through another app's window over this one is refused (tapjacking)
        ObscuredTouches.refuse(window.decorView)
        note = TextView(this).apply {
            setPadding(32, 32, 32, 16)
            text = getString(R.string.credential_opening)
        }
        list = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(16, 0, 16, 16) }
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; addView(note); addView(list) }
        setContentView(ScrollView(this).apply { addView(box) })
        token = savedInstanceState?.getString(STATE_TOKEN) ?: UUID.randomUUID().toString()
        if (!Native.ensure(this)) { cancel(); return }
        // made anew: an operation's answer that came meanwhile, or one still running, is not begun again
        CredentialFlight.attach(token, this)?.let { end(it); return }
        if (CredentialFlight.busy(token)) { note.text = getString(R.string.credential_working); return }
        when (intent.getStringExtra(EXTRA_MODE)) {
            CredentialRules.MODE_UNLOCK -> unlockEntries()
            CredentialRules.MODE_GET -> signIn()
            CredentialRules.MODE_CREATE -> create()
            else -> cancel()
        }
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
        outState.putString(STATE_TOKEN, token)
    }

    override fun onDestroy() {
        if (::token.isInitialized) CredentialFlight.detach(token, this)
        super.onDestroy()
    }

    private val app: Context get() = applicationContext

    private fun call(op: String, body: String, vaultId: String = "", itemId: String = ""): JSONObject =
        CredentialEntries.call(app, op, body, vaultId, itemId)

    /** The vault opened from device memory when it is locked. */
    private class Opened(val error: String?, val unlocked: Boolean)

    private fun openVault(): Opened {
        val opened = call("unlock", "{}")
        if (!opened.optBoolean("open")) {
            return Opened(opened.optString("error", app.getString(R.string.credential_not_open)), false)
        }
        val unlocked = opened.optBoolean("unlocked")
        if (unlocked) unlockedHere = true
        return Opened(null, unlocked)
    }

    /**
     * Whether the passkey may say its user was verified: yes when the vault opened from device memory in this
     * activity; else, unless the site's `userVerification` is `discouraged`, a biometric or the lock screen asked now
     * (null when the person does not confirm: refused); no prompt and no for `discouraged`.
     */
    private fun verified(userVerification: String, reason: String): Boolean? {
        if (unlockedHere) return true
        if (!CredentialRules.needsVerification(userVerification)) return false
        return if (KeyVault.verify(this, reason)) true else null
    }

    /** `task` begun once for this token, on the native code's thread; its outcome goes to the activity showing it. */
    private fun once(task: () -> CredentialFlight.Outcome) {
        if (!CredentialFlight.begin(token)) return
        note.text = getString(R.string.credential_working)
        val mode = intent.getStringExtra(EXTRA_MODE)
        Native.work {
            var outcome: CredentialFlight.Outcome = cancelled(mode, null)
            try {
                outcome = task()
            } catch (err: Exception) {
                Log.w(CredentialEntries.TAG, "Credentials: the operation failed: ${err.javaClass.simpleName}")
            } finally {
                CredentialFlight.done(token, outcome)
            }
        }
    }

    /** The Unlock action: the vault opened, then the sheet's entries as the service makes them. */
    private fun unlockEntries() {
        val request = PendingIntentHandler.retrieveBeginGetCredentialRequest(intent) ?: run { cancel(); return }
        once {
            val opened = openVault()
            if (opened.error != null) return@once cancelled(CredentialRules.MODE_UNLOCK, opened.error)
            val result = Intent()
            PendingIntentHandler.setBeginGetCredentialResponse(result, CredentialEntries.forGet(app, request))
            CredentialFlight.Outcome(RESULT_OK, result, null)
        }
    }

    /** A sign-in's pick: its password, or its passkey's assertion, checked again in Rust. */
    private fun signIn() {
        val request = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent) ?: run { cancel(); return }
        val vaultId = intent.getStringExtra(EXTRA_VAULT) ?: ""
        val itemId = intent.getStringExtra(EXTRA_ITEM) ?: ""
        val passkey = intent.getStringExtra(EXTRA_KIND) == CredentialRules.KIND_PASSKEY
        once {
            val opened = openVault()
            if (passkey) assertion(request, opened, vaultId, itemId) else passwordOf(request, opened, vaultId, itemId)
        }
    }

    private fun assertion(request: ProviderGetCredentialRequest, opened: Opened, vaultId: String, itemId: String): CredentialFlight.Outcome {
        val result = Intent()
        val option = request.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull()
        val options = option?.let { parse(it.requestJson) } ?: JSONObject()
        val verified = if (opened.error == null && option != null) {
            verified(options.optString("userVerification", "preferred"),
                app.getString(R.string.credential_verify_get, options.optString("rpId", "").ifBlank { "this site" }))
        } else {
            false
        }
        val answer = when {
            opened.error != null -> JSONObject().put("error", opened.error)
            option == null -> JSONObject().put("error", "Not a passkey request")
            verified == null -> JSONObject().put("error", app.getString(R.string.credential_not_verified))
            else -> call("assert", CredentialCaller.json(app, request.callingAppInfo, option.clientDataHash,
                option.requestJson, verified), vaultId, itemId)
        }
        val response = answer.optJSONObject("response")
        if (response != null) {
            PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(PublicKeyCredential(response.toString())))
        } else {
            PendingIntentHandler.setGetCredentialException(result,
                GetPublicKeyCredentialDomException(dom(answer.optString("domError")), message(answer)))
        }
        return CredentialFlight.Outcome(RESULT_OK, result, null)
    }

    private fun passwordOf(request: ProviderGetCredentialRequest, opened: Opened, vaultId: String, itemId: String): CredentialFlight.Outcome {
        val result = Intent()
        val answer = when {
            opened.error != null -> JSONObject().put("error", opened.error)
            request.credentialOptions.none { it is GetPasswordOption } -> JSONObject().put("error", "Not a password request")
            else -> call("password", CredentialCaller.json(app, request.callingAppInfo, null, null), vaultId, itemId)
        }
        val password = answer.optString("password", "")
        if (!answer.has("error") && password.isNotEmpty()) {
            val credential = PasswordCredential(answer.optString("username", "").takeIf { it != "null" } ?: "", password)
            PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(credential))
        } else {
            PendingIntentHandler.setGetCredentialException(result, GetCredentialUnknownException(message(answer)))
        }
        return CredentialFlight.Outcome(RESULT_OK, result, null)
    }

    /**
     * A save: into the entry's vault, or, from the locked entry (or the one of a passkey already in the vault), into
     * the open vault the person picks after Rust says where it may go.
     */
    private fun create() {
        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent) ?: run { cancel(); return }
        val vaultId = intent.getStringExtra(EXTRA_VAULT) ?: ""
        if (vaultId.isNotEmpty()) { once { save(request, vaultId) }; return }
        Native.work {
            val opened = openVault()
            if (opened.error != null) {
                runOnUiThread { end(cancelled(CredentialRules.MODE_CREATE, opened.error)) }
                return@work
            }
            val begin = call("createBegin", body(request))
            if (begin.has("error")) {
                val failed = failCreate(request, begin)
                runOnUiThread { end(failed) }
                return@work
            }
            val vaults = begin.optJSONArray("vaults")
            runOnUiThread {
                note.text = getString(R.string.credential_create_pick)
                for (i in 0 until (vaults?.length() ?: 0)) {
                    val vault = vaults!!.getJSONObject(i)
                    list.addView(Button(this).apply {
                        isAllCaps = false
                        text = vault.optString("name")
                        setOnClickListener {
                            for (j in 0 until list.childCount) list.getChildAt(j).isEnabled = false
                            once { save(request, vault.optString("vaultId")) }
                        }
                    })
                }
                if (vaults == null || vaults.length() == 0) {
                    note.text = getString(R.string.credential_no_vault)
                    list.addView(Button(this).apply {
                        isAllCaps = false
                        text = getString(R.string.credential_close)
                        setOnClickListener { cancel() }
                    })
                }
            }
        }
    }

    /** The caller and the request as Rust reads them, of a save. */
    private fun body(request: ProviderCreateCredentialRequest, userVerified: Boolean = false): String =
        when (val calling = request.callingRequest) {
            is CreatePublicKeyCredentialRequest ->
                CredentialCaller.json(app, request.callingAppInfo, calling.clientDataHash, calling.requestJson, userVerified)
            else -> CredentialCaller.json(app, request.callingAppInfo, null, null)
        }

    /** On the native code's thread: the passkey made, or the password saved, in `vaultId`. */
    private fun save(request: ProviderCreateCredentialRequest, vaultId: String): CredentialFlight.Outcome {
        val opened = openVault()
        if (opened.error != null) return failCreate(request, JSONObject().put("error", opened.error))
        val result = Intent()
        when (val calling = request.callingRequest) {
            is CreatePublicKeyCredentialRequest -> {
                val options = parse(calling.requestJson)
                val rp = options.optJSONObject("rp")
                val verified = verified(
                    options.optJSONObject("authenticatorSelection")?.optString("userVerification", "preferred") ?: "preferred",
                    app.getString(R.string.credential_verify_create,
                        rp?.optString("id", "")?.ifBlank { null } ?: rp?.optString("name", "")?.ifBlank { null } ?: "this site"),
                ) ?: return failCreate(request, JSONObject().put("error", app.getString(R.string.credential_not_verified)))
                val answer = call("register", body(request, verified), vaultId)
                val response = answer.optJSONObject("response") ?: return failCreate(request, answer)
                PendingIntentHandler.setCreateCredentialResponse(result, CreatePublicKeyCredentialResponse(response.toString()))
            }
            is CreatePasswordRequest -> {
                // the autofill's save, with the request Rust makes of the caller (a known browser's site, else the
                // app); the password as UTF-8 bytes apart from the JSON, cleared after
                val saveRequest = call("saveRequest", body(request))
                if (saveRequest.has("error")) return failCreate(request, saveRequest)
                val password = calling.password.toByteArray(Charsets.UTF_8)
                val answer = try {
                    Native.guardVault(app)
                    JSONObject(Native.autofillSave(Native.dataDir(app), saveRequest.toString(), vaultId, "", "",
                        calling.id, password) ?: "{}")
                } finally {
                    password.fill(0)
                }
                if (!answer.optBoolean("saved")) return failCreate(request, answer)
                PendingIntentHandler.setCreateCredentialResponse(result, CreatePasswordResponse())
            }
            else -> return failCreate(request, JSONObject().put("error", "Not a passkey or a password"))
        }
        return CredentialFlight.Outcome(RESULT_OK, result, null)
    }

    /** A save refused or failed: the WebAuthn error to a passkey's caller (InvalidStateError for one already there). */
    private fun failCreate(request: ProviderCreateCredentialRequest, answer: JSONObject): CredentialFlight.Outcome {
        val result = Intent()
        val error = if (request.callingRequest is CreatePublicKeyCredentialRequest) {
            CreatePublicKeyCredentialDomException(dom(answer.optString("domError")), message(answer))
        } else {
            CreateCredentialUnknownException(message(answer))
        }
        PendingIntentHandler.setCreateCredentialException(result, error)
        return CredentialFlight.Outcome(RESULT_OK, result, message(answer))
    }

    private fun parse(json: String): JSONObject = try {
        JSONObject(json)
    } catch (err: org.json.JSONException) {
        JSONObject()
    }

    private fun message(answer: JSONObject): String = answer.optString("error", "").ifBlank { "The request was not allowed" }

    private fun dom(name: String?): DomError = when (CredentialRules.domError(name)) {
        CredentialRules.SECURITY -> SecurityError()
        CredentialRules.INVALID_STATE -> InvalidStateError()
        CredentialRules.NOT_SUPPORTED -> NotSupportedError()
        else -> NotAllowedError()
    }

    /** A cancellation of `mode`'s request, with what to tell the person (none for a plain cancel). */
    private fun cancelled(mode: String?, said: String?): CredentialFlight.Outcome {
        val result = Intent()
        try {
            when (mode) {
                CredentialRules.MODE_CREATE -> PendingIntentHandler.setCreateCredentialException(result,
                    CreateCredentialCancellationException(said ?: "Cancelled"))
                CredentialRules.MODE_GET -> PendingIntentHandler.setGetCredentialException(result,
                    GetCredentialCancellationException(said ?: "Cancelled"))
            }
        } catch (err: Exception) {
            Log.w(CredentialEntries.TAG, "Credentials: the cancellation was not set: ${err.javaClass.simpleName}")
        }
        return CredentialFlight.Outcome(RESULT_CANCELED, result, said)
    }

    /** The answer set and the activity done, once; what to tell the person shown as it goes. */
    fun end(outcome: CredentialFlight.Outcome) {
        if (answered) return
        answered = true
        outcome.message?.let { Toast.makeText(app, it, Toast.LENGTH_LONG).show() }
        setResult(outcome.code, outcome.result)
        finish()
    }

    /**
     * Nothing to answer: the OS hears a cancellation (left by Back, the activity's result is the default
     * RESULT_CANCELED, which the OS takes as the same).
     */
    private fun cancel() = end(cancelled(intent.getStringExtra(EXTRA_MODE), null))
}

/**
 * The operations of [CredentialActivity] by a token its instance state keeps, so a remade activity (a configuration
 * change it does not take itself, or one the system destroyed in the background and makes again) neither begins one
 * again (a passkey made twice, an assertion signed and recorded twice) nor loses its answer: the answer goes, on the
 * main thread, to the activity showing the token then, or is held for the one made next, for [KEEP_MS] at most (a
 * password's answer among them).
 */
object CredentialFlight {
    class Outcome(val code: Int, val result: Intent, val message: String?)

    private const val KEEP_MS = 10 * 60_000L

    private val main = Handler(Looper.getMainLooper())
    private val inFlight = HashSet<String>()
    private val outcomes = HashMap<String, Outcome>()
    private val shown = HashMap<String, WeakReference<CredentialActivity>>()

    /** `activity` shows `token` now: an outcome that came while no activity showed it, taken once. */
    @Synchronized
    fun attach(token: String, activity: CredentialActivity): Outcome? {
        shown[token] = WeakReference(activity)
        return outcomes.remove(token)
    }

    /** `activity` goes (made anew, destroyed in the background, or done): its token's outcome is held for a next one. */
    @Synchronized
    fun detach(token: String, activity: CredentialActivity) {
        if (shown[token]?.get() === activity) shown.remove(token)
    }

    /** An operation of `token` begun: false when one already was. */
    @Synchronized
    fun begin(token: String): Boolean = inFlight.add(token)

    @Synchronized
    fun busy(token: String): Boolean = token in inFlight

    /**
     * `token`'s outcome, on the main thread (where an activity is never half made anew): to the activity showing it,
     * else held for the next one for [KEEP_MS], then dropped (with the answer's values).
     */
    fun done(token: String, outcome: Outcome) {
        main.post {
            val activity = synchronized(this) {
                inFlight.remove(token)
                shown[token]?.get().also { if (it == null) outcomes[token] = outcome }
            }
            if (activity != null) activity.end(outcome) else main.postDelayed({ drop(token) }, KEEP_MS)
        }
    }

    @Synchronized
    private fun drop(token: String) {
        outcomes.remove(token)
    }
}
