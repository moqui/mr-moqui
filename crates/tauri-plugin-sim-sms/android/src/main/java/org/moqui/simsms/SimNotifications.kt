// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.ContactsContract
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.graphics.drawable.IconCompat
import org.json.JSONObject
import java.security.SecureRandom

/**
 * A received text's notification (plans/archive/Comms-Messaging2.md §2): the library posts its own, on its channel "Texts", a
 * MessagingStyle of the sender's name and photo from the phone's contacts (`ContactsContract.PhoneLookup`), with Reply
 * (RemoteInput, sent on the same SIM), Mark read, and Copy code for a text with a one-time code (as the app's chat
 * notifications have); a tap opens the thread in the app. One a thread (its id), taken off when the thread is read,
 * here or (with the sync on) on another device, whose clear the app hands the crate.
 */
object SimNotifications {
    private const val CHANNEL = "sim-texts"
    private const val WORK_CHANNEL = "sim-texts-work"
    private const val TAG = "sim"
    const val ACTION_REPLY = "org.moqui.simsms.REPLY"
    const val ACTION_READ = "org.moqui.simsms.READ"
    const val ACTION_OPEN = "org.moqui.simsms.OPEN"
    const val ACTION_COPY = "org.moqui.simsms.COPY"
    const val REPLY_KEY = "reply"
    /** The query parameter of Copy code's data URI (never an extra, which a fill-in could change). */
    const val CODE = "code"
    private const val PREFS = "sim-sms"

    /** `Notification.FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY` (Android 15), which a post again must not carry. */
    private const val LIFETIME_EXTENDED = 0x10000

    /** How long a cancel after a post again waits for Android to have posted it. */
    private const val REPOST_MS = 1000L

    /** The extra naming the message a thread's notification shows ([SimNotifyRules.stamp]). */
    private const val STAMP = "org.moqui.simsms.shown"

