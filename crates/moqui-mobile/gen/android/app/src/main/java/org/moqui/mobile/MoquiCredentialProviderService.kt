// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.provider.AuthenticationAction
import androidx.credentials.provider.BeginCreateCredentialRequest
import androidx.credentials.provider.BeginCreateCredentialResponse
import androidx.credentials.provider.BeginCreatePasswordCredentialRequest
import androidx.credentials.provider.BeginCreatePublicKeyCredentialRequest
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.BeginGetCredentialResponse
import androidx.credentials.provider.BeginGetPasswordOption
import androidx.credentials.provider.BeginGetPublicKeyCredentialOption
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.CreateEntry
import androidx.credentials.provider.CredentialProviderService
import androidx.credentials.provider.PasswordCredentialEntry
import androidx.credentials.provider.ProviderClearCredentialStateRequest
import androidx.credentials.provider.PublicKeyCredentialEntry
import org.json.JSONArray
import org.json.JSONObject

/**
 * The vault as an Android Credential Manager provider (plans/archive/Autofill-Tools.md §3.12, §3.13; Android 14 and later):
 * the OS's sign-in sheet offers the vault's passwords and passkeys to apps and to browsers, and its save sheet offers
 * to keep a new passkey or password in an open vault. The OS binds it alone (`BIND_CREDENTIAL_PROVIDER_SERVICE`).
 *
 * The query phase answers entries with no secret: a password entry for each sign-in the autofill's rules give the app
 * or the browser's site, a passkey entry for each passkey of the request's relying party, one "Unlock" action while
 * the host vault session is locked, and a save entry for each open vault (one that unlocks first while it is locked).
 * Each entry's pending intent opens [CredentialActivity], where the request comes whole and the answer is made. What
 * may be answered to whom is Rust's (src/passkey.rs): a browser's origin only from a known browser, an app's passkey
 * only for a site an item names it for.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class MoquiCredentialProviderService : CredentialProviderService() {
    override fun onBeginGetCredentialRequest(
        request: BeginGetCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginGetCredentialResponse, GetCredentialException>,
    ) {
        if (!Native.ensure(this)) {
            callback.onResult(BeginGetCredentialResponse.Builder().build())
            return
        }
        val app = applicationContext
        Native.work {
            val response = try {
                CredentialEntries.forGet(app, request)
            } catch (err: Exception) {
                Log.w(CredentialEntries.TAG, "Credentials: the query failed: ${err.javaClass.simpleName}")
                BeginGetCredentialResponse.Builder().build()
            }
            callback.onResult(response)
        }
    }

    override fun onBeginCreateCredentialRequest(
        request: BeginCreateCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginCreateCredentialResponse, CreateCredentialException>,
    ) {
        if (!Native.ensure(this)) {
            callback.onResult(BeginCreateCredentialResponse.Builder().build())
            return
        }
        val app = applicationContext
        Native.work {
            val response = try {
                CredentialEntries.forCreate(app, request)
            } catch (err: Exception) {
                Log.w(CredentialEntries.TAG, "Credentials: the save query failed: ${err.javaClass.simpleName}")
                BeginCreateCredentialResponse.Builder().build()
            }
            callback.onResult(response)
        }
    }

    /** The provider keeps no state of a sign-in (no credential remembered as the last one): nothing to clear. */
    override fun onClearCredentialStateRequest(
        request: ProviderClearCredentialStateRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<Void?, ClearCredentialException>,
    ) {
        callback.onResult(null)
    }
}

/** The calling app as Rust reads it (src/passkey.rs `Caller::of`). */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
object CredentialCaller {
    @Volatile private var allowlist: String? = null

    /**
     * The privileged browsers Android's `getOrigin` takes: Rust's known browsers (`moqui_vault::fill::app`), in Google's
     * format, read once.
     */
    private fun allowlist(context: Context): String = allowlist ?: (
        Native.passkey(Native.dataDir(context), "allowlist", "", "", "") ?: "{\"apps\":[]}"
        ).also { allowlist = it }

