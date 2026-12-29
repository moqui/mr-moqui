// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.Activity
import android.app.AlertDialog
import android.app.role.RoleManager
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.telecom.TelecomManager
import android.util.Log
import java.lang.ref.WeakReference

/**
 * Asking for the default phone app's role ([SimRole.request]), translucent over the app: the app's dialog first, which
 * says what the role means and that emergency calls stay with the carrier; only its Continue asks Android
 * ([askRole]: `RoleManager.createRequestRoleIntent(ROLE_DIALER)` from Android 10, `ACTION_CHANGE_DEFAULT_DIALER` with
 * the package below); then the role's permissions Android did not grant with it. It ends with the answer.
 */
class SimRoleActivity : Activity() {
    private var done = false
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
        if (SimRole.held(this)) askPermissions() else explain()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(ASKING, asking)
    }

    /** The app's dialog: Continue asks Android for the role, anything else cancels. */
    private fun explain() {
        var asked = false
        ObscuredTouches.show(
            AlertDialog.Builder(this)
                .setTitle(R.string.simdialer_role_title)
                .setMessage(R.string.simdialer_role_reason)
                .setPositiveButton(R.string.simdialer_continue) { _, _ ->
                    asked = true
                    askRole()
                }
                .setNegativeButton(R.string.simdialer_cancel, null)
                .setOnDismissListener { if (!asked) finishWith(SimRole.CANCELLED) }
        )
    }

    /** Android's own question for the role. */
    private fun askRole() {
        val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            getSystemService(RoleManager::class.java)?.createRequestRoleIntent(RoleManager.ROLE_DIALER)
        } else {
            Intent(TelecomManager.ACTION_CHANGE_DEFAULT_DIALER)
                .putExtra(TelecomManager.EXTRA_CHANGE_DEFAULT_DIALER_PACKAGE_NAME, packageName)
        }
        if (intent == null) {
            finishWith(SimRole.REFUSED)
            return
        }
        try {
            asking = true
            startActivityForResult(intent, ASK_ROLE)
        } catch (err: Exception) {
            Log.w(TAG, "Android's role dialog did not open: ${err.message}")
            finishWith(SimRole.REFUSED)
        }
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != ASK_ROLE) return
        if (SimRole.held(this)) askPermissions() else finishWith(SimRole.REFUSED)
    }

    /** The role's permissions not granted with it, asked now that the person chose the app. */
    private fun askPermissions() {
        val missing = SimRole.missing(this)
        if (missing.isEmpty()) {
            finishWith(SimRole.HELD)
            return
        }
        asking = true
        requestPermissions(missing.toTypedArray(), ASK_PERMISSIONS)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == ASK_PERMISSIONS) finishWith(SimRole.HELD)
    }

    /** A new question is asked: this one goes, and says nothing. */
    private fun replaced() {
        done = true
        finish()
    }

    private fun finishWith(state: String) {
        if (done) return
        done = true
        SimRole.answered(state)
        finish()
    }

    override fun onDestroy() {
        // ended by the system or the back button before an answer
        if (isFinishing && !done) {
            done = true
            SimRole.answered(if (SimRole.held(this)) SimRole.HELD else SimRole.CANCELLED)
        }
        super.onDestroy()
    }

    companion object {
        /** The question that shows. */
        private var shown: WeakReference<SimRoleActivity>? = null
        private const val TAG = "moqui-phone"
        private const val ASKING = "asking"
        private const val ASK_ROLE = 7301
        private const val ASK_PERMISSIONS = 7302
    }
}
