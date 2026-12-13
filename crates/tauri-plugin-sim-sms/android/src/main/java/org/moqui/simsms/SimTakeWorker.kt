// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.content.Context
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequest
import androidx.work.OutOfQuotaPolicy
import androidx.work.PeriodicWorkRequest
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit

/**
 * The take (plans/archive/Comms-Messaging2.md §2, *Out*): the server's deliveries for the phone (`/qapps/simOutbox`) sent on
 * the SIM, and the crate's queue fed to the outbox, in Rust (`SimSmsNative.take`). Expedited for a `simSend` push (FCM
 * may lower a push's priority that shows nothing, so the push only starts this); at the front; and every 15 minutes
 * while the sync is on.
 */
class SimTakeWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        if (!SimSmsNative.ensure(applicationContext)) return Result.retry()
        return try {
            if (SimSmsNative.take()) Result.retry() else Result.success()
        } catch (err: Throwable) {
            Result.failure()
        }
    }

    /** Below Android 12 an expedited job runs as a foreground service, with this notification. */
    override fun getForegroundInfo(): ForegroundInfo =
        ForegroundInfo(WORKING_ID, SimNotifications.working(applicationContext))

    companion object {
        private const val ONCE = "sim-sms-take"
        private const val PERIODIC = "sim-sms-take-periodic"
        private const val WORKING_ID = 0x51A5

        /**
         * A take now (`expedited` for a push; `now` for the front), after any running; and the 15-minute take on while
         * `periodic`, off otherwise.
         */
        fun schedule(context: Context, expedited: Boolean, periodic: Boolean, now: Boolean = false) {
            val work = WorkManager.getInstance(context.applicationContext)
            val network = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()
            if (expedited || now) {
                val once = OneTimeWorkRequest.Builder(SimTakeWorker::class.java).setConstraints(network)
                if (expedited) once.setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
                work.enqueueUniqueWork(ONCE, ExistingWorkPolicy.APPEND_OR_REPLACE, once.build())
            }
            if (periodic) {
                val every = PeriodicWorkRequest.Builder(SimTakeWorker::class.java, 15, TimeUnit.MINUTES)
                    .setConstraints(network)
                    .build()
                work.enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.KEEP, every)
            } else {
                work.cancelUniqueWork(PERIODIC)
            }
        }
    }
}
