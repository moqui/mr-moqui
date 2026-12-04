// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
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

/**
 * The Credential Manager provider's activity (plans/Autofill-Tools.md §3.12, §3.13), each entry's pending intent of
 * [MoquiCredentialProviderService]: no WebView, its own task, not exported. It opens the vault from device memory when
 * it is locked (the biometric or the lock screen, [KeyVault], asked over this activity), as the autofill's activity
 * does, and answers the OS:
 * - **Unlock**: the sign-in sheet's entries again, now the vault is open (`setBeginGetCredentialResponse`).
 * - **A sign-in**: the picked password (`PasswordCredential`), or the picked passkey's assertion
 *   (`PublicKeyCredential`, the WebAuthn JSON Rust made after checking the caller and the relying party again).
 * - **A save**: a new passkey (`CreatePublicKeyCredentialResponse`) or password in the vault of the entry, or, from
 *   the locked entry, in the open vault the person picks here.
 *
 * The person's pick in the OS's sheet is their presence; the vault open on this phone is the verification.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialActivity : Activity() {
    companion object {
        const val EXTRA_MODE = "org.moqui.mobile.CREDENTIAL_MODE"
        const val EXTRA_KIND = "org.moqui.mobile.CREDENTIAL_KIND"
        const val EXTRA_VAULT = "org.moqui.mobile.CREDENTIAL_VAULT"
        const val EXTRA_ITEM = "org.moqui.mobile.CREDENTIAL_ITEM"
    }

    private lateinit var note: TextView
    private lateinit var list: LinearLayout
    /** An answer was set (or the person cancelled): one only. */
    private var answered = false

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
        if (!Native.ensure(this)) { cancel(); return }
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

    private fun call(op: String, body: String, vaultId: String = "", itemId: String = ""): JSONObject =
        CredentialEntries.call(this, op, body, vaultId, itemId)

    /** The vault opened from device memory when it is locked: null when open, else what to tell the person. */
    private fun openVault(): String? {
        val opened = call("unlock", "{}")
        return if (opened.optBoolean("open")) null else opened.optString("error", getString(R.string.credential_not_open))
    }

    /** The vault did not open: said, with Close (a cancellation). */
    private fun say(said: String) = runOnUiThread {
        note.text = said
        list.addView(Button(this).apply {
            isAllCaps = false
            text = getString(R.string.credential_close)
            setOnClickListener { cancel() }
        })
    }

    /** The Unlock action: the vault opened, then the sheet's entries as the service makes them. */
    private fun unlockEntries() {
        val request = PendingIntentHandler.retrieveBeginGetCredentialRequest(intent) ?: run { cancel(); return }
        Native.work {
            openVault()?.let { say(it); return@work }
            val response = CredentialEntries.forGet(applicationContext, request)
            runOnUiThread {
                val result = Intent()
                PendingIntentHandler.setBeginGetCredentialResponse(result, response)
                finishWith(result)
            }
        }
    }

    /** A sign-in's pick: its password, or its passkey's assertion, checked again in Rust. */
    private fun signIn() {
        val request = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent) ?: run { cancel(); return }
        val vaultId = intent.getStringExtra(EXTRA_VAULT) ?: ""
        val itemId = intent.getStringExtra(EXTRA_ITEM) ?: ""
        val passkey = intent.getStringExtra(EXTRA_KIND) == CredentialRules.KIND_PASSKEY
        Native.work {
            val closed = openVault()
            val result = Intent()
            if (passkey) {
                val option = request.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull()
                val answer = when {
                    closed != null -> JSONObject().put("error", closed)
                    option == null -> JSONObject().put("error", "Not a passkey request")
                    else -> call("assert", CredentialCaller.json(this, request.callingAppInfo, option.clientDataHash,
                        option.requestJson), vaultId, itemId)
                }
                val response = answer.optJSONObject("response")
                if (response != null) {
                    PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(PublicKeyCredential(response.toString())))
                } else {
                    PendingIntentHandler.setGetCredentialException(result,
                        GetPublicKeyCredentialDomException(dom(answer.optString("domError")), message(answer)))
                }
            } else {
                passwordOf(request, closed, vaultId, itemId, result)
            }
            runOnUiThread { finishWith(result) }
        }
    }

    private fun passwordOf(request: ProviderGetCredentialRequest, closed: String?, vaultId: String, itemId: String, result: Intent) {
        val answer = when {
            closed != null -> JSONObject().put("error", closed)
            request.credentialOptions.none { it is GetPasswordOption } -> JSONObject().put("error", "Not a password request")
            else -> call("password", CredentialCaller.json(this, request.callingAppInfo, null, null), vaultId, itemId)
        }
        val password = answer.optString("password", "")
        if (!answer.has("error") && password.isNotEmpty()) {
            val credential = PasswordCredential(answer.optString("username", "").takeIf { it != "null" } ?: "", password)
            PendingIntentHandler.setGetCredentialResponse(result, GetCredentialResponse(credential))
        } else {
            PendingIntentHandler.setGetCredentialException(result, GetCredentialUnknownException(message(answer)))
        }
    }

    /** A save: into the entry's vault, or, from the locked entry, into the open vault the person picks. */
    private fun create() {
        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent) ?: run { cancel(); return }
        val vaultId = intent.getStringExtra(EXTRA_VAULT) ?: ""
        Native.work {
            openVault()?.let { say(it); return@work }
            if (vaultId.isNotEmpty()) { save(request, vaultId); return@work }
            val begin = call("createBegin", body(request))
            if (begin.has("error")) { runOnUiThread { failCreate(begin) }; return@work }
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
                            Native.work { save(request, vault.optString("vaultId")) }
                        }
                    })
                }
                if (vaults == null || vaults.length() == 0) note.text = getString(R.string.credential_no_vault)
            }
        }
    }

    /** The caller and the request as Rust reads them, of a save. */
    private fun body(request: ProviderCreateCredentialRequest): String = when (val calling = request.callingRequest) {
        is CreatePublicKeyCredentialRequest ->
            CredentialCaller.json(this, request.callingAppInfo, calling.clientDataHash, calling.requestJson)
        else -> CredentialCaller.json(this, request.callingAppInfo, null, null)
    }

    /** On the native code's thread: the passkey made, or the password saved, in `vaultId`, and the answer set. */
    private fun save(request: ProviderCreateCredentialRequest, vaultId: String) {
        val result = Intent()
        when (val calling = request.callingRequest) {
            is CreatePublicKeyCredentialRequest -> {
                val answer = call("register", body(request), vaultId)
                val response = answer.optJSONObject("response")
                if (response == null) { runOnUiThread { failCreate(answer) }; return }
                PendingIntentHandler.setCreateCredentialResponse(result, CreatePublicKeyCredentialResponse(response.toString()))
            }
            is CreatePasswordRequest -> {
                // the autofill's save, with the request Rust makes of the caller (a known browser's site, else the
                // app); the password as UTF-8 bytes apart from the JSON, cleared after
                val saveRequest = call("saveRequest", body(request))
                if (saveRequest.has("error")) { runOnUiThread { failCreate(saveRequest) }; return }
                val password = calling.password.toByteArray(Charsets.UTF_8)
                val answer = try {
                    JSONObject(Native.autofillSave(Native.dataDir(this), saveRequest.toString(), vaultId, "", "",
                        calling.id, password) ?: "{}")
                } finally {
                    password.fill(0)
                }
                if (!answer.optBoolean("saved")) { runOnUiThread { failCreate(answer) }; return }
                PendingIntentHandler.setCreateCredentialResponse(result, CreatePasswordResponse())
            }
            else -> { runOnUiThread { failCreate(JSONObject().put("error", "Not a passkey or a password")) }; return }
        }
        runOnUiThread { finishWith(result) }
    }

    /** A save refused or failed: the WebAuthn error to a passkey's caller, else an unknown error. */
    private fun failCreate(answer: JSONObject) {
        val result = Intent()
        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent)
        val error = if (request?.callingRequest is CreatePublicKeyCredentialRequest) {
            CreatePublicKeyCredentialDomException(dom(answer.optString("domError")), message(answer))
        } else {
            CreateCredentialUnknownException(message(answer))
        }
        PendingIntentHandler.setCreateCredentialException(result, error)
        finishWith(result)
    }

    private fun message(answer: JSONObject): String = answer.optString("error", "").ifBlank { "The request was not allowed" }

    private fun dom(name: String?): DomError = when (CredentialRules.domError(name)) {
        CredentialRules.SECURITY -> SecurityError()
        CredentialRules.INVALID_STATE -> InvalidStateError()
        CredentialRules.NOT_SUPPORTED -> NotSupportedError()
        else -> NotAllowedError()
    }

    private fun finishWith(result: Intent) {
        if (answered) return
        answered = true
        setResult(RESULT_OK, result)
        finish()
    }

    /**
     * Nothing to answer: the OS hears a cancellation (left by Back, the activity's result is the default
     * RESULT_CANCELED, which the OS takes as the same).
     */
    private fun cancel() {
        if (answered) return
        answered = true
        val result = Intent()
        try {
            when (intent.getStringExtra(EXTRA_MODE)) {
                CredentialRules.MODE_CREATE -> PendingIntentHandler.setCreateCredentialException(result,
                    CreateCredentialCancellationException("Cancelled"))
                CredentialRules.MODE_GET -> PendingIntentHandler.setGetCredentialException(result,
                    GetCredentialCancellationException("Cancelled"))
            }
        } catch (err: Exception) {
            Log.w(CredentialEntries.TAG, "Credentials: the cancellation was not set: ${err.javaClass.simpleName}")
        }
        setResult(RESULT_CANCELED, result)
        finish()
    }
}
