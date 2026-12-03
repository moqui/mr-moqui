// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.os.Handler
import android.os.Looper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The app's own question before the vault's device memory keeps the open key on this phone or opens it from there
 * (the host command `vault_memory`, crates/moqui-client-tauri/src/vault.rs; plans/archive/Vault-Instances.md V5): a
 * native dialog with the app's words, never the page's, guarded as live location's Send is (other apps' overlays
 * hidden, touches through another window refused, the button enabled a second after the dialog has focus:
 * [LocationShare.guardWindow], [LocationShare.guardSend]). A server page's script can call the host itself with any
 * argument, so this dialog, not anything the page sends, is the person's consent; a restore then asks for the phone's
 * lock or a biometric too (KeyVault's `...Auth` key).
 */
object VaultConfirm {
    /** The longest the question waits for the person's answer: no answer is a no. */
    private const val WAIT_S = 60L

    /**
     * Whether the person confirmed `action`: `remember` (keep the key for `minutes`) or `restore`, asked for by the
     * vault page of `account` (the app's own record of it, `"john.doe" on moqui.example`, made plain by the host; empty
     * when it has none). No without the app's activity, with the app no longer in front when they answered, or with no
     * answer in a minute. Waits for the answer, so never on the main thread.
     */
    @JvmStatic
    fun confirm(context: Context, action: String, minutes: Int, account: String): Boolean =
        confirm(context, action, minutes, account, WAIT_S)

    /** [confirm], waiting `waitS` seconds for the answer (the device test's shorter wait). */
    internal fun confirm(context: Context, action: String, minutes: Int, account: String, waitS: Long): Boolean {
        val activity = CallManager.appActivity() ?: return false
        val app = context.applicationContext
        val asked = if (account.isBlank()) app.getString(R.string.vault_asked) else app.getString(R.string.vault_asked_by, account)
        val title: Int
        val text: String
        val accept: Int
        when (action) {
            "remember" -> {
                title = R.string.vault_remember_title
                text = app.getString(R.string.vault_remember_text, duration(app, minutes), asked)
                accept = R.string.vault_remember
            }
            "restore" -> {
                title = R.string.vault_restore_title
                text = app.getString(R.string.vault_restore_text, asked)
                accept = R.string.vault_restore
            }
            else -> return false
        }
        val waiting = CountDownLatch(1)
        var yes = false
        var shown: android.app.AlertDialog? = null
        val main = Handler(Looper.getMainLooper())
        main.post {
            if (activity.isFinishing || activity.isDestroyed) {
                waiting.countDown()
                return@post
            }
            val dialog = ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(title)
                    .setMessage(text)
                    .setPositiveButton(accept) { _, _ -> yes = true }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { waiting.countDown() }
            ) { created -> LocationShare.guardWindow(created) }
            shown = dialog
            LocationShare.guardSend(dialog)
        }
        if (!waiting.await(waitS, TimeUnit.SECONDS)) {
            main.post { shown?.dismiss() }
            return false
        }
        return LocationRules.confirmed(yes, LocationShare.foreground)
    }

    /** `minutes` as the dialog says it: "15 minutes", "1 hour", "8 hours 30 minutes", in the phone's language. */
    private fun duration(context: Context, minutes: Int): String {
        val res = context.resources
        val hours = minutes / 60
        val rest = minutes % 60
        val hoursText = res.getQuantityString(R.plurals.vault_hours, hours, hours)
        val minutesText = res.getQuantityString(R.plurals.vault_minutes, rest, rest)
        return when {
            hours == 0 -> minutesText
            rest == 0 -> hoursText
            else -> context.getString(R.string.vault_hours_minutes, hoursText, minutesText)
        }
    }
}
