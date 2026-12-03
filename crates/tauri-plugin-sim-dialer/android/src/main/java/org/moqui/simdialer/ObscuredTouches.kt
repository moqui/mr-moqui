// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.AlertDialog
import android.os.Build
import android.view.View

/**
 * The overlay defence below Android 12 (SEC-CLI-116), as the app's own `ObscuredTouches` (a library cannot name the
 * app's classes): a touch that came through another app's window is dropped, on each activity's decor view
 * (`ObscuredTouches.refuse(window.decorView)` in its `onCreate`) and on each dialog's window once shown ([show]), so an
 * overlay cannot pass a tap to Answer, the role's Continue or a call's End. Only below Android 12, where Android does
 * not drop them itself; and never for an emergency call ([forCall]): its Call, Answer and End take every tap.
 */
object ObscuredTouches {
    /** `view` (an activity's or a shown dialog's decor view) drops a touch while another app's window covers it. */
    fun refuse(view: View?) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) view?.filterTouchesWhenObscured = true
    }

    /**
     * A call's screen or the keypad: [refuse] for any call, but an emergency one takes every tap, an overlay or not
     * (a person in an emergency is not stopped by a bubble over the screen).
     */
    fun forCall(view: View?, emergency: Boolean) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) view?.filterTouchesWhenObscured = !emergency
    }

    /** `dialog` shown, its window refusing obscured touches: every dialog of the library is shown by this. */
    fun show(dialog: AlertDialog.Builder): AlertDialog {
        val shown = dialog.show()
        refuse(shown.window?.decorView)
        return shown
    }
}
