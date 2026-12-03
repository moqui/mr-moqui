// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.mobile

import android.app.Service
import android.content.Intent
import android.os.IBinder

/** The service Android binds to run the contacts sync ([ContactsSyncAdapter]); one adapter for the process. */
class ContactsSyncService : Service() {
    override fun onBind(intent: Intent?): IBinder = adapter().syncAdapterBinder

    private fun adapter(): ContactsSyncAdapter = synchronized(lock) {
        held ?: ContactsSyncAdapter(applicationContext).also { held = it }
    }

    private companion object {
        val lock = Any()
        var held: ContactsSyncAdapter? = null
    }
}