    private fun channels(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, context.getString(R.string.sim_sms_channel), NotificationManager.IMPORTANCE_HIGH)
                .apply { description = context.getString(R.string.sim_sms_channel_description) },
        )
        manager.createNotificationChannel(
            NotificationChannel(WORK_CHANNEL, context.getString(R.string.sim_sms_work_channel), NotificationManager.IMPORTANCE_MIN),
        )
    }

    /** The key a tap's intent carries, so only the library's own notifications open a thread through the activity. */
    fun openKey(context: Context): String {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.getString("openKey", null)?.let { return it }
        val bytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val key = bytes.joinToString("") { "%02x".format(it) }
        prefs.edit().putString("openKey", key).apply()
        return key
    }

    /** The sender's name and photo from the phone's contacts, when the app may read them. */
    private fun person(context: Context, number: String): Person {
        val builder = Person.Builder().setName(number).setKey(number)
        if (context.checkSelfPermission(Manifest.permission.READ_CONTACTS) != PackageManager.PERMISSION_GRANTED) {
            return builder.build()
        }
        try {
            val uri = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(number))
            context.contentResolver.query(
                uri, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME, ContactsContract.PhoneLookup.PHOTO_URI), null, null, null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    cursor.getString(0)?.let { builder.setName(it) }
                    cursor.getString(1)?.let { photo ->
                        context.contentResolver.openInputStream(Uri.parse(photo))?.use { input ->
                            BitmapFactory.decodeStream(input)?.let { builder.setIcon(IconCompat.createWithBitmap(it)) }
                        }
                    }
                }
            }
        } catch (err: Exception) {
            // the number alone
        }
        return builder.build()
    }

    /** A received text (its row's JSON) notified, unless notifications are off. */
    fun show(context: Context, row: JSONObject) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        channels(context)
        val threadId = row.optLong("threadId")
        val subId = if (row.isNull("subId")) -1 else row.optInt("subId", -1)
        val sender = row.optJSONObject("sender")?.optString("raw") ?: ""
        val text = row.optString("text").ifEmpty {
            if ((row.optJSONArray("parts")?.length() ?: 0) > 0) context.getString(R.string.sim_sms_picture) else ""
        }
        val group = (row.optJSONArray("recipients")?.length() ?: 0) > 1
        val style = NotificationCompat.MessagingStyle(Person.Builder().setName(context.getString(R.string.sim_sms_me)).build())
            .setGroupConversation(group)
            .addMessage(text, row.optLong("date", System.currentTimeMillis()), person(context, sender))
        // mutable for its RemoteInput: the thread and SIM are in its data URI, which a fill-in cannot change
        val reply = SimSms.ownBroadcast(context, ACTION_REPLY, "$threadId/$subId") {}
        val read = PendingIntent.getBroadcast(
            context, threadId.toInt(),
            Intent(context, SimSentReceiver::class.java).setAction(ACTION_READ)
                .setData(Uri.parse("simsms://read/$threadId")).putExtra("threadId", threadId),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val open = PendingIntent.getActivity(
            context, threadId.toInt(),
            Intent(context, SimComposeActivity::class.java).setAction(ACTION_OPEN)
                .setData(Uri.parse("simsms://open/$threadId"))
                .putExtra("threadId", threadId).putExtra("key", openKey(context))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        // Copy code: the code in the action's data, to the receiver that puts it on the clipboard as sensitive
        val code = SimNotifyRules.codeOf(text)
        val copy = code?.let {
            PendingIntent.getBroadcast(
                context, threadId.toInt(),
                Intent(context, SimSentReceiver::class.java).setAction(ACTION_COPY)
                    .setData(Uri.parse("simsms://copy/$threadId").buildUpon().appendQueryParameter(CODE, it).build()),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }
        val builder = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setStyle(style)
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            // a one-time code shows nothing of itself on a secure lock screen (SEC-CLI-115, as the app's chat's), so its
            // Copy code needs the phone unlocked
            .setVisibility(if (oneTimeCode(text)) NotificationCompat.VISIBILITY_SECRET else NotificationCompat.VISIBILITY_PRIVATE)
            .setContentIntent(open)
            .addExtras(Bundle().apply { putString(STAMP, SimNotifyRules.stamp(row.optLong("id"), row.optLong("date"), text)) })
            .addAction(
                NotificationCompat.Action.Builder(0, context.getString(R.string.sim_sms_reply), reply)
                    .addRemoteInput(RemoteInput.Builder(REPLY_KEY).setLabel(context.getString(R.string.sim_sms_reply)).build())
                    .setAllowGeneratedReplies(true)
                    .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
                    .build(),
            )
            .addAction(
                NotificationCompat.Action.Builder(0, context.getString(R.string.sim_sms_mark_read), read)
                    .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_MARK_AS_READ)
                    .setShowsUserInterface(false)
                    .build(),
            )
        if (copy != null) builder.addAction(0, context.getString(R.string.sim_sms_copy_code), copy)
        val notification = builder.build()
        try {
            NotificationManagerCompat.from(context).notify(TAG, threadId.toInt(), notification)
        } catch (err: SecurityException) {
            // notifications turned off meanwhile
        }
    }

    /** Whether a text carries a one-time code (a word of one and a code's digits). */
    fun oneTimeCode(text: String): Boolean = SimNotifyRules.oneTimeCode(text)

    /** Copy code: the code on the clipboard, marked sensitive so the keyboard's clipboard preview hides it. */
    fun copyCode(context: Context, code: String) {
        if (code.length !in 4..8 || !code.all { it in '0'..'9' }) return
        val clipboard = context.getSystemService(android.content.ClipboardManager::class.java) ?: return
        val clip = android.content.ClipData.newPlainText("code", code)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            clip.description.extras = android.os.PersistableBundle().apply {
                putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true)
            }
        }
        clipboard.setPrimaryClip(clip)
        // Android 13 and later say so themselves
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                android.widget.Toast.makeText(context, context.getString(R.string.sim_sms_code_copied), android.widget.Toast.LENGTH_SHORT).show()
            }
        }
    }

    /** A thread's notification taken off. */
    fun cancel(context: Context, threadId: Long) {
        NotificationManagerCompat.from(context).cancel(TAG, threadId.toInt())
    }

    /**
     * A thread's notification taken off after its Reply. While a direct reply is under way Android 15 and later keep the
     * notification (`FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY`) and drop the app's cancel, so the reply spins and the
     * notification stays, until the app posts it again: there it is posted again quietly, as it is shown, then cancelled
     * once Android has posted it, but only while it still shows the message replied to ([STAMP]): a newer text posted
     * meanwhile under the same tag and id stays.
     */
    fun replied(context: Context, threadId: Long) {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (manager == null || !SimNotifyRules.repostFirst(Build.VERSION.SDK_INT)) {
            cancel(context, threadId)
            return
        }
        val shown = showing(manager, threadId)
        val replied = shown?.notification?.extras?.getString(STAMP)
        if (shown != null) {
            val again = shown.notification
            again.flags = (again.flags or Notification.FLAG_ONLY_ALERT_ONCE) and LIFETIME_EXTENDED.inv()
            try {
                manager.notify(TAG, threadId.toInt(), again)
            } catch (err: SecurityException) {
                // notifications turned off meanwhile
            }
            // Android posts an update a moment after it is asked (its assistant's delay) and cancels at once: the
            // cancel waits for the post
            Thread.sleep(REPOST_MS)
        }
        val now = showing(manager, threadId)?.notification?.extras?.getString(STAMP)
        if (SimNotifyRules.cancelAfterReply(replied, now)) cancel(context, threadId)
    }

    /** The thread's notification as Android shows it now, or null. */
    private fun showing(manager: NotificationManager, threadId: Long) = try {
        manager.activeNotifications?.firstOrNull { it.tag == TAG && it.id == threadId.toInt() }
    } catch (err: Exception) {
        null
    }

    /** The take's notification below Android 12, where an expedited job runs as a foreground service. */
    fun working(context: Context): Notification {
        channels(context)
        return NotificationCompat.Builder(context, WORK_CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_chat)
            .setContentTitle(context.getString(R.string.sim_sms_working))
            .setPriority(NotificationCompat.PRIORITY_MIN)
            .setOngoing(true)
            .build()
    }
}
