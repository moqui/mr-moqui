// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.WindowManager
import java.lang.ref.WeakReference

/**
 * Screen security (`FLAG_SECURE`: no screenshots, no screen recording, a blank recent-apps thumbnail), held per reason
 * (plans/archive/Comms-Messaging.md §18.3 phase 16): `viewOnce` while a view-once photo or video is open; D2g's reasons (the app,
 * an encrypted room) join the same set. The flag is on while any reason holds it, on the app's window, and is set again
 * when the activity is made again. The page asks through `moquiDesktop.secureScreen` (the `secure_screen` command).
 * Phase 21's reasons are `room:<id>` while such a room is shown and `app:<account>` for the whole app, one an account.
 * The `app:` reasons are remembered on the phone, so from the next start the flag is on before the first frame (the
 * splash and the account list too); turning one off forgets it, so any account with "everywhere" keeps the flag on and
 * none does once each has turned it off. The others are the page's, and go once the next page is drawn ([pageGone],
 * [pageVisible]).
 */
object ScreenSecurity {
    private val reasons = ScreenReasons()
    private var screen: WeakReference<MainActivity>? = null
    private val main = Handler(Looper.getMainLooper())

    /** The activity shown now: the flag follows the reasons held. */
    fun attach(activity: MainActivity) {
        screen = WeakReference(activity)
        val kept = remembered(activity)
        synchronized(reasons) { kept.forEach { reasons.set(it, true) } }
        apply()
    }

    private const val PREFS = "moqui-screen-security"
    private const val KEPT = "appReasons"

    private fun remembered(context: Context): Set<String> =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getStringSet(KEPT, emptySet())?.toSet() ?: emptySet()

    /** The `app:` reasons held now, kept for the next start; one turned off is forgotten. */
    private fun remember() {
        val activity = screen?.get() ?: return
        val app = synchronized(reasons) { reasons.ofTheApp() }
        activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putStringSet(KEPT, app).apply()
    }

    /** A reason on or off; whether the flag is on now. */
    @JvmStatic
    fun set(reason: String, on: Boolean): Boolean {
        val held = synchronized(reasons) {
            reasons.set(reason, on)
            reasons.held
        }
        if (ScreenReasons.isApp(reason)) remember()
        apply()
        return held
    }

    /**
     * Another document takes the page's place (`MobileHost.page_gone`). What the page showed can still be drawn, so its
     * reasons hold until [pageVisible]; where that never comes, the block stays.
     */
    @JvmStatic
    fun pageGone() = synchronized(reasons) { reasons.pageGone() }

    /**
     * The new document is drawn from the next frame on (`WebViewClient.onPageCommitVisible`): with that frame handed to the
     * screen, the reasons of the page before are let go.
     */
    fun pageVisible(view: View) {
        val page = synchronized(reasons) { if (reasons.leaving) reasons.page else return }
        val drawn = Runnable {
            synchronized(reasons) { reasons.pageDrawn(page) }
            apply()
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) view.viewTreeObserver.registerFrameCommitCallback(drawn)
        // before Android 10 nothing says so: the frame after the next one
        else view.postOnAnimation { view.postOnAnimation(drawn) }
        view.invalidate()
    }

    private fun apply() {
        val held = synchronized(reasons) { reasons.held }
        main.post {
            val window = screen?.get()?.window ?: return@post
            if (held) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }
}

/** The reasons of [ScreenSecurity] and their rules, which need no Android runtime (ScreenReasonsTest). */
internal class ScreenReasons {
    private val reasons = mutableSetOf<String>()
    /** Those of a page that is gone and may still be drawn. */
    private val ofPageGone = mutableSetOf<String>()

    val held get() = reasons.isNotEmpty()
    val leaving get() = ofPageGone.isNotEmpty()
    /** The number of the page there is now. */
    var page = 0
        private set

    /** The reason is the page's own from here on, also one that a page before had. */
    fun set(reason: String, on: Boolean) {
        if (on) reasons.add(reason) else reasons.remove(reason)
        ofPageGone.remove(reason)
    }

    fun pageGone() {
        page++
        ofPageGone.addAll(reasons - ofTheApp())
    }

    /** `drawn` is on the screen: unless another took its place meanwhile, no page before it is. */
    fun pageDrawn(drawn: Int) {
        if (drawn != page) return
        reasons.removeAll(ofPageGone)
        ofPageGone.clear()
    }

    /** Those of the whole app, an account's "everywhere" each, and not of something the page shows. */
    fun ofTheApp(): Set<String> = reasons.filter(::isApp).toSet()

    companion object {
        private const val APP = "app"

        fun isApp(reason: String): Boolean = reason == APP || reason.startsWith("$APP:")
    }
}
