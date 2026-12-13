// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.Context
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequest
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit

/**
 * The Blocked list's copy on the phone (moqui-mobile's `src/screening.rs`) fetched again from each account's server
 * every 6 hours, so a blocked sender's text is written but not notified. The phone app's plugin schedules the same job
 * under the same unique name ([NAME]), so with both plugins built one runs.
 */
class SimScreeningWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        if (!SimSmsNative.ensure(applicationContext)) return Result.retry()
        return try {
            SimSmsNative.refreshScreening()
            Result.success()
        } catch (err: Throwable) {
            Result.failure()
        }
    }

    companion object {
        /** The job's unique name, the phone app's plugin's too. */
        const val NAME = "moqui-screening"

        /** The 6-hour refresh scheduled, once (a job there is kept). */
        fun schedule(context: Context) {
            val every = PeriodicWorkRequest.Builder(SimScreeningWorker::class.java, 6, TimeUnit.HOURS)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context.applicationContext)
                .enqueueUniquePeriodicWork(NAME, ExistingPeriodicWorkPolicy.KEEP, every)
        }
    }
}
