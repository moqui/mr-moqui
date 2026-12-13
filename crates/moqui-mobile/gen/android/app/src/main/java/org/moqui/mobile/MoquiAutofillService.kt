// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.PendingIntent
import android.app.assist.AssistStructure
import android.content.Intent
import android.content.IntentSender
import android.content.pm.PackageManager
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.service.autofill.AutofillService
import android.service.autofill.Dataset
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.Presentations
import android.service.autofill.SaveCallback
import android.service.autofill.SaveInfo
import android.service.autofill.SaveRequest
import android.view.View
import android.view.autofill.AutofillId
import android.widget.RemoteViews
import androidx.annotation.RequiresApi
import org.json.JSONArray
import org.json.JSONObject
import java.lang.ref.WeakReference
import java.security.MessageDigest
import java.util.UUID

/**
 * The vault's autofill service (plans/archive/Autofill-Tools.md §3.12, AT7). The OS hands it the fields of the app in front
 * and, for a browser, the site's domain; it answers one entry, "Sign in with MR Moqui", whose authentication is
 * [AutofillActivity]: the vault opens there (device memory, a biometric or the lock screen) and the person picks the
 * sign-in. No value is in this answer: the rules (which items fill this app or site) are Rust's (src/autofill.rs), and
 * a site is taken only from a known browser by its signature. The answer names the password field to save
 * ([SaveInfo]), so the OS offers to save a sign-in typed there; the save request opens [AutofillActivity] in its save
 * mode, where the person picks a vault for a new sign-in or a matching one to update.
 *
 * The app's package comes from the OS (the activity that asks), its signing certificates from the package manager;
 * never from the app's own words.
 */
@RequiresApi(Build.VERSION_CODES.R)
class MoquiAutofillService : AutofillService() {
    override fun onFillRequest(request: FillRequest, cancellationSignal: CancellationSignal, callback: FillCallback) {
        val structure = request.fillContexts.lastOrNull()?.structure ?: run { callback.onSuccess(null); return }
        val found = AutofillFields.find(structure)
        if (found.username == null && found.password == null && found.newPassword == null) {
            callback.onSuccess(null)
            return
        }
        val pkg = structure.activityComponent.packageName
        // the app's own fields are not filled by its own vault service
        if (pkg == packageName) {
            callback.onSuccess(null)
            return
        }
        val certificates = AutofillFields.certificates(packageManager, pkg)
        if (certificates.isEmpty()) {
            callback.onSuccess(null)
            return
        }
        val response = FillResponse.Builder()
        // a password typed (or a new one) is offered to save: the password required, the username with it
        val savePassword = found.newPassword ?: found.password
        if (savePassword != null) {
            val type = SaveInfo.SAVE_DATA_TYPE_PASSWORD or (if (found.username != null) SaveInfo.SAVE_DATA_TYPE_USERNAME else 0)
            val info = SaveInfo.Builder(type, arrayOf(savePassword))
                // a browser's or a web view's form goes with the page, not with its views' values
                .setFlags(SaveInfo.FLAG_SAVE_ON_ALL_VIEWS_INVISIBLE)
            found.username?.let { info.setOptionalIds(arrayOf(it)) }
            response.setSaveInfo(info.build())
        }
        val ids = listOfNotNull(found.username, found.password).toTypedArray()
        if (ids.isNotEmpty()) {
            val requestJson = AutofillFields.requestJson(pkg, certificates, found)
            val intent = Intent(this, AutofillActivity::class.java)
                .putExtra(AutofillActivity.EXTRA_REQUEST, requestJson)
                .putExtra(AutofillActivity.EXTRA_USERNAME_ID, found.username)
                .putExtra(AutofillActivity.EXTRA_PASSWORD_ID, found.password)
            val sender = PendingIntent.getActivity(
                this, requestJson.hashCode(), intent,
                PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE
            ).intentSender
            val presentation = RemoteViews(packageName, android.R.layout.simple_list_item_1).apply {
                setTextViewText(android.R.id.text1, getString(R.string.autofill_unlock))
            }
            response.addDataset(locked(ids, sender, presentation))
        }
        callback.onSuccess(response.build())
    }

