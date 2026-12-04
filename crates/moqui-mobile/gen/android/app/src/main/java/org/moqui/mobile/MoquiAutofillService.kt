// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.PendingIntent
import android.app.assist.AssistStructure
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.SaveCallback
import android.service.autofill.SaveRequest
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import android.widget.RemoteViews
import androidx.annotation.RequiresApi
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

/**
 * The vault's autofill service (plans/Autofill-Tools.md §3.12, AT7). The OS hands it the fields of the app in front
 * and, for a browser, the site's domain; it answers one entry, "Sign in with MR Moqui", whose authentication is
 * [AutofillActivity]: the vault opens there (device memory, a biometric or the lock screen) and the person picks the
 * sign-in. No value is in this answer: the rules (which items fill this app or site) are Rust's (src/autofill.rs), and
 * a site is taken only from a known browser by its signature.
 *
 * The app's package comes from the OS (the activity that asks), its signing certificates from the package manager;
 * never from the app's own words.
 */
@RequiresApi(Build.VERSION_CODES.R)
class MoquiAutofillService : AutofillService() {
    override fun onFillRequest(request: FillRequest, cancellationSignal: CancellationSignal, callback: FillCallback) {
        val structure = request.fillContexts.lastOrNull()?.structure ?: run { callback.onSuccess(null); return }
        val found = AutofillFields.find(structure)
        if (found.username == null && found.password == null) {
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
        val requestJson = JSONObject()
            .put("package", pkg)
            .put("certificates", JSONArray(certificates))
            .put("webDomain", found.webDomain ?: JSONObject.NULL)
            .put("webScheme", found.webScheme ?: JSONObject.NULL)
            .toString()
        val ids = listOfNotNull(found.username, found.password).toTypedArray()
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
        callback.onSuccess(FillResponse.Builder().setAuthentication(ids, sender, presentation).build())
    }

    /** Saving a new sign-in from the OS's save request is a later step (§3.12): nothing is kept. */
    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        callback.onSuccess()
    }
}

/** The fields of an autofill request: a username, a password, and the site a browser shows. */
object AutofillFields {
    class Found(val username: AutofillId?, val password: AutofillId?, val webDomain: String?, val webScheme: String?)

    fun find(structure: AssistStructure): Found {
        var username: AutofillId? = null
        var password: AutofillId? = null
        var domain: String? = null
        var scheme: String? = null
        fun walk(node: AssistStructure.ViewNode) {
            node.webDomain?.takeIf { it.isNotBlank() && domain == null }?.let {
                domain = it
                scheme = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) node.webScheme else null
            }
            val id = node.autofillId
            if (id != null && node.autofillType == View.AUTOFILL_TYPE_TEXT) {
                when (kindOf(node)) {
                    "password" -> if (password == null) password = id
                    "username" -> if (username == null) username = id
                }
            }
            for (i in 0 until node.childCount) walk(node.getChildAt(i))
        }
        for (i in 0 until structure.windowNodeCount) walk(structure.getWindowNodeAt(i).rootViewNode)
        return Found(username, password, domain, scheme)
    }

    /** A field's kind: by its autofill hints, then a web field's attributes, then its input type. */
    private fun kindOf(node: AssistStructure.ViewNode): String? {
        val hints = node.autofillHints?.map { it.lowercase() } ?: emptyList()
        if (hints.any { it.contains("password") }) return if (hints.any { it.contains("new") }) null else "password"
        if (hints.any { it == View.AUTOFILL_HINT_USERNAME.lowercase() || it == View.AUTOFILL_HINT_EMAIL_ADDRESS.lowercase() }) {
            return "username"
        }
        node.htmlInfo?.attributes?.let { attributes ->
            val map = attributes.associate { it.first.lowercase() to (it.second ?: "").lowercase() }
            val auto = map["autocomplete"] ?: ""
            if (auto.contains("new-password") || auto.contains("one-time-code")) return null
            if (map["type"] == "password") return "password"
            if (auto.contains("username") || auto.contains("email") || map["type"] == "email") return "username"
        }
        val type = node.inputType
        val variation = type and InputType.TYPE_MASK_VARIATION
        if (type and InputType.TYPE_MASK_CLASS == InputType.TYPE_CLASS_TEXT) {
            if (variation == InputType.TYPE_TEXT_VARIATION_PASSWORD || variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD) {
                return "password"
            }
            if (variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS || variation == InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS) {
                return "username"
            }
        }
        return null
    }

    /** The SHA-256 of `pkg`'s signing certificates (its current signers), lower-case hex; none when it is not found. */
    fun certificates(manager: PackageManager, pkg: String): List<String> = try {
        val info = manager.getPackageInfo(pkg, PackageManager.GET_SIGNING_CERTIFICATES)
        val signing = info.signingInfo ?: return emptyList()
        val signers = if (signing.hasMultipleSigners()) signing.apkContentsSigners else signing.signingCertificateHistory
        signers.orEmpty().map { signature ->
            MessageDigest.getInstance("SHA-256").digest(signature.toByteArray()).joinToString("") { "%02x".format(it) }
        }
    } catch (err: PackageManager.NameNotFoundException) {
        emptyList()
    }
}
