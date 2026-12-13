// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * Debug builds only (src/debug): a push injected by adb, through the same handler as FCM's, for a check without a
 * Firebase project. Only the shell (which holds android.permission.DUMP) may send it:
 *
 *   adb shell cmd deviceidle tempwhitelist -d 60000 org.moqui.mobile   # as a high-priority FCM message allows
 *   adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind ring --es callSessionId 100100 \
 *       --es pushId 100050 --es caller 'John Doe' --es video false --el ringSeconds 40
 *   adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind ringEnded --es callSessionId 100100 --es reason timedOut
 *   adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind token --es token debug-token-1
 *   adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind debugChat \
 *       --es payload '{"kind":"message","account":"a1","chatRoomId":"100","eventSeq":5,"senderName":"Ann","snippet":"Hi"}'
 *   adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind debugChats --es payloads '[{...}, {...}]'
 *
 * `pushId` is the account's registration (`subscriptionId` in the app's `client/push.json`); a ring that is no
 * account's here is dropped. `ringSeconds` is the time it rings, as the server sends it.
 */
class DebugRingReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val extras = intent.extras ?: return
        val data = HashMap<String, String>()
        for (key in extras.keySet()) {
            @Suppress("DEPRECATION")
            extras.get(key)?.let { data[key] = it.toString() }
        }
        Log.i("moqui-push", "A debug push of kind ${data["kind"]}")
        if (data["kind"] == "token") {
            data["token"]?.let { Push.token(context, it) }
        } else if (data["kind"] == "debugChat") {
            // an opened chat payload, as Rust gives it (with its account): shown with no server or Firebase
            data["payload"]?.let { ChatNotifications.show(context, org.json.JSONObject(it)) }
        } else if (data["kind"] == "debugChats") {
            // several opened payloads (a JSON array) shown back to back, as a burst of pushes comes
            data["payloads"]?.let { list ->
                val all = org.json.JSONArray(list)
                for (i in 0 until all.length()) ChatNotifications.show(context, all.getJSONObject(i))
            }
        } else {
            Push.onMessage(context, data)
        }
    }
}
