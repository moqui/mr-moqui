// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.NotificationManager
import android.content.Context
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import org.json.JSONObject
import java.util.concurrent.TimeUnit

/**
 * A live location share stopped from this phone (the notification's Stop, notifications turned off, the permission
 * gone) is stopped on its server too, and that stop is kept until the server confirms it
 * (plans/archive/Location-Sharing.md §3.4): each is kept in the app's preferences with the share's end, tried at once on the
 * location thread, and then by [LocationStopWorker] (WorkManager, with a network, backing off from 30 seconds, also
 * after the process ended), posting `/qapps/stopClientLocation` (`Native.stopLocation`) until the server says it stopped
 * it or has no such share, the account is signed out here, or the share's end has passed ([LocationRules.stopOutcome]).
 * A "Stopping location sharing" notification shows while any waits; one that is let go unconfirmed before its end (the
 * account signed out here with no network) leaves a notice saying until when the share shows the last position. The
 * server also stops a revoked device key's shares itself (`stop#DeviceShares`). A stop of the app's own (the permission
 * gone, notifications off) is only while this phone sends the share, which the server checks as it stops it: one that
 * another device took over meanwhile goes on ([LocationRules.Stop]).
 */
object LocationStops {
    private const val PREFS = "moqui-location"
    private const val PENDING = "stopsWaiting"
    internal const val NOTIFICATION_ID = 7304
    internal const val NOTICE_ID = 7305
    private const val WORK = "moqui-location-stop"

    /** The stops waiting, by their share's key. */
    @Synchronized
    fun pending(context: Context): Map<String, LocationRules.Stop> {
        val text = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(PENDING, "{}") ?: "{}"
        val json = runCatching { JSONObject(text) }.getOrNull() ?: return emptyMap()
        return LocationRules.stopsOf(fields(json).mapValues { (_, stop) -> if (stop is JSONObject) fields(stop) else stop })
    }

    private fun fields(json: JSONObject): Map<String, Any?> = json.keys().asSequence().associateWith { json.opt(it) }

    @Synchronized
    private fun keep(context: Context, stops: Map<String, LocationRules.Stop>) {
        val json = JSONObject()
        stops.forEach { (key, stop) ->
            json.put(key, JSONObject().put("thruMs", stop.thruMs).put("onlySentHere", stop.onlySentHere))
        }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(PENDING, json.toString()).apply()
    }

    /**
     * The share `shareId` of `account`, until `thruMs`, is to be stopped on its server, with `onlySentHere` only while this
     * phone sends it: kept, shown, tried at once and scheduled.
     */
    fun add(context: Context, account: String, shareId: String, thruMs: Long, onlySentHere: Boolean = false) {
        val app = context.applicationContext
        val key = LocationRules.stopKey(account, shareId)
        synchronized(this) {
            val waiting = pending(app)
            keep(app, waiting + (key to LocationRules.stopOf(waiting[key], LocationRules.Stop(thruMs, onlySentHere))))
        }
        show(app)
        // once now on the location thread, then by WorkManager for as long as it takes
        LocationShare.work { tryOne(app, key) }
        schedule(app)
    }

    /** One try of the stop of `key`: what it came to. Not on the main thread. */
    internal fun tryOne(context: Context, key: String): String {
        val (account, shareId) = LocationRules.parseStopKey(key) ?: return settle(context, key, "gone")
        val stop = pending(context)[key] ?: return "gone"
        if (!Native.ensure(context)) return "retry"
        val state = try {
            Native.stopLocation(Native.dataDir(context), account, shareId, stop.onlySentHere) ?: "retry"
        } catch (err: Throwable) {
            "retry"
        }
        Log.i(LocationShare.TAG, "The stop of share $shareId on its server: $state")
        return settle(context, key, state)
    }

    /**
     * What a stop of `key` came to: kept while it is to be tried again, else let go, with a notice when it was let go
     * unconfirmed before the share's end. The state.
     */
    fun settle(context: Context, key: String, state: String): String {
        val thru = synchronized(this) {
            val waiting = pending(context)
            val thru = waiting[key]?.thruMs ?: return state
            val outcome = LocationRules.stopOutcome(state, thru, System.currentTimeMillis())
            if (outcome != "keep") keep(context, waiting - key)
            if (outcome == "unconfirmed") thru else null
        }
        if (thru != null) notice(context, thru)
        show(context)
        return state
    }