    /**
     * `{package, certificates, origin, originRefused, clientDataHash, requestJson, userVerified}`: the origin only when
     * the caller is a browser of the allowlist (Rust checks it again); `originRefused` when it set one and is not;
     * `userVerified` when [CredentialActivity] verified the person at this use.
     */
    fun json(
        context: Context,
        info: CallingAppInfo?,
        clientDataHash: ByteArray?,
        requestJson: String?,
        userVerified: Boolean = false,
    ): String {
        val json = JSONObject()
        if (info != null) {
            json.put("package", info.packageName)
            json.put("certificates", JSONArray(AutofillFields.fingerprints(info.signingInfo)))
            if (info.isOriginPopulated()) {
                try {
                    info.getOrigin(allowlist(context))?.let { json.put("origin", it) }
                } catch (err: IllegalStateException) {
                    json.put("originRefused", true)
                } catch (err: IllegalArgumentException) {
                    json.put("originRefused", true)
                }
            }
        }
        clientDataHash?.let { json.put("clientDataHash", CredentialRules.hex(it)) }
        requestJson?.let { json.put("requestJson", it) }
        if (userVerified) json.put("userVerified", true)
        return json.toString()
    }
}

/** The entries of the provider's answers, made by the service and again by [CredentialActivity] after an unlock. */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
object CredentialEntries {
    const val TAG = "moqui-mobile"

    fun call(context: Context, op: String, body: String, vaultId: String = "", itemId: String = ""): JSONObject =
        try {
            // a session the phone's lock should have locked is not answered from (a screen-off still queued)
            Native.guardVault(context)
            JSONObject(Native.passkey(Native.dataDir(context), op, body, vaultId, itemId) ?: "{}")
        } catch (err: org.json.JSONException) {
            JSONObject()
        }

