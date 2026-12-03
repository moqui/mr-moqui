// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simdialer

import android.app.AlertDialog
import android.view.View

/**
 * The overlay defence below Android 12 (SEC-CLI-116), as the app's own `ObscuredTouches` (a library cannot name the
 * app's classes): a touch that came through another app's window is dropped, on each activity's decor view
 * (`ObscuredTouches.refuse(window.decorView)` in its `onCreate`) and on each dialog's window once shown ([show]), so an
 * overlay cannot pass a tap to Answer, the role's Continue or a call's End.
 */
object ObscuredTouches {
    /** `view` (an activity's or a shown dialog's decor view) drops a touch while another app's window covers it. */
    fun refuse(view: View?) {
        view?.filterTouchesWhenObscured = true
    }

    /** `dialog` shown, its window refusing obscured touches: every dialog of the library is shown by this. */
    fun show(dialog: AlertDialog.Builder): AlertDialog {
        val shown = dialog.show()
        refuse(shown.window?.decorView)
        return shown
    }
}
