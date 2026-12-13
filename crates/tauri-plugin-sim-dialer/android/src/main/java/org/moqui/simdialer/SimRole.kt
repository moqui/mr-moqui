// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.Manifest
import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.telecom.TelecomManager
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The default phone app's role (plans/archive/Comms-Messaging2.md §3, Taking the role): whether the app holds it ([state]) and
 * asking for it ([request], the phone check's "Default phone app" row through Rust's `sim_role_request`). The asking is
 * [SimRoleActivity]'s: the app's dialog first, then Android's role dialog, then the role's permissions not granted with
 * it. The service is never turned off at run time (Android takes the role from an app that does).
 */
object SimRole {
    private const val TAG = "moqui-phone"
    const val HELD = "held"
    const val REFUSED = "refused"
    const val CANCELLED = "cancelled"

    /** How long a request waits for the person. */
    private const val WAIT_MINUTES = 10L

    /** The role's permissions the app uses: placing calls, the call log (and marking missed calls seen), the SIMs. */
    val PERMISSIONS = arrayOf(
        Manifest.permission.CALL_PHONE,
        Manifest.permission.READ_CALL_LOG,
        Manifest.permission.WRITE_CALL_LOG,
        Manifest.permission.READ_PHONE_STATE,
    )

    @Volatile private var waiting: CountDownLatch? = null
    @Volatile private var answer = CANCELLED

    /** Whether the app is the default phone app: the role (Android 10+), else Telecom's default dialer. */
    fun held(context: Context): Boolean = try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            context.getSystemService(RoleManager::class.java)?.isRoleHeld(RoleManager.ROLE_DIALER) == true
        } else {
            context.getSystemService(TelecomManager::class.java)?.defaultDialerPackage == context.packageName
        }
    } catch (err: Exception) {
        Log.w(TAG, "The role was not read: ${err.message}")
        false
    }

    /** The role's permissions not granted. */
    fun missing(context: Context): List<String> =
        PERMISSIONS.filter { context.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }

    /** `{held, missing}` as JSON (Rust's `sim_state`). */
    @JvmStatic
    fun state(context: Context): String {
        val app = context.applicationContext
        return JSONObject().put("held", held(app)).put("missing", JSONArray(missing(app))).toString()
    }

    /**
     * Ask for the role ([SimRoleActivity]) and wait for the person's answer: `held`, `refused` or `cancelled`. Held
     * with every permission already: `held` at once. One request at a time. Not on the main thread.
     */
    @JvmStatic
    fun request(context: Context): String {
        val app = context.applicationContext
        if (held(app) && missing(app).isEmpty()) return HELD
        val latch = CountDownLatch(1)
        synchronized(this) {
            if (waiting != null) return CANCELLED
            waiting = latch
            answer = CANCELLED
        }
        try {
            app.startActivity(Intent(app, SimRoleActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            latch.await(WAIT_MINUTES, TimeUnit.MINUTES)
        } catch (err: Exception) {
            Log.w(TAG, "The role was not asked: ${err.message}")
        } finally {
            synchronized(this) { waiting = null }
        }
        return answer
    }

    /** [SimRoleActivity] ended with [state]. */
    fun answered(state: String) {
        answer = state
        waiting?.countDown()
    }
}