    /**
     * A pending intent of [CredentialActivity]: mutable (the OS adds the request), one per entry by its identifier (the
     * whole of what it is for: two entries never share one, as a request code's hash could make them).
     */
    fun pending(context: Context, mode: String, kind: String, vaultId: String, itemId: String, option: Int): PendingIntent {
        val intent = Intent(context, CredentialActivity::class.java)
            .putExtra(CredentialActivity.EXTRA_MODE, mode)
            .putExtra(CredentialActivity.EXTRA_KIND, kind)
            .putExtra(CredentialActivity.EXTRA_VAULT, vaultId)
            .putExtra(CredentialActivity.EXTRA_ITEM, itemId)
            .setIdentifier(CredentialRules.identifier(mode, kind, vaultId, itemId, option))
        return PendingIntent.getActivity(
            context, CredentialRules.requestCode(mode, kind, vaultId, itemId, option), intent,
            PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
    }

    /**
     * The sign-in sheet's entries: for each password option the sign-ins of the app or site, for each passkey option
     * the passkeys of its relying party; while the vault is locked, one Unlock action. None for the app's own requests.
     */
    fun forGet(context: Context, request: BeginGetCredentialRequest): BeginGetCredentialResponse {
        val builder = BeginGetCredentialResponse.Builder()
        val info = request.callingAppInfo
        if (info?.packageName == context.packageName) return builder.build()
        var locked = false
        for ((index, option) in request.beginGetCredentialOptions.withIndex()) {
            when (option) {
                is BeginGetPasswordOption -> {
                    // a password needs the app or site that asks: none without it
                    if (info == null) continue
                    val answer = call(context, "passwords", CredentialCaller.json(context, info, null, null))
                    if (answer.optBoolean("locked")) { locked = true; continue }
                    eachItem(answer) { item ->
                        val pending = pending(context, CredentialRules.MODE_GET, CredentialRules.KIND_PASSWORD,
                            item.optString("vaultId"), item.optString("itemId"), index)
                        builder.addCredentialEntry(
                            PasswordCredentialEntry.Builder(context,
                                CredentialRules.entryTitle(item.optString("name"), item.optString("username")),
                                pending, option)
                                .setDisplayName(item.optString("name"))
                                .build()
                        )
                    }
                }
                is BeginGetPublicKeyCredentialOption -> {
                    val body = CredentialCaller.json(context, info, option.clientDataHash, option.requestJson)
                    val answer = call(context, "passkeys", body)
                    if (answer.has("error")) {
                        Log.i(TAG, "Credentials: no passkey offered: ${answer.optString("error")}")
                        continue
                    }
                    if (answer.optBoolean("locked")) { locked = true; continue }
                    eachItem(answer) { item ->
                        val pending = pending(context, CredentialRules.MODE_GET, CredentialRules.KIND_PASSKEY,
                            item.optString("vaultId"), item.optString("itemId"), index)
                        val display = item.optString("displayName").takeIf { it.isNotBlank() && it != "null" }
                        builder.addCredentialEntry(
                            PublicKeyCredentialEntry.Builder(context,
                                CredentialRules.entryTitle(item.optString("name"), item.optString("username")),
                                pending, option)
                                .setDisplayName(display ?: item.optString("name"))
                                .build()
                        )
                    }
                }
            }
        }
        if (locked) {
            val unlock = pending(context, CredentialRules.MODE_UNLOCK, "", "", "", 0)
            builder.addAuthenticationAction(AuthenticationAction(context.getString(R.string.credential_unlock), unlock))
        }
        return builder.build()
    }

    /**
     * The save sheet's entries: a passkey or a password into each open vault; while locked, one entry that unlocks
     * and then asks which vault. None when Rust refuses the caller or the relying party; one that answers
     * InvalidStateError when picked when the site already has a passkey of its exclude list in the vault.
     */
    fun forCreate(context: Context, request: BeginCreateCredentialRequest): BeginCreateCredentialResponse {
        val builder = BeginCreateCredentialResponse.Builder()
        val info = request.callingAppInfo
        if (info?.packageName == context.packageName) return builder.build()
        val (kind, body) = when (request) {
            is BeginCreatePublicKeyCredentialRequest ->
                CredentialRules.KIND_PASSKEY to CredentialCaller.json(context, info, request.clientDataHash, request.requestJson)
            is BeginCreatePasswordCredentialRequest ->
                CredentialRules.KIND_PASSWORD to CredentialCaller.json(context, info, null, null)
            else -> return builder.build()
        }
        val answer = call(context, "createBegin", body)
        if (CredentialRules.domError(answer.optString("domError")) == CredentialRules.INVALID_STATE) {
            // WebAuthn's answer to a passkey already there is InvalidStateError: the entry's activity asks Rust again
            // and answers it
            builder.addCreateEntry(
                CreateEntry.Builder(context.getString(R.string.credential_excluded),
                    pending(context, CredentialRules.MODE_CREATE, kind, "", "", 0))
                    .build()
            )
            return builder.build()
        }
        if (answer.has("error")) {
            Log.i(TAG, "Credentials: no save offered: ${answer.optString("error")}")
            return builder.build()
        }
        if (!answer.optBoolean("signedIn")) return builder.build()
        if (answer.optBoolean("locked")) {
            builder.addCreateEntry(
                CreateEntry.Builder(context.getString(R.string.credential_unlock),
                    pending(context, CredentialRules.MODE_CREATE, kind, "", "", 0))
                    .setDescription(context.getString(R.string.credential_create_locked))
                    .build()
            )
            return builder.build()
        }
        val vaults = answer.optJSONArray("vaults") ?: JSONArray()
        for (i in 0 until vaults.length()) {
            val vault = vaults.getJSONObject(i)
            builder.addCreateEntry(
                CreateEntry.Builder(vault.optString("name"),
                    pending(context, CredentialRules.MODE_CREATE, kind, vault.optString("vaultId"), "", i))
                    .setDescription(context.getString(R.string.credential_create_in))
                    .build()
            )
        }
        return builder.build()
    }

    private fun eachItem(answer: JSONObject, visit: (JSONObject) -> Unit) {
        val items = answer.optJSONArray("items") ?: return
        for (i in 0 until items.length()) visit(items.getJSONObject(i))
    }
}