    /**
     * The shares of `account` whose stop waits, as JSON: each id with whether it is only while sent from here (posted at
     * its sign-out, `account_signing_out`).
     */
    @JvmStatic
    fun pendingFor(context: Context, account: String): String {
        val json = JSONObject()
        for ((key, stop) in pending(context)) {
            val (of, shareId) = LocationRules.parseStopKey(key) ?: continue
            if (of == account) json.put(shareId, stop.onlySentHere)
        }
        return json.toString()
    }

    /** What a stop of `account`'s share came to at its sign-out. */
    @JvmStatic
    fun settledFor(context: Context, account: String, shareId: String, state: String) {
        settle(context.applicationContext, LocationRules.stopKey(account, shareId), state)
    }

    fun schedule(context: Context) {
        try {
            val work = OneTimeWorkRequestBuilder<LocationStopWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(WORK, ExistingWorkPolicy.REPLACE, work)
        } catch (err: Throwable) {
            Log.e(LocationShare.TAG, "The location stop was not scheduled", err)
        }
    }

    /** "Stopping location sharing…" while a stop waits for its server; gone once none waits. */
    fun show(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        if (pending(context).isEmpty()) {
            manager.cancel(NOTIFICATION_ID)
            return
        }
        LocationShare.ensureChannel(context)
        val notification = NotificationCompat.Builder(context, LocationShare.channelId(context))
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setContentTitle(context.getString(R.string.location_stopping_title))
            .setContentText(context.getString(R.string.location_stopping_text))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .build()
        try {
            manager.notify(NOTIFICATION_ID, notification)
        } catch (err: SecurityException) {
            // notifications not allowed: the stop is still tried
            Log.i(LocationShare.TAG, "The stopping notification is not shown: ${err.message}")
        }
    }

    /** A stop let go before the server heard of it: until when the share shows the last position. */
    private fun notice(context: Context, thruMs: Long) {
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        LocationShare.ensureChannel(context)
        val until = if (thruMs == Long.MAX_VALUE) context.getString(R.string.location_until_stopped)
            else LocationRules.untilFallback(thruMs, System.currentTimeMillis())
        val text = context.getString(R.string.location_stop_unconfirmed, until)
        val notification = NotificationCompat.Builder(context, LocationShare.channelId(context))
            .setSmallIcon(android.R.drawable.ic_menu_mylocation)
            .setContentTitle(context.getString(R.string.location_stop_unconfirmed_title))
            .setContentText(text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text))
            .setAutoCancel(true)
            .build()
        try {
            manager.notify(NOTICE_ID, notification)
        } catch (err: SecurityException) {
            Log.i(LocationShare.TAG, "The unconfirmed stop's notice is not shown: ${err.message}")
        }
    }
}

/** The stops of [LocationStops], each posted until it settles; tried again with the network. */
class LocationStopWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val app = applicationContext
        if (!Native.ensure(app)) return Result.retry()
        for (key in LocationStops.pending(app).keys) LocationStops.tryOne(app, key)
        LocationStops.show(app)
        return if (LocationStops.pending(app).isEmpty()) Result.success() else Result.retry()
    }
}

/**
 * The location permission looked at while a share is kept on the phone, sent or paused: Android ends the app's process
 * when the person takes the permission away in Settings, so no code of the service runs then, and its audience would see
 * the last position until the share's end. Every 15 minutes, the least WorkManager takes, and as the app or its service
 * starts ([LocationShare.checkKept]). It is scheduled with the first share kept and cancelled with the last.
 */
class LocationWatchWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        LocationShare.readEnded(applicationContext)
        LocationShare.checkKept(applicationContext)
        return Result.success()
    }

    companion object {
        private const val WORK = "moqui-location-watch"
        private const val EVERY_MINUTES = 15L
        /** What was asked last in this process; null before the first, and after a failure. */
        private var on: Boolean? = null

        /** The look goes on (`kept`) or ends; asked of WorkManager only when it changes. */
        @Synchronized
        fun keep(context: Context, kept: Boolean) {
            if (on == kept) return
            on = try {
                val manager = WorkManager.getInstance(context)
                if (kept) {
                    val work = PeriodicWorkRequestBuilder<LocationWatchWorker>(EVERY_MINUTES, TimeUnit.MINUTES).build()
                    manager.enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, work)
                } else manager.cancelUniqueWork(WORK)
                kept
            } catch (err: Throwable) {
                Log.e(LocationShare.TAG, "The look at the location permission was not scheduled", err)
                null
            }
        }
    }
}
