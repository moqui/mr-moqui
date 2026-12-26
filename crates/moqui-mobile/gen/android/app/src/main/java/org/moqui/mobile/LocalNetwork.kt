// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The local network, which Android 17 lets an app built for it reach only with ACCESS_LOCAL_NETWORK: a server at a local
 * address, the search for the account's server when its internet name is out of reach, and a Wi-Fi mesh radio. Rust says
 * when it is first needed (moqui_client::local_network, src/android.rs local_network_ask), and only then the app's dialog
 * says why and Android's question follows; an app that only ever reaches a server on the internet never asks. The
 * permission is of the Nearby devices group, so Android does not ask again once Bluetooth for a mesh radio is allowed.
 */
object LocalNetwork {
    /** The request code of the permission ([MainActivity.onRequestPermissionsResult]). */
    const val ASK_LOCAL_NETWORK = 8

    private const val PREFS = "moqui-local-network"
    private const val ASK_WAIT_S = 60L
    /** The first Android that asks for it. */
    private const val ANDROID_17 = 37

    @Volatile private var answer: CountDownLatch? = null

    /** An account's server was asked for in this run of the app: "Not now" holds until the next. */
    @Volatile private var askedForServer = false

    private fun granted(context: Context): Boolean = Build.VERSION.SDK_INT < ANDROID_17 ||
        context.checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED

    /**
     * Whether the app may use the local network now, asked first when it may not, as [need] says: "person" (a sign-in, a
     * radio added) each time, "server" (an account's server is there) once in a run, both waiting for the answer, and
     * "search" once ever and without waiting. Asked only with the app in front. On the main thread, which shows the
     * question and so cannot wait for it, nothing is asked.
     */
    @JvmStatic
    fun ask(context: Context, need: String): Boolean {
        val app = context.applicationContext
        if (granted(app)) return true
        if (Looper.myLooper() == Looper.getMainLooper()) return false
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return when (need) {
            "person" -> askAndWait(app, once = false)
            "server" -> !askedForServer && askAndWait(app, once = true)
            else -> {
                if (!prefs.getBoolean("searchAsked", false) && answer == null && show(CountDownLatch(1))) {
                    prefs.edit().putBoolean("searchAsked", true).apply()
                }
                false
            }
        }
    }

    /** One question at a time: what comes while it shows waits for its answer, which with [once] is its own too. */
    @Synchronized
    private fun askAndWait(app: Context, once: Boolean): Boolean {
        if (granted(app)) return true
        if (once && askedForServer) return false
        val waiting = CountDownLatch(1)
        if (!show(waiting)) return false
        askedForServer = true
        waiting.await(ASK_WAIT_S, TimeUnit.SECONDS)
        done(waiting)
        return granted(app)
    }

    /** The app's dialog that says why, then Android's question; whether the app was in front to show it. */
    private fun show(waiting: CountDownLatch): Boolean {
        val activity = CallManager.appActivity() ?: return false
        answer = waiting
        Handler(Looper.getMainLooper()).post {
            if (activity.isFinishing || activity.isDestroyed) {
                done(waiting)
                return@post
            }
            var asked = false
            ObscuredTouches.show(
                android.app.AlertDialog.Builder(activity)
                    .setTitle(R.string.ask_local_network_title)
                    .setMessage(R.string.ask_local_network_reason)
                    .setPositiveButton(R.string.ask_continue) { _, _ ->
                        asked = true
                        activity.requestPermissions(arrayOf(Manifest.permission.ACCESS_LOCAL_NETWORK), ASK_LOCAL_NETWORK)
                    }
                    .setNegativeButton(R.string.ask_not_now, null)
                    .setOnDismissListener { if (!asked) done(waiting) }
            )
        }
        return true
    }

    /** The question [waiting] waits for is over: answered, or not shown any more. */
    private fun done(waiting: CountDownLatch) {
        waiting.countDown()
        if (answer === waiting) answer = null
    }

    /** Android's question was answered ([MainActivity.onRequestPermissionsResult]). */
    fun answered() {
        answer?.let { done(it) }
    }
}
