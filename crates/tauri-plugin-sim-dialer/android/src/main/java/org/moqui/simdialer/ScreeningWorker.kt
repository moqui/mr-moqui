// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.Activity
import android.app.Application
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit

/**
 * The Blocked list's copy on the phone fetched again (plans/archive/Comms-Messaging2.md §3, Screening and the Blocked list):
 * Rust's `SimHost.refresh_screening`, which posts each signed-in account's `/qapps/phoneScreening` and keeps the
 * answers (an account not answering keeps its copy). Every [PERIOD_HOURS] hours under [UNIQUE], the one name the phone
 * APK's two plugins both schedule it under (KEEP), so with both one runs; and once now ([UNIQUE_NOW]) when the process
 * starts and when the app comes to the front ([SimDialerStart]).
 */
class ScreeningWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        SimDialerNative.refreshOr(applicationContext)
        return Result.success()
    }

    companion object {
        private const val TAG = "moqui-phone"

        /** The periodic refresh's unique name, the same in the sim-sms plugin. */
        const val UNIQUE = "moqui-screening"

        /** A refresh now (start, the app to the front). */
        const val UNIQUE_NOW = "moqui-screening-now"
        const val PERIOD_HOURS = 6L

        private fun online() = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()

        /** The periodic refresh kept (one already there stays). */
        fun schedule(context: Context) {
            try {
                val work = PeriodicWorkRequestBuilder<ScreeningWorker>(PERIOD_HOURS, TimeUnit.HOURS).setConstraints(online()).build()
                WorkManager.getInstance(context).enqueueUniquePeriodicWork(UNIQUE, ExistingPeriodicWorkPolicy.KEEP, work)
            } catch (err: Throwable) {
                Log.e(TAG, "The screening's refresh was not scheduled", err)
            }
        }

        /** A refresh now, replacing one not yet run. */
        fun now(context: Context) {
            try {
                val work = OneTimeWorkRequestBuilder<ScreeningWorker>().setConstraints(online()).build()
                WorkManager.getInstance(context).enqueueUniqueWork(UNIQUE_NOW, ExistingWorkPolicy.REPLACE, work)
            } catch (err: Throwable) {
                Log.e(TAG, "The screening's refresh was not run", err)
            }
        }
    }
}

/**
 * The library's start in the app's process (a provider of its own, not exported: Android creates it as the process
 * starts, in any process the app runs, with no code of the app's). After the app's start it keeps the screening's
 * periodic refresh, refreshes once, and refreshes again each time the app comes to the front (an activity started after
 * none were, at most every [FRONT_MIN_MS]).
 */
class SimDialerStart : ContentProvider() {
    override fun onCreate(): Boolean {
        val app = context?.applicationContext ?: return true
        // after the application's start, when WorkManager's own start has run
        Handler(Looper.getMainLooper()).post {
            ScreeningWorker.schedule(app)
            ScreeningWorker.now(app)
            (app as? Application)?.registerActivityLifecycleCallbacks(Front(app))
        }
        return true
    }

    /** Counts the app's started activities: the first after none is the app coming to the front. */
    private class Front(private val app: Context) : Application.ActivityLifecycleCallbacks {
        private var started = 0
        private var refreshed = SystemClock.elapsedRealtime()

        override fun onActivityStarted(activity: Activity) {
            started++
            val now = SystemClock.elapsedRealtime()
            if (started == 1 && now - refreshed >= FRONT_MIN_MS) {
                refreshed = now
                ScreeningWorker.now(app)
            }
        }

        override fun onActivityStopped(activity: Activity) {
            if (started > 0) started--
        }

        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
        override fun onActivityResumed(activity: Activity) {}
        override fun onActivityPaused(activity: Activity) {}
        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
        override fun onActivityDestroyed(activity: Activity) {}
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    companion object {
        /** The least time between two refreshes for the app coming to the front. */
        private const val FRONT_MIN_MS = 10 * 60 * 1000L
    }
}
