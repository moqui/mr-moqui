// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Activity
import android.app.AlertDialog
import android.app.Application
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * A question of the app's own that a page's request waits for ([VaultConfirm], [LocationShare]'s Send,
 * [DownloadQuestion]): a dialog of the app's activity, guarded against other apps' windows (`LocationShare.guardWindow`,
 * `guardSend`), whose positive button alone is a yes. It goes with its activity, with no answer.
 */
object AppQuestion {
    /** `NO` is the button pressed; `NONE` no answer: none in time, or the dialog gone without one. */
    enum class Said { YES, NO, NONE, NOT_SHOWN }

    private val main = Handler(Looper.getMainLooper())

    /**
     * The person's answer in a dialog of [activity] with the title [title], [text] and the buttons [accept] and [refuse];
     * none in [waitS] seconds is [Said.NONE]. [wanted], asked on the main thread as the dialog would show, may have it not shown;
     * [opened] is given the open question there. Waits for the answer, so never on the main thread.
     */
    fun ask(
        activity: Activity, title: Int, text: String, accept: Int, refuse: Int, waitS: Long,
        wanted: () -> Boolean = { true }, opened: (OpenQuestion) -> Unit = {},
    ): Said {
        val waiting = CountDownLatch(1)
        val app = activity.application
        var said = Said.NOT_SHOWN
        var question: OpenQuestion? = null
        val end = EndWatch(activity) {
            question?.close()
            // its dismissal may not be told any more
            waiting.countDown()
        }
        main.post {
            if (activity.isFinishing || activity.isDestroyed || !wanted()) {
                waiting.countDown()
                return@post
            }
            said = Said.NONE
            val dialog = ObscuredTouches.show(
                AlertDialog.Builder(activity)
                    .setTitle(title)
                    .setMessage(text)
                    .setPositiveButton(accept) { _, _ -> said = Said.YES }
                    .setNegativeButton(refuse) { _, _ -> said = Said.NO }
                    .setOnDismissListener {
                        question?.gone()
                        waiting.countDown()
                    }
            ) { created -> LocationShare.guardWindow(created) }
            question = OpenQuestion { dialog.dismiss() }.also(opened)
            app.registerActivityLifecycleCallbacks(end)
            LocationShare.guardSend(dialog)
        }
        val answered = waiting.await(waitS, TimeUnit.SECONDS)
        val answer = if (answered) said else Said.NONE
        main.post {
            question?.close()
            app.unregisterActivityLifecycleCallbacks(end)
        }
        return answer
    }

    /** [ended] as [activity] is destroyed, its windows still there. */
    private class EndWatch(private val activity: Activity, private val ended: () -> Unit) : Application.ActivityLifecycleCallbacks {
        override fun onActivityDestroyed(activity: Activity) {
            if (activity === this.activity) ended()
        }
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
        override fun onActivityStarted(activity: Activity) {}
        override fun onActivityResumed(activity: Activity) {}
        override fun onActivityPaused(activity: Activity) {}
        override fun onActivityStopped(activity: Activity) {}
        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
    }
}

/**
 * An open dialog, on the main thread: [dismiss]ed at most once, and not once it is gone. Android throws at the dismissal
 * of a dialog whose window went with its activity, which ends the app.
 */
class OpenQuestion(dismiss: () -> Unit) {
    private var dismiss: (() -> Unit)? = dismiss

    /** The dialog goes, if it still shows. */
    fun close() {
        val shown = dismiss ?: return
        dismiss = null
        shown()
    }

    /** The dialog is gone: answered, or left by the person. */
    fun gone() {
        dismiss = null
    }
}
