// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.Person
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.graphics.drawable.IconCompat

/**
 * The `phoneCall` foreground service of the app's calls ([CallManager]): its notification is the ring (high priority,
 * with Answer and Decline and a full-screen intent to [IncomingCallActivity]; a heads-up notification where Android 14+
 * does not let the app use full-screen intents) and then the call in progress, until no call is left and no decline is
 * still being sent. It keeps the process, and the WebView's media, while the screen is off.
 */
class CallService : Service() {
    companion object {
        private const val RING_CHANNEL = "calls-ring"
        private const val CALL_CHANNEL = "calls-ongoing"
        private const val NOTIFICATION_ID = 7301

        /** The id of the notification posted last: each ring has its own, so a ring that follows another is posted
         *  anew, and its full-screen intent fires (an update of a notification fires none). */
        @Volatile private var postedId = NOTIFICATION_ID

        private fun idFor(ringId: String?): Int =
            if (ringId == null) NOTIFICATION_ID else NOTIFICATION_ID + 1 + (ringId.hashCode() and 0xffff)
        const val ACTION_ANSWER = "org.moqui.mobile.ANSWER"
        const val ACTION_DECLINE = "org.moqui.mobile.DECLINE"
        const val ACTION_HANG_UP = "org.moqui.mobile.HANG_UP"
        /** Picture-in-picture's Mute: the page's microphone on or off. */
        const val ACTION_MUTE = "org.moqui.mobile.MUTE"

        @Volatile private var running = false

        /** Start, update or stop the service as [CallManager]'s calls are. */
        fun refresh(context: Context) {
            val app = context.applicationContext
            if (CallManager.busy()) {
                try {
                    ContextCompat.startForegroundService(app, Intent(app, CallService::class.java))
                } catch (err: Exception) {
                    // Android 12+ refuses a foreground service started from the background without an exemption (a
                    // high-priority FCM message is one): the ring is a notification of its own then
                    Log.w(CallManager.TAG, "The call service did not start (${err.javaClass.simpleName}): the ring is a plain notification")
                    postPlain(app)
                }
            } else {
                NotificationManagerCompat.from(app).cancel(postedId)
                if (running) app.stopService(Intent(app, CallService::class.java))
            }
        }

        /** The service's notification posted on its own, when the service cannot be a foreground one. */
        fun postPlain(context: Context) {
            channels(context)
            try {
                val id = idFor(CallManager.ringing()?.id)
                val manager = NotificationManagerCompat.from(context)
                manager.notify(id, notification(context, false))
                if (id != postedId) manager.cancel(postedId)
                postedId = id
            } catch (denied: SecurityException) {
                Log.w(CallManager.TAG, "Notifications are off for this app: the ring is not shown")
            } catch (err: Exception) {
                Log.e(CallManager.TAG, "The call notification was not shown", err)
            }
        }

        private fun channels(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            if (manager.getNotificationChannel(RING_CHANNEL) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(RING_CHANNEL, "Incoming calls", NotificationManager.IMPORTANCE_HIGH).apply {
                        description = "A call ringing for you"
                        setSound(
                            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE),
                            AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                                .build()
                        )
                        enableVibration(true)
                        lockscreenVisibility = Notification.VISIBILITY_PUBLIC
                    }
                )
            }
            if (manager.getNotificationChannel(CALL_CHANNEL) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(CALL_CHANNEL, "Calls in progress", NotificationManager.IMPORTANCE_LOW).apply {
                        description = "The call you are in"
                    }
                )
            }
        }

        /** Whether the app may show a full-screen ring (Android 14+ asks the user; earlier always). */
        fun fullScreenAllowed(context: Context): Boolean =
            Build.VERSION.SDK_INT < 34 || NotificationManagerCompat.from(context).canUseFullScreenIntent()

        private fun flags() = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

        private fun ringScreen(context: Context, id: String, action: String?): PendingIntent {
            val intent = Intent(context, IncomingCallActivity::class.java)
                .putExtra(CallManager.EXTRA_CALL, id)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_USER_ACTION)
            if (action != null) intent.action = action
            return PendingIntent.getActivity(context, if (action == null) 1 else 2, intent, flags())
        }

        private fun declineAction(context: Context, id: String): PendingIntent =
            PendingIntent.getBroadcast(
                context, 3,
                Intent(context, CallActionReceiver::class.java).setAction(ACTION_DECLINE).putExtra(CallManager.EXTRA_CALL, id),
                flags()
            )

        private fun appLink(context: Context): PendingIntent {
            val intent = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            return PendingIntent.getActivity(context, 4, intent, flags())
        }

        /** The service's notification: the ring of the first call ringing, else the call in progress. */
        fun notification(context: Context, foreground: Boolean): Notification {
            channels(context)
            val ringing = CallManager.ringing()
            // the call the app is in (not the one on hold), else the first answered: its person and its Hang up
            val answered = CallManager.activeCall() ?: CallManager.calls().firstOrNull { it.state == CallManager.State.ANSWERED }
            val builder: NotificationCompat.Builder
            if (ringing != null) {
                // the contact's photo when the phone has the caller (plans/archive/Comms-Messaging2.md §4)
                val caller = Person.Builder().setName(ringing.caller).setImportant(true)
                    .apply { ringing.photo?.let { setIcon(IconCompat.createWithBitmap(it)) } }
                    .build()
                val decline = declineAction(context, ringing.id)
                val answer = ringScreen(context, ringing.id, ACTION_ANSWER)
                val full = ringScreen(context, ringing.id, null)
                builder = NotificationCompat.Builder(context, RING_CHANNEL)
                    .setSmallIcon(R.mipmap.ic_launcher)
                    .setContentTitle(ringing.caller)
                    .setContentText(if (ringing.video) "Incoming video call" else "Incoming call")
                    .setCategory(NotificationCompat.CATEGORY_CALL)
                    .setPriority(NotificationCompat.PRIORITY_MAX)
                    .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                    .setOngoing(true)
                    .setContentIntent(full)
                    .setTimeoutAfter((ringing.expiresAt - System.currentTimeMillis()).coerceAtLeast(1_000))
                val fullScreen = fullScreenAllowed(context)
                if (fullScreen) builder.setFullScreenIntent(full, true)
                // CallStyle needs a foreground service or a full-screen intent; else the plain Answer and Decline
                if (foreground || fullScreen) {
                    builder.setStyle(NotificationCompat.CallStyle.forIncomingCall(caller, decline, answer).setIsVideo(ringing.video))
                } else {
                    builder.addAction(0, "Decline", decline).addAction(0, "Answer", answer)
                }
                if (!fullScreen) Log.i(CallManager.TAG, "No full-screen intent for this app (Android 14+): the ring is a heads-up notification")
            } else {
                builder = NotificationCompat.Builder(context, CALL_CHANNEL)
                    .setSmallIcon(R.mipmap.ic_launcher)
                    .setContentTitle(if (answered != null) "Call in progress" else "Declining the call")
                    .setCategory(NotificationCompat.CATEGORY_CALL)
                    .setOngoing(true)
                    .setContentIntent(appLink(context))
                if (answered != null && foreground) {
                    val person = Person.Builder().setName(answered.caller.ifBlank { "MR Moqui" }).build()
                    val hangUp = PendingIntent.getBroadcast(
                        context, 6,
                        Intent(context, CallActionReceiver::class.java).setAction(ACTION_HANG_UP)
                            .putExtra(CallManager.EXTRA_CALL, answered.id),
                        flags()
                    )
                    builder.setStyle(NotificationCompat.CallStyle.forOngoingCall(person, hangUp))
                    // Mute or Unmute by the page's microphone (plans/archive/Autofill-Tools.md §3.9, AT7); none with push-to-talk,
                    // whose press a notification's button cannot hold (the call's screen has Hold to talk)
                    val notice = CallManager.muteNotice(answered.id)
                    if (notice == "mute" || notice == "unmute") {
                        val mute = PendingIntent.getBroadcast(
                            context, 7,
                            Intent(context, CallActionReceiver::class.java).setAction(ACTION_MUTE)
                                .putExtra(CallManager.EXTRA_CALL, answered.id),
                            flags()
                        )
                        builder.addAction(0, if (notice == "mute") "Mute" else "Unmute", mute)
                    }
                }
            }
            val notification = builder.build()
            if (ringing != null) notification.flags = notification.flags or Notification.FLAG_INSISTENT
            return notification
        }
    }

    /**
     * The service's types ([CallRules.serviceTypes]): phoneCall, and once the app is in a call the microphone (and the
     * camera for a video call) with their permissions given, so the call keeps its media when the app is left.
     */
    private fun types(): Int {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return 0
        val (inCall, video) = CallManager.inCallMedia()
        val mic = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val camera = checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED
        var types = 0
        for (name in CallRules.serviceTypes(inCall, video, mic, camera)) {
            types = types or when (name) {
                "microphone" -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0
                "camera" -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA else 0
                else -> ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL
            }
        }
        return types
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        CallManager.know(this)
        val notification = notification(this, true)
        try {
            val id = idFor(CallManager.ringing()?.id)
            try {
                ServiceCompat.startForeground(this, id, notification, types())
            } catch (err: SecurityException) {
                // the microphone and camera types need the app in front when they are first taken (Android 14+): the
                // call keeps its phoneCall type until the next refresh from the app
                Log.w(CallManager.TAG, "The call service keeps the phoneCall type only: ${err.message}")
                val phone = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL else 0
                ServiceCompat.startForeground(this, id, notification, phone)
            }
            if (id != postedId) NotificationManagerCompat.from(this).cancel(postedId)
            postedId = id
            running = true
        } catch (err: Exception) {
            // the ring is not lost: its notification is posted on its own
            Log.e(CallManager.TAG, "The call service could not be a foreground service", err)
            postPlain(this)
            stopSelf()
            return START_NOT_STICKY
        }
        if (!CallManager.busy()) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        running = false
        super.onDestroy()
    }
}

/** The ring notification's Decline, with no activity. */
class CallActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(CallManager.EXTRA_CALL) ?: return
        when (intent.action) {
            CallService.ACTION_DECLINE -> CallManager.decline(context, id)
            CallService.ACTION_HANG_UP -> CallManager.hangUp(context, id)
            CallService.ACTION_MUTE -> if (CallManager.call(id) != null) Native.tellPage("muteToggle", "true")
        }
    }
}
