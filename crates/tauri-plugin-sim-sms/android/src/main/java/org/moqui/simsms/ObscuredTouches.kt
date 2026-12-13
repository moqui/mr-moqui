// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import android.app.AlertDialog
import android.view.View

/**
 * SEC-CLI-116 for the library's own windows (it names no class of the app's, so it has this helper of its own, held to
 * the app's by android_settings): a touch that passes through another app's window is dropped, so an overlay cannot
 * pass the user's tap through to the role's warning or a compose.
 */
object ObscuredTouches {
    /** `view` drops touches through another app's window. */
    fun refuse(view: View) {
        view.filterTouchesWhenObscured = true
    }

    /** The dialog of `builder` shown, refusing obscured touches on its window. */
    fun show(builder: AlertDialog.Builder): AlertDialog {
        val dialog = builder.create()
        dialog.show()
        dialog.window?.decorView?.let { refuse(it) }
        return dialog
    }
}