    /**
     * The one entry, a dataset with no value that needs [AutofillActivity] (a dataset's authentication, whose result
     * is the dataset that fills: a response's would have to be a new response, a second tap), by Android 13's
     * presentations where there are, else its RemoteViews.
     */
    private fun locked(ids: Array<AutofillId>, sender: IntentSender, presentation: RemoteViews): Dataset {
        val dataset = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Dataset.Builder(Presentations.Builder().setMenuPresentation(presentation).build()).also { builder ->
                for (id in ids) builder.setField(id, null)
            }
        } else {
            @Suppress("DEPRECATION")
            Dataset.Builder(presentation).also { builder ->
                @Suppress("DEPRECATION")
                for (id in ids) builder.setValue(id, null)
            }
        }
        return dataset.setAuthentication(sender).build()
    }

    /**
     * A sign-in the person typed, the OS asking to save it: its username and password read from the request's screens
     * (the last screen's first, a sign-in over two screens too), held in this process only ([AutofillSave]) and the
     * save mode of [AutofillActivity] opened, which unlocks the vault and asks where it goes. Nothing is kept without
     * the person's pick, and no value is in the intent.
     */
    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        val contexts = request.fillContexts
        val structure = contexts.lastOrNull()?.structure ?: run { callback.onSuccess(); return }
        val pkg = structure.activityComponent.packageName
        if (pkg == packageName) {
            callback.onSuccess()
            return
        }
        val picked = AutofillRules.pick(contexts.flatMap { AutofillFields.values(it.structure) })
        val certificates = AutofillFields.certificates(packageManager, pkg)
        if (picked == null || certificates.isEmpty()) {
            picked?.password?.fill('\u0000')
            callback.onSuccess()
            return
        }
        val found = contexts.asReversed().map { AutofillFields.find(it.structure) }.firstOrNull { it.webDomain != null }
            ?: AutofillFields.find(structure)
        val token = AutofillSave.hold(picked)
        val intent = Intent(this, AutofillActivity::class.java)
            .putExtra(AutofillActivity.EXTRA_REQUEST, AutofillFields.requestJson(pkg, certificates, found))
            .putExtra(AutofillActivity.EXTRA_SAVE, token)
        val sender = PendingIntent.getActivity(
            this, token.hashCode(), intent,
            PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_IMMUTABLE
        ).intentSender
        callback.onSuccess(sender)
    }
}

/**
 * A sign-in to save held in the app's process between the save request and [AutofillActivity]'s save mode, by a random
 * token the intent carries: no value goes through the OS. The activity reads it ([peek]) for as long as it is there,
 * again when it is made anew (a rotation, a theme or font change), and [drop]s it when the save is done or the person
 * leaves; one not dropped within [KEEP_MS] is cleared by a timer, whether or not the activity ever opened.
 *
 * A save in flight belongs to the token, not to an activity: its answer goes to the activity showing the token when it
 * comes ([attach]), or waits for the next one made anew ([outcome]), so a rotation during a save neither loses its
 * answer nor offers the choices again while it runs ([busy]).
 */
object AutofillSave {
    private const val KEEP_MS = 10 * 60_000L

    private val held = HashMap<String, AutofillRules.Picked>()
    private val timer = Handler(Looper.getMainLooper())
    private val inFlight = HashSet<String>()
    private val outcomes = HashMap<String, JSONObject>()
    private val shown = HashMap<String, WeakReference<AutofillActivity>>()

    @Synchronized
    fun hold(picked: AutofillRules.Picked): String {
        val token = UUID.randomUUID().toString()
        held[token] = picked
        timer.postDelayed({ drop(token) }, KEEP_MS)
        return token
    }

    /** The sign-in of `token`, left held; null when it was dropped or its time passed. */
    @Synchronized
    fun peek(token: String): AutofillRules.Picked? = held[token]

    /**
     * The password of `token`'s sign-in as UTF-8 bytes, copied under the lock (so a [drop] cannot clear it half read);
     * null when it is gone or does not encode. The caller clears the bytes.
     */
    @Synchronized
    fun passwordBytes(token: String): ByteArray? = held[token]?.let { AutofillRules.utf8(it.password) }

    /** The sign-in of `token` gone, its password cleared. */
    @Synchronized
    fun drop(token: String) {
        held.remove(token)?.password?.fill('\u0000')
        outcomes.remove(token)
    }

    /** The activity showing `token` now (each one made anew attaches itself). */
    @Synchronized
    fun attach(token: String, activity: AutofillActivity) {
        shown[token] = WeakReference(activity)
    }

    @Synchronized
    fun detach(token: String, activity: AutofillActivity) {
        if (shown[token]?.get() === activity) shown.remove(token)
    }

    /** A save of `token` begun: false when one is already in flight. */
    @Synchronized
    fun begin(token: String): Boolean = inFlight.add(token)

    /** Whether a save of `token` is in flight. */
    @Synchronized
    fun busy(token: String): Boolean = token in inFlight

    /** The answer of a save that came while no activity showed `token`, taken once. */
    @Synchronized
    fun outcome(token: String): JSONObject? = outcomes.remove(token)

