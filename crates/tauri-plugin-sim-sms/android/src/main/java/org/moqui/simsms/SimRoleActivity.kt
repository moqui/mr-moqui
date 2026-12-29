// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.app.role.RoleManager
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.provider.Telephony
import java.lang.ref.WeakReference
import kotlin.concurrent.thread

/**
 * The role's question (plans/archive/Comms-Messaging2.md §2, *Taking the role*), a translucent activity of the library's own
 * (it names no activity of the app's): first the app's warning that RCS chats on this SIM fall back to SMS and MMS while
 * MR Moqui is the texting app, with Continue or Cancel; only on Continue Android's role dialog
 * (`RoleManager.createRequestRoleIntent(ROLE_SMS)` from Android 10, `ACTION_CHANGE_DEFAULT` below). With the role, the
 * permissions of the library that did not come with it are asked. The answer goes to Rust: `held`, `refused` or
 * `cancelled`.
 */
class SimRoleActivity : Activity() {
    private var answered = false
    /** Android's own question (the role's, or the permissions') is up: its answer comes to this activity made again. */
    private var asking = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ObscuredTouches.refuse(window.decorView)
        // the same question made again by Android (a rotation, the dark theme) takes no one's place
        if (savedInstanceState == null) shown?.get()?.replaced()
        shown = WeakReference(this)
        asking = savedInstanceState?.getBoolean(ASKING) == true
        if (asking) return
        if (SimRole.held(this)) {
            askMissing()
            return
        }
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setTitle(R.string.sim_sms_role_title)
                .setMessage(R.string.sim_sms_rcs_warning)
                .setPositiveButton(R.string.sim_sms_role_continue) { _, _ ->
                    val ask = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        getSystemService(RoleManager::class.java).createRequestRoleIntent(RoleManager.ROLE_SMS)
                    } else {
                        Intent(Telephony.Sms.Intents.ACTION_CHANGE_DEFAULT)
                            .putExtra(Telephony.Sms.Intents.EXTRA_PACKAGE_NAME, packageName)
                    }
                    try {
                        asking = true
                        startActivityForResult(ask, ASK_ROLE)
                    } catch (err: Exception) {
                        answer("refused")
                    }
                }
                .setNegativeButton(R.string.sim_sms_role_cancel) { _, _ -> answer("cancelled") }
                .setOnCancelListener { answer("cancelled") },
        )
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(ASKING, asking)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != ASK_ROLE) return
        if (SimRole.held(this)) askMissing() else answer("refused")
    }

    /** The library's runtime permissions the role did not grant (the SIMs; notifications from Android 13), asked. */
    private fun askMissing() {
        val wanted = mutableListOf(
            Manifest.permission.READ_SMS,
            Manifest.permission.SEND_SMS,
            Manifest.permission.RECEIVE_SMS,
            Manifest.permission.RECEIVE_MMS,
            Manifest.permission.RECEIVE_WAP_PUSH,
            Manifest.permission.READ_PHONE_STATE,
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) wanted.add(Manifest.permission.POST_NOTIFICATIONS)
        val missing = wanted.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) {
            answer("held")
            return
        }
        asking = true
        requestPermissions(missing.toTypedArray(), ASK_PERMISSIONS)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == ASK_PERMISSIONS) answer("held")
    }

    override fun onDestroy() {
        // gone with no answer (another app over it, the back key on Android's dialog with no result)
        if (!answered && isFinishing) answer("cancelled")
        super.onDestroy()
    }

    /** A new question is asked: this one goes, and says nothing. */
    private fun replaced() {
        answered = true
        finish()
    }

    /** The answer to Rust, once, and the activity gone. */
    private fun answer(state: String) {
        if (answered) return
        answered = true
        val app = applicationContext
        thread(name = "sim-role-answer") {
            if (SimSmsNative.ensure(app)) SimSmsNative.roleAnswered(state)
        }
        finish()
    }

    private companion object {
        /** The question that shows. */
        var shown: WeakReference<SimRoleActivity>? = null
        const val ASKING = "asking"
        const val ASK_ROLE = 1
        const val ASK_PERMISSIONS = 2
    }
}
