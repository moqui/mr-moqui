// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.ActivityManager
import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Telephony

/**
 * The default SMS app's role (plans/archive/Comms-Messaging2.md §2, *Taking the role*): whether the app holds it, and the
 * question, asked by [SimRoleActivity] only after the app's RCS warning.
 */
object SimRole {
    /** Whether the app is the default SMS app (`RoleManager.isRoleHeld(ROLE_SMS)` from Android 10). */
    fun held(context: Context): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val roles = context.getSystemService(RoleManager::class.java) ?: return false
            return roles.isRoleAvailable(RoleManager.ROLE_SMS) && roles.isRoleHeld(RoleManager.ROLE_SMS)
        }
        return Telephony.Sms.getDefaultSmsPackage(context) == context.packageName
    }

    /**
     * Android's default apps settings (the last sign-out's Change, plans/archive/Comms-Messaging2.md §2 "Losing the role"), where
     * the user gives the texting or phone role to another app: no app can give a role back by itself. The app's own
     * settings where a phone has no such screen.
     */
    fun settings(context: Context) {
        val manage = Intent(android.provider.Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            context.startActivity(manage)
        } catch (err: android.content.ActivityNotFoundException) {
            context.startActivity(
                Intent(android.provider.Settings.ACTION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }
    }

    /** The question started: the warning, then Android's dialog; the answer goes to Rust (`SimSmsNative.roleAnswered`). */
    fun request(context: Context) {
        openOver(context, Intent(context, SimRoleActivity::class.java))
    }

    /**
     * Open [intent]'s screen over the app's own, in its task (so a switch to another app and back finds it), or in a task
     * of its own when the app shows none.
     */
    private fun openOver(context: Context, intent: Intent) {
        val main = context.packageManager.getLaunchIntentForPackage(context.packageName)?.component
        try {
            val task = context.getSystemService(ActivityManager::class.java)?.appTasks
                ?.firstOrNull { main != null && it.taskInfo?.baseActivity == main }
            if (task != null) {
                task.startActivity(context, intent, null)
                return
            }
        } catch (err: IllegalArgumentException) {
            // the task went meanwhile
        }
        context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}