    /** A save's answer, on the main thread: to the activity showing `token`, else kept for the next one. */
    fun done(token: String, answer: JSONObject) {
        val activity = synchronized(this) {
            inFlight.remove(token)
            // kept for a remade activity only while the sign-in is held: a dropped token (Back, the timer) keeps nothing
            shown[token]?.get().also { if (it == null && held.containsKey(token)) outcomes[token] = answer }
        }
        activity?.saved(answer)
    }
}

/** The fields of an autofill request: a username, a password, a new password, and the site a browser shows. */
object AutofillFields {
    class Found(
        val username: AutofillId?,
        val password: AutofillId?,
        val newPassword: AutofillId?,
        val webDomain: String?,
        val webScheme: String?,
    )

    fun find(structure: AssistStructure): Found {
        var username: AutofillId? = null
        var password: AutofillId? = null
        var newPassword: AutofillId? = null
        var domain: String? = null
        var scheme: String? = null
        walk(structure) { node ->
            node.webDomain?.takeIf { it.isNotBlank() && domain == null }?.let {
                domain = it
                scheme = node.webScheme
            }
            val id = node.autofillId
            if (id != null && node.autofillType == View.AUTOFILL_TYPE_TEXT) {
                when (kindOf(node)) {
                    AutofillRules.PASSWORD -> if (password == null) password = id
                    AutofillRules.NEW_PASSWORD -> if (newPassword == null) newPassword = id
                    AutofillRules.USERNAME -> if (username == null) username = id
                }
            }
        }
        return Found(username, password, newPassword, domain, scheme)
    }

    /** Each username and password field of a save request's screen with the text it holds, in the views' order. */
    fun values(structure: AssistStructure): List<Pair<String, CharSequence?>> {
        val out = ArrayList<Pair<String, CharSequence?>>()
        walk(structure) { node ->
            if (node.autofillType == View.AUTOFILL_TYPE_TEXT) {
                kindOf(node)?.let { kind -> out.add(kind to node.autofillValue?.takeIf { it.isText }?.textValue) }
            }
        }
        return out
    }

    /** The request Rust reads (src/autofill.rs `Request::of`): the package, its certificates, a browser's site. */
    fun requestJson(pkg: String, certificates: List<String>, found: Found): String = JSONObject()
        .put("package", pkg)
        .put("certificates", JSONArray(certificates))
        .put("webDomain", found.webDomain ?: JSONObject.NULL)
        .put("webScheme", found.webScheme ?: JSONObject.NULL)
        .toString()

    private fun walk(structure: AssistStructure, visit: (AssistStructure.ViewNode) -> Unit) {
        fun node(view: AssistStructure.ViewNode) {
            visit(view)
            for (i in 0 until view.childCount) node(view.getChildAt(i))
        }
        for (i in 0 until structure.windowNodeCount) node(structure.getWindowNodeAt(i).rootViewNode)
    }

    /** A field's kind ([AutofillRules.kind]). */
    private fun kindOf(node: AssistStructure.ViewNode): String? = AutofillRules.kind(
        node.autofillHints?.toList() ?: emptyList(),
        node.htmlInfo?.attributes?.associate { it.first.lowercase() to (it.second ?: "") },
        node.inputType,
    )

    /**
     * The SHA-256 of `pkg`'s signing certificates, lower-case hex, the current signer first; none when it is not found.
     * A rotated app's history comes oldest first from Android, so it is reversed: Rust pins an app it adds or saves to
     * the first (src/autofill.rs), never a retired key, and matches an item by any of them.
     */
    @RequiresApi(Build.VERSION_CODES.P)
    fun certificates(manager: PackageManager, pkg: String): List<String> = try {
        val info = manager.getPackageInfo(pkg, PackageManager.GET_SIGNING_CERTIFICATES)
        info.signingInfo?.let { fingerprints(it) } ?: emptyList()
    } catch (err: PackageManager.NameNotFoundException) {
        emptyList()
    }

    /**
     * The SHA-256 of the certificates of `signing`, lower-case hex, the current signer first (the autofill's from the
     * package manager, the Credential Manager's from its CallingAppInfo).
     */
    @RequiresApi(Build.VERSION_CODES.P)
    fun fingerprints(signing: android.content.pm.SigningInfo): List<String> {
        val signers = if (signing.hasMultipleSigners()) {
            signing.apkContentsSigners.orEmpty().toList()
        } else {
            signing.signingCertificateHistory.orEmpty().reversed()
        }
        return signers.map { signature ->
            MessageDigest.getInstance("SHA-256").digest(signature.toByteArray()).joinToString("") { "%02x".format(it) }
        }
    }
}
